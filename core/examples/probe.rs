//! Disposable two-endpoint test. No system capture, keyboard or Rift access.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use remote_core::{Client, Connectivity};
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
                // A presence snapshot may be queued just before the invitation.
                if expected == "verify" && e["phase"] == "idle" && e["message"] == "" {
                    continue;
                }
                if e["phase"] == "idle" || e["phase"] == "offline" || e["phase"] == "live" {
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
    let server = reign_client::NativeClient::discover(
        request["address"].as_str().context("missing address")?,
    )
    .await?
    .verify(request["pin"].as_str().context("missing pin")?)?;
    c.command(json!({"type":"machine","name":request[format!("{who}_name")]}));
    c.import_login(
        json!({"server":server,"access":request[who]["access_token"],"until":until}).to_string(),
    );
    read(c, "idle").await?;
    Ok(())
}

async fn probe(data: Value) -> Result<()> {
    // A mobile host cannot access desktop APIs. Its camera and input go
    // through the same narrowly scoped native bridge as on a physical device.
    let (first, second) = match data["network"].as_str() {
        Some("punch" | "blocked-punch" | "server-punch" | "blocked-server") => {
            (Connectivity::PunchOnly, Connectivity::PunchOnly)
        }
        Some("reverse") => (Connectivity::OutboundOnly, Connectivity::Automatic),
        Some("legacy") => (Connectivity::Legacy, Connectivity::Automatic),
        Some("tcp") => (Connectivity::TcpOnly, Connectivity::TcpOnly),
        _ if data["relay"] == true => (Connectivity::Isolated, Connectivity::Automatic),
        _ => (Connectivity::Automatic, Connectivity::Automatic),
    };
    let host = Client::constrained_for_test("Android", first);
    let platform = if data["readonly"] == true {
        "iOS"
    } else {
        "Windows"
    };
    let viewer = Client::constrained_for_test(platform, second);
    tokio::try_join!(login(&host, &data, "host"), login(&viewer, &data, "viewer"))?;
    let id = timeout(Duration::from_secs(12), async {
        loop {
            viewer.command(json!({"type":"ready"}));
            let state = read(&viewer, "idle").await?;
            if let Some(device) = state["devices"].as_array().and_then(|items| {
                items
                    .iter()
                    .find(|p| p["name"] == data["host_name"] && p["status"] == "online")
            }) {
                break Ok::<_, anyhow::Error>(device["id"].clone());
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("no visible online test device")??;
    viewer.command(json!({"type":"connectDevice","id":id,"viewOnly":data["readonly"]}));
    let (a, b) = tokio::try_join!(read(&host, "verify"), read(&viewer, "verify"))?;
    ensure!(
        a["fingerprint"] == b["fingerprint"]
            && a["fingerprint"] != ""
            && a["peer"] == platform
            && b["peer"] == "Android"
    );
    if matches!(data["network"].as_str(), Some("punch" | "blocked-punch")) {
        ensure!(!a["stun"].as_str().unwrap_or_default().is_empty() && a["stun"] == b["stun"]);
    }
    if matches!(
        data["network"].as_str(),
        Some("legacy" | "server-punch" | "blocked-server")
    ) {
        ensure!(a["stun"] == "" && b["stun"] == "");
    }
    let control = data["readonly"] != true;
    let start = std::time::Instant::now();
    host.command(json!({"type":"approve","control":control,"rift":true}));
    viewer.command(json!({"type":"approve"}));
    if data["network"] == "relay-disabled" {
        let (a, b) = tokio::try_join!(read(&host, "idle"), read(&viewer, "idle"))?;
        ensure!([a, b].iter().any(|e| {
            e["message"]
                .as_str()
                .is_some_and(|message| message.contains("管理员已关闭中继"))
        }));
        println!("{}", json!({"relay_denied":true}));
        return Ok(());
    }
    let (a, b) = tokio::try_join!(read(&host, "live"), read(&viewer, "live"))?;
    ensure!(
        a["path"] == b["path"]
            && a["control"] == control
            && b["control"] == control
            && b["rift"] == false
    );
    let connect_ms = start.elapsed().as_millis();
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
    let mut switch_ms = 0;
    if data["handover"] == true {
        let switched = std::time::Instant::now();
        ensure!(a["path"].as_str().is_some_and(|p| p.starts_with("P2P")));
        viewer.interrupt_peer_for_test();
        let (a, b) = tokio::try_join!(read(&host, "live"), read(&viewer, "live"))?;
        ensure!(a["path"] == "Relay" && b["path"] == "Relay");
        switch_ms = switched.elapsed().as_millis();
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
        json!({"ok":true,"path":a["path"],"switched":data["handover"]==true,"connect_ms":connect_ms,"switch_ms":switch_ms})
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
