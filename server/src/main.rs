//! Remote's only server entry point is an authenticated Reign reverse Route.
mod rooms;
#[cfg(test)]
mod tests;

use reign_service::{
    Bootstrap,
    route::{
        self, Admission, Call, CallLimits, CiphertextHandler, Code, Codec, Fragment, Host, Mode,
        Open, Protection, Result, SessionInfo, Stream, Value,
    },
};
use rooms::{Device, Join, Membership, Port, Registry, Side, Signal, Space};
use serde::Deserialize;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{sleep_until, timeout};

const SIGNAL: &str = "session.attach";
const RELAY: &str = "relay.attach";
const WAITING: &str = r#"{"type":"waiting"}"#;
const PAIRED: &str = r#"{"type":"paired"}"#;
const PONG: &str = r#"{"type":"pong"}"#;

fn subject(open: &Open) -> Result<Device> {
    let ctx = open.context.as_ref().ok_or(Code::Forbidden)?;
    let field = |name: &str| ctx.get(name).ok_or(Code::Forbidden);
    let text = |name: &str| -> Result<&str> {
        let s = field(name)?.text()?;
        if s.is_empty() {
            return Err(Code::Forbidden);
        }
        Ok(s)
    };
    let number = |name: &str| -> Result<u64> {
        let n = field(name)?.uint()?;
        if n == 0 {
            return Err(Code::Forbidden);
        }
        Ok(n)
    };
    if open.service_id != "remote"
        || open.api_major != 1
        || open.mode != Mode::Bidi
        || open.space_hint.is_some()
        || open.idempotency_key.is_some()
        || text("app_id")? != "remote"
        || text("service_id")? != open.service_id
        || text("operation")? != open.operation
        || number("api_major")? != 1
        || !matches!(text("client_id")?, "remote-desktop" | "remote-mobile")
        || !matches!(field("scopes")?, Value::Array(v) if v.len()==1 && v[0].text()? == "remote:connect")
    {
        return Err(Code::Forbidden);
    }
    Ok(Device {
        space: Space {
            issuer: text("issuer")?.into(),
            subject: text("sub")?.into(),
            id: text("space_id")?.into(),
            epoch: number("connection_epoch")?,
            generation: number("generation")?,
        },
        session: text("session_id")?.into(),
        grant: text("grant_id")?.into(),
        client: text("client_id")?.into(),
    })
}

fn limits(message_max: u32, bps: u32) -> CallLimits {
    CallLimits {
        message_max,
        bytes_per_second: Some(bps),
        idle: Duration::from_secs(60),
        lifetime: Duration::from_secs(3600),
    }
}

impl Registry {
    fn admit(&self, open: &Open) -> Result<Admission> {
        let device = subject(open)?;
        // Bootstrap replaces the request ID with Reign's trusted reference.
        let mut a = Admission::new("remote", open.budget_ms.min(5000));
        match (open.operation.as_str(), open.codec, open.protection) {
            (SIGNAL, Codec::Json, Protection::Transport) => {
                a.context = Some(Arc::new(device));
                a.limits = limits(32 * 1024, 128 * 1024);
            }
            (RELAY, Codec::Bytes, Protection::EndToEnd) => {
                let (lease, port) = self.relay(&device)?;
                a.revoked = lease.stop.child_token();
                a.ciphertext = Some(Arc::new(Relay {
                    _membership: lease,
                    port: Mutex::new(Some(port)),
                }));
                a.limits = limits(4 * 1024 * 1024, 16 * 1024 * 1024);
            }
            _ => return Err(Code::Forbidden),
        }
        Ok(a)
    }
}

#[route::async_trait]
impl Host for Registry {
    async fn authorize(&self, _: &SessionInfo, open: &Open) -> Result<Admission> {
        self.admit(open)
    }

    async fn dispatch(&self, call: Call, stream: &mut Stream) -> Result<()> {
        let device = call
            .admission
            .context
            .as_ref()
            .and_then(|d| d.downcast_ref::<Device>())
            .ok_or(Code::Forbidden)?;
        let first = timeout(Duration::from_secs(10), stream.recv())
            .await
            .map_err(|_| Code::Deadline)??
            .ok_or(Code::InvalidArgument)?;
        let join: Join = parse_object(&first)?;
        let host = join.role == Side::Host;
        let mut signal = self.join(device.clone(), join)?;
        let stop = signal.membership.stop.clone();
        tokio::select! {
            biased;
            _ = stop.cancelled() => Err(Code::Revoked),
            result = signal.run(host, stream) => result,
        }
    }
}

#[derive(Deserialize)]
struct MessageType {
    #[serde(rename = "type")]
    kind: String,
}

fn parse_object<T: serde::de::DeserializeOwned>(msg: &[u8]) -> Result<T> {
    // Serde can deserialize structs positionally from arrays, which aren't
    // part of the signaling protocol.
    if !msg.trim_ascii_start().starts_with(b"{") {
        return Err(Code::InvalidArgument);
    }
    serde_json::from_slice(msg).map_err(|_| Code::InvalidArgument)
}

fn signal_kind(msg: &[u8]) -> Result<String> {
    let msg: MessageType = parse_object(msg)?;
    match msg.kind.as_str() {
        "" => Err(Code::InvalidArgument),
        "waiting" | "paired" | "pong" => Err(Code::Forbidden),
        _ => Ok(msg.kind),
    }
}

impl Signal {
    async fn run(&mut self, host: bool, stream: &mut Stream) -> Result<()> {
        if host {
            stream.send(WAITING).await?;
        }
        let mut active = false;
        loop {
            tokio::select! {
                biased;
                _ = self.paired.cancelled(), if !active => {
                    stream.send(PAIRED).await?;
                    active = true;
                }
                _ = sleep_until(self.expires), if !active => return Err(Code::Deadline),
                next = self.port.recv.recv(), if active => {
                    stream.send(next.ok_or(Code::Cancelled)?).await?;
                }
                request = stream.recv() => {
                    let Some(bytes) = request? else { return Ok(()) };
                    if signal_kind(&bytes)? == "ping" {
                        stream.send(PONG).await?;
                    } else if active {
                        self.port.send.try_send(bytes).map_err(|_| Code::Busy)?;
                    } else {
                        return Err(Code::Forbidden);
                    }
                }
            }
        }
    }
}

/// A reservation has exactly one peer. Fragment forwarding preserves message
/// boundaries without reassembling screenshots or blocking the reverse direction.
struct Relay {
    _membership: Membership,
    port: Mutex<Option<Port<Fragment>>>,
}

#[route::async_trait]
impl CiphertextHandler for Relay {
    async fn dispatch_ciphertext(&self, _: Call, stream: &mut Stream) -> Result<()> {
        let mut port = self.port.lock().unwrap().take().ok_or(Code::Conflict)?;
        let (tx, rx) = stream.parts();
        let upload = async {
            while let Some(part) = rx.recv_fragment().await? {
                if part.bytes.is_empty() {
                    return Err(Code::InvalidArgument);
                }
                port.send.send(part).await.map_err(|_| Code::Cancelled)?;
            }
            Ok(())
        };
        let download = async {
            while let Some(part) = port.recv.recv().await {
                tx.send_fragment(part.bytes, part.eom).await?;
            }
            Err(Code::Cancelled)
        };
        tokio::select! {
            r = upload => r,
            r = download => r,
        }
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let b = Bootstrap::read()?;
    anyhow::ensure!(
        b.registration.service_id == "remote"
            && b.registration.release == env!("CARGO_PKG_VERSION")
            && b.registration.api_major == 1,
        "incompatible Remote registration"
    );
    b.serve(Arc::new(Registry::default())).await
}
