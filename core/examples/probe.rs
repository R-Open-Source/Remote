//! Disposable two-endpoint test. No system capture, keyboard or Rift access.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use remote_core::Client;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{sleep, timeout};

async fn read(client: &Client, expected: &str) -> Result<Value> {
    loop {
        while let Some(e) = client.poll() {
            if e["type"] == "state" {
                if e["phase"] == expected {
                    return Ok(e);
                }
                if e["phase"] == "idle" || e["phase"] == "offline" {
                    bail!("unexpected session end during {expected}: {}", e["message"]);
                }
            } else if e["type"] == expected {
                return Ok(e);
            }
        }
        sleep(Duration::from_millis(4)).await;
    }
}

async fn login(c: &Client, request: &Value, who: &str) -> Result<()> {
    read(c, "offline").await?;
    let until = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 800;
    c.import_login(
        json!({"issuer":request["issuer"],"access":request[who]["access_token"],"until":until})
            .to_string(),
    );
    read(c, "idle").await?;
    Ok(())
}

async fn probe(data: Value) -> Result<()> {
    // A mobile host cannot access desktop APIs. Its camera and input go
    // through the same narrowly scoped native bridge as on a physical device.
    let host = if data["relay"] == true {
        Client::without_interfaces_for_test("Android")
    } else {
        Client::start("Android")
    };
    let viewer = Client::start("iOS");
    tokio::try_join!(login(&host, &data, "host"), login(&viewer, &data, "viewer"))?;
    host.command(json!({"type":"host"}));
    let code = loop {
        let state = read(&host, "waiting").await?;
        if state["code"].as_str().unwrap_or_default().len() == 8 {
            break state["code"].clone();
        }
    };
    viewer.command(json!({"type":"join","code":code}));
    let (a, b) = tokio::try_join!(read(&host, "verify"), read(&viewer, "verify"))?;
    ensure!(
        a["fingerprint"] == b["fingerprint"]
            && a["fingerprint"] != ""
            && a["peer"] == "iOS"
            && b["peer"] == "Android"
    );
    let control = data["readonly"] != true;
    host.command(json!({"type":"approve","control":control,"rift":true}));
    viewer.command(json!({"type":"approve"}));
    let (a, b) = tokio::try_join!(read(&host, "live"), read(&viewer, "live"))?;
    ensure!(
        a["path"] == b["path"]
            && a["control"] == control
            && b["control"] == control
            && b["rift"] == false
    );
    let mut jpeg = vec![];
    let rgb = (0..1024 * 768 * 3)
        .map(|i| (i * 33 % 251) as u8)
        .collect::<Vec<_>>();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode(
        &rgb,
        1024,
        768,
        image::ExtendedColorType::Rgb8,
    )?;
    ensure!(jpeg.len() > 65536);
    host.frame(&jpeg);
    let frame = read(&viewer, "frame").await?;
    ensure!(STANDARD.decode(frame["jpeg"].as_str().context("missing jpeg")?)? == jpeg);
    let event = json!({"kind":"pointer","action":"down","button":0,"x":0.375,"y":0.88});
    viewer.command(json!({"type":"input","event":event}));
    if control {
        ensure!(read(&host, "input").await?["event"] == event);
        viewer.command(json!({"type":"input","event":{"kind":"release"}}));
        ensure!(read(&host, "input").await?["event"]["kind"] == "release");
    } else {
        ensure!(
            timeout(Duration::from_millis(200), read(&host, "input"))
                .await
                .is_err()
        );
    }
    if data["handover"] == true {
        ensure!(a["path"].as_str().is_some_and(|p| p.starts_with("P2P")));
        viewer.interrupt_peer_for_test();
        let (a, b) = tokio::try_join!(read(&host, "live"), read(&viewer, "live"))?;
        ensure!(a["path"] == "Relay" && b["path"] == "Relay");
        // A static screen is not captured twice. Confirm we still get the
        // latest frame, no stale input and the new path accepts fresh input.
        let frame = read(&viewer, "frame").await?;
        ensure!(STANDARD.decode(frame["jpeg"].as_str().context("missing still")?)? == jpeg);
        let key = json!({"kind":"text","text":"切换后"});
        viewer.command(json!({"type":"input","event":key}));
        ensure!(read(&host, "input").await?["event"] == key);
    }
    println!(
        "{}",
        json!({"ok":true,"path":a["path"],"switched":data["handover"]==true})
    );
    io::stdout().flush()?;
    tokio::try_join!(read(&host, "idle"), read(&viewer, "idle"))?;
    println!("{}", json!({"revoked":true}));
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let input: Value =
        serde_json::from_str(&io::stdin().lines().next().context("expected one line")??)?;
    timeout(Duration::from_secs(55), probe(input))
        .await
        .context("Session did not complete in time")?
}
