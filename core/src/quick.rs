//! Only a locally opted-in desktop grant may prompt for a Rift login.
//! Reign owns the Route protocol, secure per-user files and offer lifetimes.
//! The WebView gets a one-time UI nonce, never an offer or request identifier.
use crate::{Account, account::now};
use anyhow::{Result, bail, ensure};
use reign_client::{
    NativeClient, Tokens,
    quick::{Decision, Publisher, Request},
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};
use zeroize::Zeroizing;

const RIFT: &str = "rift-desktop";
const UNAVAILABLE: &str = "快捷登录已停止，请稍后重试。";
const MISSING: &str = "请在 Reign 中启用 Rift 并允许本机快捷登录。";
const EXPIRED: &str = "此次登录请求已结束，请在 Rift 中重新发起。";
const INVALID: &str = "快捷登录请求未通过核验。";
type Reply<T> = std::result::Result<T, &'static str>;

fn allowed(scope: &str) -> bool {
    let mut scopes = scope.split_ascii_whitespace().collect::<Vec<_>>();
    scopes.sort_unstable();
    scopes == ["offline_access", "profile"]
        || scopes
            == [
                "offline_access",
                "profile",
                "rift:connect",
                "rift:manage",
                "rift:sync",
            ]
}

fn readable(label: &str) -> bool {
    !label.trim().is_empty() && label.chars().count()<=192 &&
        !label.chars().any(|c|c.is_control() || matches!(c, '\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

struct Prompt {
    request: Request,
    nonce: String,
}

impl Prompt {
    fn matches(&self, other: &Request) -> bool {
        let r = &self.request;
        r.id() == other.id()
            && r.expires_at == other.expires_at
            && r.user_code == other.user_code
            && r.client_id == other.client_id
            && r.username == other.username
            && r.name == other.name
            && r.scope == other.scope
            && r.permissions
                .iter()
                .map(|p| (&p.id, &p.label))
                .eq(other.permissions.iter().map(|p| (&p.id, &p.label)))
    }
    fn display(&self) -> Value {
        let r = &self.request;
        let permissions = r
            .permissions
            .iter()
            .map(|p| json!({"id":p.id,"label":p.label}))
            .collect::<Vec<_>>();
        json!({"nonce":self.nonce,"name":r.name,"clientId":r.client_id,"username":r.username,
            "digits":r.user_code,"expires":r.expires_at,"permissions":permissions})
    }
}

async fn pending(publisher: &mut Publisher) -> Reply<Vec<Request>> {
    let list = publisher.pending().await.map_err(|_| UNAVAILABLE)?;
    for (index, r) in list.iter().enumerate() {
        if r.client_id != RIFT
            || r.username != publisher.username()
            || !allowed(&r.scope)
            || !readable(&r.name)
            || r.permissions.iter().any(|p| !readable(&p.label))
            || list[..index].iter().any(|prev| prev.id() == r.id())
        {
            return Err(INVALID);
        }
    }
    Ok(list)
}

struct Choice {
    nonce: String,
    approve: bool,
}
struct Worker {
    user: String,
    status: watch::Sender<Value>,
    choices: mpsc::Receiver<Choice>,
    refresh: mpsc::Receiver<Tokens>,
    password: Option<Zeroizing<String>>,
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
async fn publish(publisher: &mut Publisher) -> Reply<()> {
    use reign_client::quick::{Directory, Disclosure};
    let directory = Directory::system().map_err(|_| UNAVAILABLE)?;
    publisher
        .publish_local(&directory, &[RIFT], Disclosure::FingerprintOnly)
        .await
        .map_err(|_| "无法发布本机登录提示，请检查应用授权和目录权限。")?;
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
async fn publish(_: &mut Publisher) -> Reply<()> {
    Err(UNAVAILABLE)
}

impl Worker {
    async fn listen(&mut self, publisher: &mut Publisher) -> Reply<()> {
        if publisher.username() != self.user {
            return Err(INVALID);
        }
        if !publisher.targets().iter().any(|target| target == RIFT) {
            return Err(MISSING);
        }
        if !publisher.enabled() {
            let Some(mut password) = self.password.take() else {
                self.status.send_replace(json!({"mode":"password"}));
                return Ok(());
            };
            publisher
                .enable(std::mem::take(&mut *password))
                .await
                .map_err(|_| "未开启，请核对当前账号密码和 Reign 授权。")?;
        }
        self.password = None;
        publish(publisher).await?;
        self.status.send_replace(json!({"mode":"on"}));
        // Use the SDK's polling methods, including empty lists so cancelled
        // requests are removed even when there is no replacement prompt.
        let mut poll = Instant::now();
        let mut renew = Instant::now() + Duration::from_secs(60);
        let mut current: Option<Prompt> = None;
        let mut count = 0usize;
        loop {
            tokio::select! {
                biased;
                fresh = self.refresh.recv() => {
                    let fresh = fresh.ok_or(UNAVAILABLE)?;
                    publisher.reauthenticate(&fresh).await.map_err(|_|UNAVAILABLE)?;
                }
                _ = tokio::time::sleep_until(renew) => {
                    publisher.renew().await.map_err(|_|UNAVAILABLE)?;
                    renew = Instant::now()+Duration::from_secs(60);
                }
                action = self.choices.recv() => {
                    let Some(choice)=action else {return Ok(())};
                    let Some(prompt)=&current else {continue};
                    if choice.nonce != prompt.nonce {continue}
                    if !pending(publisher).await?.iter().any(|r|prompt.matches(r)) {return Err(EXPIRED)}
                    let decision=if choice.approve {Decision::Approve} else {Decision::Deny};
                    publisher.decide(&prompt.request,decision).await.map_err(|_|EXPIRED)?;
                    current=None;
                    count=0;
                    self.status.send_replace(json!({"mode":"on"}));
                    poll=Instant::now()+Duration::from_secs(2);
                }
                _ = tokio::time::sleep_until(poll) => {
                    let requests = pending(publisher).await?;
                    let size=requests.len();
                    let unchanged=current.as_ref().is_some_and(|p|requests.iter().any(|r|p.matches(r)));
                    if !unchanged && (size!=0 || current.is_some()) {
                        current=requests.into_iter().next().map(|request|Prompt{
                            request,nonce:format!("{:032x}",rand::random::<u128>())
                        });
                    }
                    if (!unchanged && current.is_some()) || count!=size {
                        count=size;
                        self.status.send_replace(json!({"mode":"on","count":count,
                            "request":current.as_ref().map(Prompt::display)}));
                    }
                    poll=Instant::now()+Duration::from_secs(2);
                }
            }
        }
    }

    async fn run(
        mut self,
        client: NativeClient,
        proof: Tokens,
        mut stop: oneshot::Receiver<bool>,
    ) -> bool {
        let attempt = tokio::select! {
            biased;
            _ = &mut stop => return false,
            result = client.quick_publisher(&proof) => result,
        };
        drop(proof);
        let Ok(mut publisher) = attempt else {
            self.status
                .send_replace(json!({"mode":"off","message":UNAVAILABLE}));
            return false;
        };
        let (disable, result) = tokio::select! {
            biased;
            choice = &mut stop => (choice.unwrap_or(false),Ok(())),
            result = self.listen(&mut publisher) => (false,result),
        };
        if let Err(msg) = result {
            // Do not leave a grant enabled after publication fails. A stale
            // account or a failed revocation must not be reported as success.
            let confirmed = !publisher.enabled()
                || (publisher.username() == self.user && publisher.disable().await.is_ok());
            let message = if confirmed {
                msg
            } else {
                "本机提示已关闭，请在 Reign 检查审批权限是否已撤销。"
            };
            self.status
                .send_replace(json!({"mode":"off","message":message}));
            return confirmed;
        }
        if disable {
            // Explicit opt-out also revokes the grant's approval permission.
            publisher.disable().await.is_ok()
        } else {
            // A remote session must not inherit local approval capability.
            // The SDK removes the hint first, including when Route is down.
            matches!(
                timeout(Duration::from_millis(650), publisher.withdraw()).await,
                Ok(Ok(()))
            )
        }
    }
}

struct Active {
    stop: oneshot::Sender<bool>,
    job: JoinHandle<bool>,
    choices: mpsc::Sender<Choice>,
    status: watch::Receiver<Value>,
}

#[derive(Default)]
pub(super) struct Source {
    enabled: bool,
    active: Option<Active>,
    last: Value,
    password: Option<Zeroizing<String>>,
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
    pub fn enable(&mut self, password: Value) -> Result<()> {
        ensure!(!self.enabled && self.active.is_none(), "快捷登录正在处理");
        if let Value::String(value) = password {
            let secret = Zeroizing::new(value);
            ensure!(
                self.last["mode"] == "password" && !secret.is_empty() && secret.len() <= 4096,
                "请先确认当前账号"
            );
            self.password = Some(secret);
        } else {
            ensure!(password.is_null(), "无效的快捷登录请求")
        }
        self.enabled = true;
        self.last = Value::Null;
        Ok(())
    }
    pub fn resume(&mut self, account: &mut Account) {
        if !self.enabled || self.active.is_some() {
            return;
        }
        let Ok((client, proof, refresh)) = account.quick_channel() else {
            self.enabled = false;
            self.password = None;
            self.last = json!({"mode":"off","message":UNAVAILABLE});
            return;
        };
        let (tx, status) = watch::channel(json!({"mode":"starting"}));
        let (choices, rx) = mpsc::channel(1);
        let (stop, end) = oneshot::channel();
        let worker = Worker {
            user: account.user.clone(),
            status: tx,
            choices: rx,
            refresh,
            password: self.password.take(),
        };
        let job = tokio::spawn(worker.run(client, proof, end));
        self.active = Some(Active {
            job,
            choices,
            stop,
            status,
        });
    }
    pub async fn changed(&mut self) {
        let Some(active) = &mut self.active else {
            return std::future::pending().await;
        };
        let closed = active.status.changed().await.is_err();
        let view = active.status.borrow_and_update().clone();
        if closed || view["mode"] == "off" || view["mode"] == "password" {
            self.enabled = false;
            self.active = None;
            self.last = if matches!(view["mode"].as_str(), Some("off" | "password")) {
                view
            } else {
                json!({"mode":"off","message":UNAVAILABLE})
            };
        }
    }
    pub fn decide(&self, cmd: &Value) -> Result<()> {
        let Some(active) = &self.active else {
            bail!(EXPIRED)
        };
        let view = active.status.borrow();
        let req = &view["request"];
        let Some(nonce) = req["nonce"].as_str() else {
            bail!(EXPIRED)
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
    async fn stop(&mut self, revoke: bool) -> bool {
        self.password = None;
        if let Some(worker) = self.active.take() {
            let _ = worker.stop.send(revoke);
            return worker.job.await.unwrap_or(false);
        }
        true
    }
    pub async fn pause(&mut self) {
        self.stop(false).await;
    }
    pub async fn disable(&mut self) {
        self.enabled = false;
        self.last = Value::Null;
        self.pause().await;
    }
    pub async fn revoke(&mut self) -> Result<()> {
        self.enabled = false;
        self.last = Value::Null;
        ensure!(
            self.stop(true).await,
            "本机提示已关闭，请在 Reign 检查审批权限是否已撤销。"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
