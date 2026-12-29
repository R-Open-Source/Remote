//! One local Remote client. Only native shells have access to this bridge.
//! No local HTTP server, network-facing UI or scriptable command runner.
mod account;
mod bridge;
mod media;
mod session;

use account::Account;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reign_client::route;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, watch};

const MAX_JPEG: usize = 2_000_000;

#[derive(Default)]
struct Output {
    events: VecDeque<Value>,
    snapshot: Value,
    frame: Option<Vec<u8>>,
    exporting: Option<account::Transfer>,
    mobile: Option<watch::Sender<Option<Vec<u8>>>>,
}

#[derive(Clone, Default)]
struct Ui(Arc<Mutex<Output>>);
impl Ui {
    fn event(&self, event: Value) -> Result<()> {
        let mut out = self.0.lock().unwrap();
        match event["type"].as_str() {
            Some("state") => {
                out.snapshot = event.clone();
                if event["phase"] != "live" {
                    out.frame = None;
                }
                out.events.retain(|v| {
                    v["type"] != "state" && (event["phase"] == "login" || v["type"] != "openUrl")
                });
            }
            Some("stopCapture") => {
                out.mobile = None;
                out.events
                    .retain(|v| !matches!(v["type"].as_str(), Some("input" | "capture")));
            }

            _ => ensure!(out.events.len() < 128, "本机界面没有及时响应"),
        }
        out.events.push_back(event);
        Ok(())
    }

    fn state(&self, state: &Value, phase: &str, msg: &str) {
        let mut event = state.clone();
        event["phase"] = phase.into();
        event["message"] = msg.into();
        let _ = self.event(event);
    }
}

enum Action {
    Command(Value),
    Import(String),
}

/// Synthetic network constraints for the integration probe. The native bridge
/// always uses Automatic. Each other mode can only remove connectivity.
#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Connectivity {
    Automatic,
    Isolated,
    OutboundOnly,
    PunchOnly,
    TcpOnly,
    Legacy,
}
impl Connectivity {
    fn direct(self, path: route::Paths) -> bool {
        match self {
            Self::Isolated | Self::PunchOnly => false,
            Self::TcpOnly => path == route::Paths::TcpTls,
            _ => true,
        }
    }
}

struct Session {
    ui: Ui,
    state: Value,
    actions: mpsc::Receiver<Value>,
    capture: Option<media::Active>,
    replies: (mpsc::Sender<Result<String>>, mpsc::Receiver<Result<String>>),
    interrupt: route::CancellationToken,
    frames: watch::Receiver<Option<Vec<u8>>>,
    network: Connectivity,
}

struct Dispatch {
    idle: mpsc::Sender<Action>,
    active: Option<mpsc::Sender<Value>>,
    cancel: watch::Sender<String>,
}

/// Handle used by the native bindings and the in-process interoperability test.
pub struct Client {
    ui: Ui,
    dispatch: Arc<Mutex<Dispatch>>,
    interrupt: route::CancellationToken,
    closed: route::CancellationToken,
}

impl Client {
    /// The caller must have entered a Tokio runtime.
    pub fn start(platform: &'static str) -> Self {
        Self::create(platform, Connectivity::Automatic)
    }

    /// No local interfaces, as on an isolated network. Never selectable from the UI.
    #[doc(hidden)]
    pub fn without_interfaces_for_test(platform: &'static str) -> Self {
        Self::create(platform, Connectivity::Isolated)
    }

    #[doc(hidden)]
    pub fn constrained_for_test(platform: &'static str, network: Connectivity) -> Self {
        Self::create(platform, network)
    }

    fn create(platform: &'static str, network: Connectivity) -> Self {
        let ui = Ui::default();
        let (idle, rx) = mpsc::channel(4);
        let (cancel, stops) = watch::channel(String::new());
        let dispatch = Arc::new(Mutex::new(Dispatch {
            idle,
            active: None,
            cancel,
        }));
        let closed = route::CancellationToken::new();
        let interrupt = route::CancellationToken::new();
        let client = Self {
            ui: ui.clone(),
            dispatch: dispatch.clone(),
            interrupt: interrupt.clone(),
            closed: closed.clone(),
        };
        let driver = Driver {
            platform,
            ui,
            dispatch,
            interrupt,
            closed,
            network,
            account: None,
        };
        tokio::spawn(driver.run(rx, stops));
        client
    }

    pub fn command(&self, cmd: Value) {
        let ty = cmd["type"].as_str().unwrap_or_default();
        let dispatch = self.dispatch.lock().unwrap();
        match ty {
            "ready" => {
                let mut out = self.ui.0.lock().unwrap();
                let state = out.snapshot.clone();
                if !state.is_null() && !out.events.iter().any(|v| v["type"] == "state") {
                    out.events.push_back(state);
                }
            }
            "stop" | "logout" | "captureError" => {
                let message = if ty == "captureError" {
                    cmd["message"].as_str().unwrap_or("共享屏幕失败")
                } else {
                    ""
                };
                dispatch
                    .cancel
                    .send_replace(message.chars().take(240).collect());
                if ty == "logout" {
                    let _ = dispatch.idle.try_send(Action::Command(cmd));
                }
            }
            "login" | "host" | "join" if dispatch.active.is_none() => {
                let _ = dispatch.idle.try_send(Action::Command(cmd));
            }
            "approve" | "input" | "rift" => {
                let phase = if ty == "approve" { "verify" } else { "live" };
                if self.ui.0.lock().unwrap().snapshot["phase"] != phase {
                    return;
                }
                if let Some(sender) = &dispatch.active
                    && sender.try_send(cmd).is_err()
                {
                    // Never silently lose a key-up or mouse-up event.
                    dispatch
                        .cancel
                        .send_replace("本机输入队列繁忙，已停止会话".into());
                }
            }
            _ => {}
        }
    }

    pub fn poll(&self) -> Option<Value> {
        let mut out = self.ui.0.lock().unwrap();
        if let Some(event) = out.events.pop_front() {
            return Some(event);
        }
        let jpeg = out.frame.take()?;
        drop(out);
        Some(json!({"type":"frame","jpeg":STANDARD.encode(jpeg)}))
    }

    pub fn frame(&self, jpeg: &[u8]) {
        if valid_jpeg(jpeg)
            && let Some(sender) = &self.ui.0.lock().unwrap().mobile
        {
            sender.send_replace(Some(jpeg.to_vec()));
        }
    }

    /// Used by the integration probe to model losing the active peer transport.
    /// Not part of the native bridge or the network protocol.
    #[doc(hidden)]
    pub fn interrupt_peer_for_test(&self) {
        self.interrupt.cancel();
    }

    pub fn import_login(&self, json: String) {
        let _ = self
            .dispatch
            .lock()
            .unwrap()
            .idle
            .try_send(Action::Import(json));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.closed.cancel();
    }
}

fn valid_jpeg(jpeg: &[u8]) -> bool {
    jpeg.len() <= MAX_JPEG && jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9])
}

struct Driver {
    platform: &'static str,
    ui: Ui,
    dispatch: Arc<Mutex<Dispatch>>,
    interrupt: route::CancellationToken,
    closed: route::CancellationToken,
    network: Connectivity,
    account: Option<Account>,
}

impl Driver {
    fn snapshot(&self) -> Value {
        let mut state = json!({
            "type":"state","phase":"offline","platform":self.platform,"issuer":"","user":"",
            "code":"","peer":"","role":"","fingerprint":"","control":false,"rift":false,
            "path":"","stun":"","message":""
        });
        if let Some(account) = &self.account {
            state["phase"] = "idle".into();
            state["issuer"] = account.issuer.clone().into();
            state["user"] = account.user.clone().into();
        }
        state
    }

    fn idle(&self, msg: &str) {
        let state = self.snapshot();
        self.ui.0.lock().unwrap().exporting = self.account.as_ref().map(Account::export);
        self.ui.state(&state, state["phase"].as_str().unwrap(), msg);
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Action>, mut stops: watch::Receiver<String>) {
        self.idle("");
        loop {
            let action = tokio::select! {
                biased;
                _ = self.closed.cancelled() => break,
                _ = stops.changed() => { self.idle(&stops.borrow_and_update()); continue; }
                action = rx.recv() => match action { Some(a) => a, None => break },
            };
            let (tx, actions) = mpsc::channel(128);
            self.dispatch.lock().unwrap().active = Some(tx);
            let closed = self.closed.clone();
            let message = tokio::select! {
                biased;
                _ = closed.cancelled() => break,
                _ = stops.changed() => stops.borrow_and_update().clone(),
                result = self.execute(action, actions) => match result {
                    Ok(()) => String::new(),
                    Err(e) => format!("{e}"),
                }
            };
            self.dispatch.lock().unwrap().active = None;
            self.idle(&message);
        }
    }

    async fn execute(&mut self, action: Action, actions: mpsc::Receiver<Value>) -> Result<()> {
        let cmd = match action {
            Action::Import(text) => {
                ensure!(self.account.is_none(), "请先退出当前账号");
                self.account = Some(Account::import(self.platform, &text).await?);
                return Ok(());
            }
            Action::Command(cmd) => cmd,
        };
        match cmd["type"].as_str() {
            Some("login") if self.account.is_none() => {
                let issuer = cmd["issuer"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .trim_end_matches('/');
                let mut state = self.snapshot();
                state["issuer"] = issuer.into();
                self.ui
                    .state(&state, "login", "请在系统浏览器完成 Reign 授权");
                self.account = Some(Account::login(self.platform, issuer, &self.ui).await?);
                Ok(())
            }
            Some("logout") => {
                self.ui.0.lock().unwrap().exporting = None;
                if let Some(a) = self.account.take() {
                    a.logout()
                        .await
                        .context("已退出本机，远端撤销失败，请在 Reign 中检查授权")?;
                }
                Ok(())
            }
            Some("host" | "join") => {
                let mut state = self.snapshot();
                let host = cmd["type"] == "host";
                let code = if host {
                    format!("{:08}", rand::random_range(0..100_000_000u32))
                } else {
                    cmd["code"].as_str().unwrap_or_default().to_owned()
                };
                ensure!(
                    code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()),
                    "请输入 8 位共享码"
                );
                state["role"] = if host { "host" } else { "viewer" }.into();
                self.ui.state(&state, "waiting", "正在连接 Reign");
                let account = self.account.as_mut().context("请先登录 Reign")?;
                let conn = account
                    .connect()
                    .await
                    .context("Reign 授权失效或 Route 不可用，请检查网络并重新登录")?;
                let mut session = Session {
                    ui: self.ui.clone(),
                    state,
                    actions,
                    capture: None,
                    frames: watch::channel(None).1,
                    replies: mpsc::channel(16),
                    interrupt: self.interrupt.clone(),
                    network: self.network,
                };
                let result = tokio::select! {
                    biased;
                    failure = account.renew(&conn) => failure,
                    result = session.run(&conn, host, code) => result,
                };
                conn.close();
                result
            }
            _ => bail!("操作不适用于当前状态"),
        }
    }
}
