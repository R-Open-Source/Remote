//! A login-only Rift registration for the isolated tests/quick.py server.
//! Uses the SDK's real receiver. No credential store, clipboard or HTTP callback.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use reign_client::{
        NativeClient, ServerLink,
        quick::{Directory, Poll},
    };
    use std::{
        io::{self, IsTerminal, Write},
        path::PathBuf,
    };
    #[derive(serde::Deserialize)]
    struct Setup {
        root: PathBuf,
        server: String,
        expected: String,
    }
    ensure!(
        !io::stdin().is_terminal() && !io::stdout().is_terminal(),
        "private test pipe required"
    );
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let cfg: Setup = serde_json::from_str(&input)?;
    let link: ServerLink = cfg.server.parse()?;
    ensure!(
        link.address().starts_with("route://127.0.0.1:"),
        "loopback fixture only"
    );
    let client = NativeClient::from_server_link(&link, "rift-desktop", None).await?;
    let dir = Directory::in_data_dir(&cfg.root)?;
    let offer = dir
        .discover("rift-desktop")
        .into_iter()
        .find(|o| o.source_client_id() == "remote-desktop")
        .context("missing Remote")?;
    ensure!(
        offer.server_link().is_none() && offer.fingerprint() == client.server().fingerprint(),
        "untrusted hint"
    );
    let mut login = client
        .begin_quick(&offer, &["profile", "offline_access"])
        .await?;
    // Only the supervising process can read the comparison value.
    writeln!(io::stdout(), "{}", login.confirmation_code())?;
    io::stdout().flush()?;
    input.clear();
    io::stdin().read_line(&mut input)?;
    ensure!(input.trim() == "continue", "supervisor stopped");
    if cfg.expected == "cancel" {
        login.cancel();
        return Ok(());
    }
    loop {
        match login.poll().await? {
            Poll::Denied => {
                ensure!(cfg.expected == "deny", "unexpected denial");
                break;
            }
            Poll::Approved(approved) => {
                ensure!(cfg.expected == "approve", "unexpected approval");
                let session = approved.finish().await?;
                ensure!(session.profile.username == "admin", "unexpected account");
                client.revoke(&session.tokens).await?;
                break;
            }
            Poll::Expired => anyhow::bail!("unexpected expiry"),
            Poll::Pending(next) => login = next,
        }
    }
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn main() {}
