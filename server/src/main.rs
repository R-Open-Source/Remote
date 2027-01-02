//! Remote's only server entry point is an authenticated Reign reverse Route.
mod managed;
mod rooms;
#[cfg(test)]
mod tests;

use managed::{Pairing, Settings};
use reign_service::{
    Audit, Bootstrap, CallContext, LogEvent, LogLevel, Outcome,
    route::{
        self, Admission, Call, CallLimits, CiphertextHandler, Code, Codec, Fragment, Host, Mode,
        Open, Protection, Result, SessionInfo, Stream,
    },
};
use rooms::{Device, Dial, Membership, Port, Registry, Signal, Space};
use serde::Deserialize;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{sleep_until, timeout};

const SIGNAL: &str = "session.attach";
const DEVICES: &str = "devices.attach";
const OBSERVE: &str = "udp.observe";
const RELAY: &str = "relay.attach";
const PAIRED: &str = r#"{"type":"paired"}"#;
const PONG: &str = r#"{"type":"pong"}"#;

struct Remote {
    pairing: Pairing,
    settings: Settings,
    audit: Audit,
}

fn subject(open: &Open) -> Result<Device> {
    let ctx = CallContext::from_open(open)?;
    if open.service_id != "remote"
        || open.api_major != 1
        || !matches!(
            (open.operation.as_str(), open.mode),
            (OBSERVE, Mode::Unary) | (SIGNAL | DEVICES | RELAY, Mode::Bidi)
        )
        || open.space_hint.is_some()
        || open.idempotency_key.is_some()
        || ctx.app_id != "remote"
        || ctx.scope != "remote:connect"
        || !matches!(ctx.client_id, "remote-desktop" | "remote-mobile")
        || ctx.connection_epoch == 0
        || ctx.generation == 0
    {
        return Err(Code::Forbidden);
    }
    Ok(Device {
        space: Space {
            issuer: ctx.issuer.to_owned(),
            subject: ctx.sub.to_owned(),
            id: ctx.space_id.to_owned(),
            epoch: ctx.connection_epoch,
            generation: ctx.generation,
        },
        session: ctx.session_id.to_owned(),
        grant: ctx.grant_id.to_owned(),
        client: ctx.client_id.to_owned(),
    })
}

// Emit fixed vocabulary only. Reign associates the authenticated actor and
// request with its own records. A missing audit acknowledgement fails closed.
async fn record(audit: &Audit, call: &Call, action: &'static str, outcome: Outcome) -> Result<()> {
    let ctx = CallContext::from_open(&call.open)?;
    let accepted = audit.record(&ctx, action, outcome).await;
    let event = if accepted.is_ok() {
        LogEvent::new(
            if matches!(outcome, Outcome::Success) {
                LogLevel::Info
            } else {
                LogLevel::Warn
            },
            action,
        )
    } else {
        LogEvent::new(LogLevel::Error, "审计确认失败").error_code("audit_unconfirmed")
    };
    let _ = event.request(&ctx, &call.open.operation).emit();
    accepted.map_err(|_| Code::OutcomeUnknown)
}

fn limits(message_max: u32, bps: u32) -> CallLimits {
    CallLimits {
        message_max,
        bytes_per_second: Some(bps),
        idle: Duration::from_secs(60),
        lifetime: Duration::from_secs(3600),
    }
}

impl Remote {
    fn admit(&self, open: &Open) -> Result<Admission> {
        let device = subject(open)?;
        // Bootstrap replaces the request ID with Reign's trusted reference.
        let mut a = Admission::new("remote", open.budget_ms.min(5000));
        match (open.operation.as_str(), open.codec, open.protection) {
            (OBSERVE, Codec::Json, Protection::Transport) => {
                if !self.settings.stun_server.is_empty()
                    || CallContext::from_open(open)?.udp_source.is_none()
                {
                    return Err(Code::Unavailable);
                }
                a.budget_ms = a.budget_ms.min(2000);
                a.limits.message_max = 256;
                a.context = Some(Arc::new(device));
            }
            (SIGNAL | DEVICES, Codec::Json, Protection::Transport) => {
                a.context = Some(Arc::new(device));
                a.limits = limits(32 * 1024, 128 * 1024);
            }
            (RELAY, Codec::Bytes, Protection::EndToEnd) => {
                if !self.settings.allow_relay {
                    return Err(Code::Forbidden);
                }
                let (lease, port) = self.pairing.registry.relay(&device)?;
                a.revoked = lease.stop.child_token();
                a.ciphertext = Some(Arc::new(Relay {
                    audit: self.audit.clone(),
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
impl Host for Remote {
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
        if call.open.operation == OBSERVE {
            // The address comes exclusively from the authenticated reverse
            // OPEN. The peer cannot ask the service to contact a destination.
            let endpoint = CallContext::from_open(&call.open)?
                .udp_source
                .ok_or(Code::Unavailable)?;
            let first = stream.recv().await?.ok_or(Code::InvalidArgument)?;
            let query: Observation = parse_object(&first)?;
            if stream.recv().await?.is_some() {
                return Err(Code::InvalidArgument);
            }
            let stop = self.pairing.registry.observe(device, &query.session)?;
            return tokio::select! {
                biased;
                _ = stop.cancelled() => Err(Code::Revoked),
                _ = call.cancelled.cancelled() => Err(Code::Cancelled),
                result = async {
                    record(&self.audit, &call, "udp.observe", Outcome::Success).await?;
                    stream.send(serde_json::json!({"endpoint":endpoint}).to_string()).await
                } => result,
            };
        }
        if call.open.operation == DEVICES {
            return tokio::select! {
                biased;
                _ = call.cancelled.cancelled() => Err(Code::Cancelled),
                result = self.devices(device, stream, &call) => result,
            };
        }
        let reserve = async {
            let first = timeout(Duration::from_secs(10), stream.recv())
                .await
                .map_err(|_| Code::Deadline)??
                .ok_or(Code::InvalidArgument)?;
            match parse_object::<Start>(&first)? {
                Start::Dial(dial) => Ok::<_, Code>((
                    false,
                    self.pairing
                        .reserve(device.clone(), dial, call.cancelled.clone())
                        .await?,
                    "device.call",
                )),
                Start::Answer { request } => Ok((
                    true,
                    self.pairing.registry.answer(device, &request)?,
                    "device.answer",
                )),
            }
        };
        let (host, mut signal, action) = match reserve.await {
            Ok(value) => value,
            Err(code) => {
                let outcome = if code == Code::Internal {
                    Outcome::Failure
                } else {
                    Outcome::Denied
                };
                record(&self.audit, &call, "session.deny", outcome).await?;
                return Err(code);
            }
        };
        let stop = signal.membership.stop.clone();
        tokio::select! {
            biased;
            _ = call.cancelled.cancelled() => Err(Code::Cancelled),
            _ = stop.cancelled() => Err(Code::Revoked),
            result = async {
                record(&self.audit,&call,action,Outcome::Success).await?;
                signal.run(host,stream,self,&call).await
            } => result,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Start {
    Dial(Dial),
    Answer { request: String },
}

impl Remote {
    async fn devices(&self, device: &Device, stream: &mut Stream, call: &Call) -> Result<()> {
        let first = timeout(Duration::from_secs(10), stream.recv())
            .await
            .map_err(|_| Code::Deadline)??
            .ok_or(Code::InvalidArgument)?;
        let input = parse_object(&first)?;
        let listing = self.pairing.registry.register(device, input)?;
        record(&self.audit, call, "device.list", Outcome::Success).await?;
        if call.cancelled.is_cancelled() {
            return Err(Code::Cancelled);
        }
        let db = &self.pairing.db;
        listing.save(db).await?;
        stream.send(listing.snapshot(db).await?.to_string()).await?;
        let mut deadline = tokio::time::Instant::now() + Duration::from_secs(24);
        loop {
            tokio::select! {
                _ = sleep_until(deadline) => return Err(Code::Deadline),
                _ = listing.changed.notified() => {
                    let snapshot=listing.snapshot(db).await?;
                    stream.send(snapshot.to_string()).await?;
                }
                msg = stream.recv() => {
                    let Some(raw) = msg? else { return Ok(()); };
                    if raw.as_ref() != br#"{"type":"ping"}"# {
                        return Err(Code::InvalidArgument);
                    }
                    deadline = tokio::time::Instant::now()+Duration::from_secs(24);
                    stream.send(PONG).await?;
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    session: String,
}

#[derive(Deserialize)]
struct MessageType {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    paths: Option<u8>,
}

fn parse_object<T: serde::de::DeserializeOwned>(msg: &[u8]) -> Result<T> {
    // Serde can deserialize structs positionally from arrays, which aren't
    // part of the signaling protocol.
    if !msg.trim_ascii_start().starts_with(b"{") {
        return Err(Code::InvalidArgument);
    }
    serde_json::from_slice(msg).map_err(|_| Code::InvalidArgument)
}

fn signal_kind(msg: &[u8]) -> Result<MessageType> {
    let msg: MessageType = parse_object(msg)?;
    match msg.kind.as_str() {
        "" => Err(Code::InvalidArgument),
        "waiting" | "paired" | "pong" => Err(Code::Forbidden),
        _ => Ok(msg),
    }
}

impl Signal {
    async fn run(
        &mut self,
        host: bool,
        stream: &mut Stream,
        service: &Remote,
        call: &Call,
    ) -> Result<()> {
        let mut active = false;
        let mut stage = "commit";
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
                    let msg = signal_kind(&bytes)?;
                    let kind = msg.kind.as_str();
                    if kind == "ping" {
                        if msg.paths == Some(2) && stage == "commit" { self.advertise(); }
                        stream.send(PONG).await?;
                        continue;
                    }
                    if !active || msg.paths.is_some() { return Err(Code::Forbidden); }
                    match (stage,kind) {
                        ("commit","commit") => stage = "hello",
                        ("hello","hello") => {
                            // Both clients advertise before COMMIT. A reserved
                            // PONG immediately before HELLO identifies policy
                            // as originating at the service, never the peer.
                            if self.negotiated() {
                                let policy = serde_json::json!({"type":"pong","paths":{
                                    "stun":service.settings.stun_server,
                                    "relay":service.settings.allow_relay
                                }});
                                self.port.send.try_send(policy.to_string().into()).map_err(|_|Code::Busy)?;
                            }
                            stage = "approved";
                        }
                        ("approved","approved") => {
                            record(&service.audit,call,"session.approve",Outcome::Success).await?;
                            if call.cancelled.is_cancelled() { return Err(Code::Cancelled); }
                            self.approve();
                            stage = "active";
                        }
                        ("active","sealed") if self.approved() && self.negotiated() => {}
                        ("active","candidates") if host && self.approved() && !self.negotiated() => {}
                        ("active","selected") if !host && self.approved() && !self.negotiated() => {}
                        ("active","switch") if self.approved() && service.settings.allow_relay => {}
                        _ => {
                            record(&service.audit,call,"session.deny",Outcome::Denied).await?;
                            return Err(Code::Forbidden);
                        }
                    }
                    self.port.send.try_send(bytes).map_err(|_| Code::Busy)?;
                }
            }
        }
    }
}

/// A reservation has exactly one peer. Fragment forwarding preserves message
/// boundaries without reassembling screenshots or blocking the reverse direction.
struct Relay {
    audit: Audit,
    _membership: Membership,
    port: Mutex<Option<Port<Fragment>>>,
}

#[route::async_trait]
impl CiphertextHandler for Relay {
    async fn dispatch_ciphertext(&self, call: Call, stream: &mut Stream) -> Result<()> {
        if call.cancelled.is_cancelled() {
            return Err(Code::Cancelled);
        }
        let mut port = self.port.lock().unwrap().take().ok_or(Code::Conflict)?;
        let (tx, rx) = stream.parts();
        let upload = async {
            // The Reign gateway binds an audit request after reverse OPEN.
            // Receipt of a first fragment proves that forwarding has started.
            let mut audited = false;
            while let Some(part) = rx.recv_fragment().await? {
                if part.bytes.is_empty() {
                    return Err(Code::InvalidArgument);
                }
                if !audited {
                    record(&self.audit, &call, "relay.attach", Outcome::Success).await?;
                    audited = true;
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
            _ = call.cancelled.cancelled() => Err(Code::Cancelled),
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
    let settings = Settings::load(&b)?;
    let audit = b.audit()?;
    let legacy = managed::validate_version(&b)?;
    let pairing = Pairing {
        registry: Registry::new(settings.rooms_per_space),
        max_misses: settings.misses_per_minute,
        db: managed::database(&b)
            .await
            .map_err(|_| anyhow::anyhow!("Remote 数据库校验或迁移失败"))?,
    };
    let db = pairing.db.clone();
    b.serve_with_init(
        Arc::new(Remote {
            pairing,
            settings,
            audit,
        }),
        async move {
            if let Some(old) = legacy {
                managed::import_legacy(&db, old)
                    .await
                    .map_err(|_| anyhow::anyhow!("Remote 旧版数据导入失败"))?;
            }
            let _ = LogEvent::new(LogLevel::Info, "Remote 受管资源已就绪").emit();
            Ok(())
        },
    )
    .await
}
