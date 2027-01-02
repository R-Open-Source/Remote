//! Opt-in source for Rift's desktop quick-login v1. This uses the already
//! authenticated Reign connection. It never exports an access token or a
//! server address, and never grants access to a Remote desktop session.
mod files;

use crate::{Store, account::now};
use anyhow::{Result, ensure};
use files::{Offer, Publisher};
use reign_client::route::{CancellationToken, Code, Codec, Connection, Mode, Open, Protection};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};

const UNSUPPORTED: &str = "当前 Reign 未开放快捷登录，请在 Rift 中登录。";
const INVALID: &str = "快捷登录请求未通过核验。";
const UNAVAILABLE: &str = "快捷登录已停止，请稍后重试。";
const STORAGE: &str = "无法安全更新本机登录提示，请检查目录权限或其他窗口。";
const EXPIRED: &str = "此次登录请求已结束，请在 Rift 中重新发起。";
const TARGET: &str = "rift-desktop";
const POLL: Duration = Duration::from_secs(2);

fn printable(s: &str, max: usize) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= max
        && !s.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lease {
    offer_id: String,
    expires_at: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    requests: Vec<Request>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ack {
    ok: bool,
}
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Permission {
    id: String,
    label: String,
}
#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Request {
    request_id: String,
    client_id: String,
    name: String,
    username: String,
    user_code: String,
    expires_at: u64,
    scope: String,
    permissions: Vec<Permission>,
}

impl Request {
    fn valid(&self, user: &str, time: u64) -> bool {
        const BASIC: &[&str] = &["offline_access", "profile"];
        const SYNC: &[&str] = &[
            "offline_access",
            "profile",
            "rift:connect",
            "rift:manage",
            "rift:sync",
        ];
        let mut scopes = self.scope.split(' ').collect::<Vec<_>>();
        scopes.sort_unstable();
        let mut ids = self
            .permissions
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        self.client_id == TARGET
            && self.username == user
            && printable(&self.name, 96)
            && printable(&self.request_id, 512)
            && self.expires_at > time
            && self.expires_at <= time + 120
            && self.user_code.len() == 6
            && self.user_code.bytes().all(|b| b.is_ascii_digit())
            && (scopes == BASIC || scopes == SYNC)
            && scopes == ids
            && self.permissions.iter().all(|p| printable(&p.label, 192))
    }
    fn display(&self, nonce: &str) -> Value {
        json!({"name":self.name,"username":self.username,"digits":self.user_code,
            "expires":self.expires_at,"permissions":self.permissions,"nonce":nonce})
    }
}

type Reply<T> = std::result::Result<T, &'static str>;

async fn call<T: DeserializeOwned>(conn: &Connection, method: &str, body: Value) -> Reply<T> {
    let open = Open::new(
        "core",
        1,
        method,
        Mode::Unary,
        Codec::Json,
        Protection::Transport,
        8000,
    );
    let bytes = timeout(Duration::from_secs(8), conn.unary(open, body.to_string()))
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(|code| match code {
            Code::NotFound | Code::Version | Code::Forbidden if method == "quick.publish" => {
                UNSUPPORTED
            }
            Code::NotFound | Code::Unauthenticated | Code::Revoked => EXPIRED,
            Code::Busy => "快捷登录请求较多，请稍后重试。",
            _ => UNAVAILABLE,
        })?;
    if bytes.len() > 16 * 1024 || !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(INVALID);
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID)
}

struct Choice {
    nonce: String,
    approve: bool,
}

struct Worker {
    conn: Connection,
    user: String,
    root: String,
    publisher: Publisher,
    status: watch::Sender<Value>,
    actions: mpsc::Receiver<Choice>,
    leases: Vec<Lease>,
}

impl Worker {
    async fn publish(&mut self) -> Reply<Instant> {
        let next: Lease = call(
            &self.conn,
            "quick.publish",
            json!({"target_client_id":TARGET}),
        )
        .await?;
        let offer = Offer {
            offer_id: next.offer_id.clone(),
            username: self.user.clone(),
            expires_at: next.expires_at,
            trusted_root: self.root.clone(),
        };
        let time = now();
        if !offer.valid(time) {
            return Err(INVALID);
        }
        let renew =
            Instant::now() + Duration::from_secs(((offer.expires_at - time) / 2).clamp(1, 60));
        // An issuer can rotate IDs during renewal. Publish just the newest
        // hint, but keep earlier requests reachable until their own expiry.
        self.leases
            .retain(|l| l.expires_at > time && l.offer_id != next.offer_id);
        self.leases.push(next);
        if self.leases.len() > 8 {
            return Err(INVALID);
        }
        self.publisher.publish(offer).map_err(|_| STORAGE)?;
        Ok(renew)
    }
    async fn pending(&self) -> Reply<Vec<Request>> {
        let time = now();
        if self.leases.last().is_none_or(|l| l.expires_at <= time) {
            return Err(EXPIRED);
        }
        let mut list = Vec::<Request>::new();
        for (index, lease) in self.leases.iter().rev().enumerate() {
            if lease.expires_at <= time {
                continue;
            }
            let result = call(
                &self.conn,
                "quick.pending",
                json!({"offer_id":lease.offer_id}),
            )
            .await;
            let Pending { requests } = match result {
                Err(EXPIRED) if index > 0 => continue,
                other => other?,
            };
            for req in requests {
                if !req.valid(&self.user, now()) {
                    return Err(INVALID);
                }
                if let Some(same) = list.iter().find(|r| r.request_id == req.request_id) {
                    if same != &req {
                        return Err(INVALID);
                    }
                } else {
                    list.push(req);
                }
            }
        }
        Ok(list)
    }

    async fn apply(&self, req: &Request, approve: bool) -> Reply<()> {
        // A stale click cannot authorize a replacement request or wider scope.
        if !self.pending().await?.contains(req) || req.expires_at <= now() {
            return Err(EXPIRED);
        }
        let decision = if approve { "approve" } else { "deny" };
        let ack: Ack = call(
            &self.conn,
            "quick.decide",
            json!({
                "request_id":req.request_id, "decision":decision
            }),
        )
        .await?;
        if !ack.ok {
            return Err(EXPIRED);
        }
        Ok(())
    }

    async fn listen(&mut self) -> Reply<()> {
        let mut renew = self.publish().await?;
        self.status.send_replace(json!({"mode":"on"}));
        let mut check = Instant::now();
        let mut current: Option<(Request, String)> = None;
        let mut answered = Vec::<(String, u64)>::new();
        loop {
            tokio::select! {
                biased;
                _ = sleep_until(renew) => renew = self.publish().await?,
                action = self.actions.recv() => {
                    let Some(choice) = action else { return Ok(()) };
                    let Some((req, nonce)) = &current else { continue };
                    if choice.nonce != *nonce { continue }
                    self.apply(req, choice.approve).await?;
                    answered.push((req.request_id.clone(), req.expires_at));
                    current = None;
                    self.status.send_replace(json!({"mode":"on"}));
                    check = Instant::now() + POLL;
                }
                _ = sleep_until(check) => {
                    let mut list = self.pending().await?;
                    answered.retain(|(_, deadline)| *deadline > now());
                    list.retain(|r| !answered.iter().any(|(id, _)| *id == r.request_id));
                    if !current.as_ref().is_some_and(|(r, _)| list.contains(r)) {
                        if let Some(req) = list.into_iter().next() {
                            let nonce = format!("{:032x}", rand::random::<u128>());
                            self.status.send_replace(json!({"mode":"on","request":req.display(&nonce)}));
                            current = Some((req, nonce));
                        } else if current.take().is_some() {
                            self.status.send_replace(json!({"mode":"on"}));
                        }
                    }
                    check = Instant::now() + POLL;
                }
            }
        }
    }
    async fn run(mut self, cancel: CancellationToken) {
        let conn = self.conn.clone();
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>Ok(()),
            _=conn.closed()=>Err(UNAVAILABLE),
            result=self.listen()=>result,
        };
        // First remove the local hint, even if Route has gone away. Server
        // expiry and grant revocation independently limit an unconfirmed exit.
        let mut removed = self.publisher.remove();
        if removed.is_err() {
            tokio::time::sleep(Duration::from_millis(40)).await;
            removed = self.publisher.remove();
        }
        let _ = timeout(Duration::from_millis(600), async {
            for lease in self.leases.iter().rev() {
                let _ =
                    call::<Ack>(&conn, "quick.withdraw", json!({"offer_id":lease.offer_id})).await;
            }
        })
        .await;
        let message = if removed.is_err() {
            STORAGE
        } else {
            result.err().unwrap_or("")
        };
        self.status
            .send_replace(json!({"mode":"off","message":message}));
    }
}

struct Active {
    cancel: CancellationToken,
    job: JoinHandle<()>,
    choices: mpsc::Sender<Choice>,
    status: watch::Receiver<Value>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Default)]
pub(super) struct Source {
    enabled: bool,
    active: Option<Active>,
    last: Value,
}

fn local_base() -> Option<PathBuf> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        directories::BaseDirs::new().map(|d| d.data_local_dir().to_owned())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        None
    }
}

impl Source {
    pub fn render(&self, state: &mut Value) {
        if matches!(state["platform"].as_str(), Some("Windows" | "macOS")) {
            state["quickLogin"] = if let Some(active) = &self.active {
                active.status.borrow().clone()
            } else if self.enabled {
                json!({"mode":"starting"})
            } else if self.last.is_object() {
                self.last.clone()
            } else {
                json!({"mode":"off"})
            };
        }
    }
    pub fn enable(&mut self) -> Result<()> {
        ensure!(local_base().is_some(), STORAGE);
        self.enabled = true;
        self.last = Value::Null;
        Ok(())
    }
    pub fn resume(&mut self, conn: &Connection, user: &str, root: &str, store: &Store) {
        if !self.enabled || self.active.is_some() {
            return;
        }
        let Some(base) = local_base().filter(|_| store.0.is_some()) else {
            self.enabled = false;
            self.last = json!({"mode":"off","message":STORAGE});
            return;
        };
        self.start(
            conn.clone(),
            user.into(),
            root.into(),
            Publisher::new(base, store.clone()),
        );
    }
    fn start(&mut self, conn: Connection, user: String, root: String, publisher: Publisher) {
        let (tx, status) = watch::channel(json!({"mode":"starting"}));
        let (choices, actions) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let worker = Worker {
            conn,
            user,
            root,
            publisher,
            actions,
            status: tx,
            leases: Vec::new(),
        };
        self.active = Some(Active {
            job: tokio::spawn(worker.run(cancel.clone())),
            choices,
            status,
            cancel,
        });
    }
    pub async fn changed(&mut self) {
        let Some(active) = &mut self.active else {
            return std::future::pending().await;
        };
        let closed = active.status.changed().await.is_err();
        let view = active.status.borrow_and_update().clone();
        if closed || view["mode"] == "off" {
            self.enabled = false;
            self.active = None;
            self.last = if view["mode"] == "off" {
                view
            } else {
                json!({"mode":"off","message":UNAVAILABLE})
            };
        }
    }
    pub fn decide(&self, cmd: &Value) -> Result<()> {
        let Some(active) = &self.active else {
            anyhow::bail!(EXPIRED)
        };
        let view = active.status.borrow();
        let req = &view["request"];
        let Some(nonce) = req["nonce"].as_str() else {
            anyhow::bail!(EXPIRED)
        };
        ensure!(
            cmd["nonce"] == nonce
                && cmd["approve"].is_boolean()
                && req["expires"].as_u64().unwrap_or_default() > now(),
            EXPIRED
        );
        active
            .choices
            .try_send(Choice {
                nonce: nonce.into(),
                approve: cmd["approve"] == true,
            })
            .map_err(|_| anyhow::anyhow!(EXPIRED))
    }
    pub async fn pause(&mut self) {
        if let Some(mut worker) = self.active.take() {
            worker.cancel.cancel();
            let _ = (&mut worker.job).await;
        }
    }
    pub async fn disable(&mut self) {
        self.enabled = false;
        self.last = Value::Null;
        self.pause().await;
    }
}

#[cfg(test)]
mod tests;
