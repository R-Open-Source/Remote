//! Account-scoped presence. The WebView sees device labels, never the
//! installation secret, incoming ticket, Route session ID or grant.
use crate::{Account, Store};
use anyhow::{Context, Result, bail, ensure};
use reign_client::route::{CallLimits, Codec, Connection, Mode, Open, Protection, Stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::{Instant, sleep_until, timeout};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Peer {
    pub id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Incoming {
    pub request: String,
    #[serde(rename = "viewOnly")]
    pub view_only: bool,
    pub peer: Peer,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "lowercase")]
enum Update {
    Devices {
        local: Peer,
        devices: Vec<Entry>,
        incoming: Option<Incoming>,
    },
    Pong,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    peer: Peer,
    status: String,
    #[serde(rename = "lastLogin")]
    last: i64,
}

pub(super) enum Target {
    Dial(Peer, bool),
    Answer(Incoming),
}

impl Target {
    pub fn host(&self) -> bool {
        matches!(self, Self::Answer(_))
    }
    pub fn peer(&self) -> &Peer {
        match self {
            Self::Dial(p, _) => p,
            Self::Answer(i) => &i.peer,
        }
    }
    pub fn view_only(&self) -> bool {
        match self {
            Self::Dial(p, view) => *view || p.platform == "iOS",
            Self::Answer(i) => i.view_only,
        }
    }
    pub fn payload(&self) -> Value {
        match self {
            Self::Dial(p, view) => json!({"target":p.id, "viewOnly":view}),
            Self::Answer(i) => json!({"request":i.request}),
        }
    }
}

pub(super) struct Online {
    pub conn: Connection,
    pub stream: Stream,
    ping: Instant,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct Directory {
    pub machine: String,
    name: String,
    devices: Vec<Entry>,
    pub incoming: Option<Incoming>,
    live: Option<Online>,
    legacy: bool,
    retry: Option<Instant>,
}

fn clean(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(48)
        .collect::<String>()
        .trim()
        .to_string()
}

impl Directory {
    pub fn connection(&self) -> Option<&Connection> {
        self.live.as_ref().map(|online| &online.conn)
    }

    pub fn render(&self, state: &mut Value) {
        state["directory"] = (if self.legacy {
            "legacy"
        } else if self.live.is_some() {
            "ready"
        } else if self.retry.is_some() {
            "unavailable"
        } else {
            "loading"
        })
        .into();
        state["deviceName"] = if self.name.is_empty() {
            self.machine.clone()
        } else {
            self.name.clone()
        }
        .into();
        state["devices"] = json!(self.devices);
        if let Some(request) = &self.incoming {
            state["incoming"] = json!(request.peer);
        }
    }
    pub fn rename(&mut self, store: &Store, name: &str) -> Result<()> {
        ensure!(
            self.incoming.is_none() && self.live.is_some(),
            "请先完成当前请求"
        );
        ensure!(
            !name.trim().is_empty() && clean(name) == name,
            "请输入 1 到 48 个字符的设备名"
        );
        store.identity(Some(name)).context("无法保存设备名")?;
        self.name = name.to_owned();
        self.reset();
        Ok(())
    }
    pub fn dial(&self, id: &str, view_only: bool) -> Result<Target> {
        ensure!(
            self.incoming.is_none() && self.live.is_some(),
            "设备列表已变化，请重试"
        );
        let entry = self
            .devices
            .iter()
            .find(|d| d.peer.id == id && d.status == "online")
            .context("设备已离线或正在连接")?;
        Ok(Target::Dial(
            entry.peer.clone(),
            view_only || entry.peer.platform == "iOS",
        ))
    }
    pub fn take(&mut self) -> Option<Online> {
        let connection = self.live.take();
        self.reset();
        connection
    }
    pub fn reset(&mut self) {
        if let Some(online) = self.live.take() {
            online.conn.close();
        }
        self.devices.clear();
        self.incoming = None;
        self.retry = None;
        self.legacy = false;
    }
    pub fn unavailable(&mut self) {
        self.reset();
        self.retry = Some(Instant::now() + Duration::from_secs(5));
    }
    pub async fn poll(
        &mut self,
        account: Option<&mut Account>,
        store: &Store,
        platform: &str,
    ) -> Result<()> {
        let Some(account) = account.filter(|a| a.listed() && !self.legacy) else {
            return std::future::pending().await;
        };
        if let Some(start) = self.retry {
            sleep_until(start).await;
        }
        if self.live.is_none() {
            let (seed, name) = match &store.0 {
                Some(_) => store.identity(None)?,
                None => (rand::random(), String::new()),
            };
            let key = format!(
                "{:x}",
                Sha256::new()
                    .chain_update(b"remote/device/1")
                    .chain_update(seed)
                    .chain_update(serde_json::to_vec(&account.scope)?)
                    .finalize()
            );
            let name = if name.is_empty() {
                clean(&self.machine)
            } else {
                name
            };
            self.name = if name.is_empty() {
                format!(
                    "{} · {:04X}",
                    platform,
                    u16::from_be_bytes(Sha256::digest(key.as_bytes())[..2].try_into().unwrap())
                )
            } else {
                name
            };
            let connect = async {
                let conn = account.connect().await?;
                let operations = crate::session::operations(&conn).await?;
                if !operations.iter().any(|op| op == "devices.attach") {
                    conn.close();
                    return Ok::<_, anyhow::Error>(None);
                }
                let open = Open::new(
                    "remote",
                    1,
                    "devices.attach",
                    Mode::Bidi,
                    Codec::Json,
                    Protection::Transport,
                    5000,
                );
                let mut stream = conn
                    .open_with(
                        open,
                        CallLimits {
                            message_max: 32768,
                            ..Default::default()
                        },
                    )
                    .await?;
                stream
                    .send(json!({"key":key,"platform":platform,"name":self.name}).to_string())
                    .await?;
                Ok(Some(Online {
                    conn,
                    stream,
                    ping: Instant::now() + Duration::from_secs(6),
                    deadline: Instant::now() + Duration::from_secs(12),
                }))
            };
            self.live = timeout(Duration::from_secs(20), connect).await??;
            if self.live.is_none() {
                self.legacy = true;
                self.retry = None;
                return Ok(());
            }
        }
        let online = self.live.as_mut().unwrap();
        loop {
            tokio::select! {
                biased;
                _=sleep_until(online.deadline)=>bail!("设备列表连接超时"),
                result=account.renew(&online.conn)=>return result,
                _=sleep_until(online.ping)=>{
                    timeout(Duration::from_secs(3),online.stream.send(r#"{"type":"ping"}"#)).await??;
                    online.ping=Instant::now()+Duration::from_secs(6);
                }
                response=online.stream.recv()=>{
                    let bytes=response?.context("设备列表已关闭")?;
                    match serde_json::from_slice(&bytes)? {
                        Update::Pong=>online.deadline=Instant::now()+Duration::from_secs(18),
                        Update::Devices{local,devices,incoming}=>{
                            ensure!(local.platform==platform && local.name==self.name && devices.len()<=32,
                                "无效的设备列表");
                            self.devices=devices;
                            self.incoming=incoming;
                            self.retry=None;
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
}
