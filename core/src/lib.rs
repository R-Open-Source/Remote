//! One local Remote client. Only native shells have access to this bridge.
//! No local HTTP server, network-facing UI or scriptable command runner.
mod account;
mod bridge;
mod devices;
mod media;
mod quick;
mod session;
mod trust;

use account::{Account, Pending};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use devices::{Directory, Target};
use reign_client::route;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, watch};
use trust::Store;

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
                out.events
                    .retain(|v| v["type"] != "state" && v["type"] != "lan");
            }
            Some("lan") => {
                // Each update is a complete list, scoped to one offline view.
                if out.snapshot["phase"] != "offline" {
                    return Ok(());
                }
                out.events.retain(|v| v["type"] != "lan");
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

    async fn discover(self, request: u64) {
        use remote_link::lan::{self, SearchEnd};
        let mut addresses = Vec::new();
        let end = lan::discover(|item| {
            addresses.push(item);
            let _ = self.event(json!({
                "type":"lan", "request":request, "addresses":addresses, "done":false
            }));
        })
        .await;
        let message = match end {
            SearchEnd::NoNetwork => "请连接 Wi-Fi 或有线局域网，也可以手动输入地址。",
            SearchEnd::Permission => "请允许访问本地网络后再试。",
            SearchEnd::TimedOut => "搜索超时，请检查本地网络权限或手动输入地址。",
            SearchEnd::Complete => "未找到 Reign。请检查网络和访问权限，其他端口请手动填写。",
        };
        let _ = self.event(json!({
            "type":"lan", "request":request, "addresses":addresses, "done":true, "message":message
        }));
    }
}

enum Action {
    Command(Value),
    Import(String),
    Discovery { request: u64, cancel: bool },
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
    observation: Option<session::Observation>,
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
        Self::create(platform, Connectivity::Automatic, Store::default())
    }

    /// No local interfaces, as on an isolated network. Never selectable from the UI.
    #[doc(hidden)]
    pub fn without_interfaces_for_test(platform: &'static str) -> Self {
        Self::create(platform, Connectivity::Isolated, Store::default())
    }

    #[doc(hidden)]
    pub fn constrained_for_test(platform: &'static str, network: Connectivity) -> Self {
        Self::create(platform, network, Store::default())
    }

    fn create(platform: &'static str, network: Connectivity, store: Store) -> Self {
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
            pending: None,
            directory: Directory::default(),
            quick: quick::Source::default(),
            store,
        };
        tokio::spawn(driver.run(rx, stops));
        client
    }

    pub fn command(&self, cmd: Value) {
        let ty = cmd["type"].as_str().unwrap_or_default();
        let dispatch = self.dispatch.lock().unwrap();
        match ty {
            "shutdown" => self.closed.cancel(),
            "ready" => {
                let mut out = self.ui.0.lock().unwrap();
                let state = out.snapshot.clone();
                if !state.is_null() && !out.events.iter().any(|v| v["type"] == "state") {
                    out.events.push_back(state);
                }
            }
            "discoverLan" | "cancelLan"
                if dispatch.active.is_none()
                    && self.ui.0.lock().unwrap().snapshot["phase"] == "offline"
                    && cmd.as_object().is_some_and(|fields| fields.len() == 2) =>
            {
                if let Some(request) = cmd["request"]
                    .as_u64()
                    .filter(|n| (1..=u32::MAX as u64).contains(n))
                {
                    let _ = dispatch.idle.try_send(Action::Discovery {
                        request,
                        cancel: ty == "cancelLan",
                    });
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
            "login" | "link" | "confirmLink" | "trust" | "authenticate" | "deviceKey"
            | "forget" | "acceptCall" | "connectDevice" | "refreshDevices" | "renameDevice"
            | "machine" | "quickLogin" | "quickDecide"
                if dispatch.active.is_none() =>
            {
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
    pending: Option<Pending>,
    directory: Directory,
    quick: quick::Source,
    store: Store,
}

impl Driver {
    fn snapshot(&self) -> Value {
        let mut state = json!({
            "type":"state","phase":"offline","platform":self.platform,"issuer":"","user":"",
            "peer":"","role":"","fingerprint":"","control":false,"rift":false,
            "path":"","stun":"","serverProbe":false,"message":""
        });
        if let Some(account) = &self.account {
            state["phase"] = "idle".into();
            state["issuer"] = account.address().into();
            state["user"] = account.user.clone().into();
        }
        state
    }

    fn idle(&self, msg: &str) {
        let mut state = self.snapshot();
        let mut message = msg;
        if let Some(pending) = &self.pending {
            pending.render(&mut state);
        } else if self.account.is_none() {
            match self.store.summary() {
                Ok((last, public, bound)) => {
                    state["savedAddress"] = last.into();
                    state["devicePublic"] = public.into();
                    state["boundId"] = bound.into();
                }
                Err(_) if message.is_empty() => {
                    message = "无法读取本机配对信息，请检查应用存储权限"
                }
                Err(_) => (),
            }
        }
        if self.account.as_ref().is_some_and(Account::listed) {
            self.directory.render(&mut state);
            if self.account.as_ref().is_some_and(|a| a.can_approve) {
                self.quick.render(&mut state);
            }
        }
        self.ui.0.lock().unwrap().exporting = self
            .account
            .as_ref()
            .filter(|a| self.platform == "iOS" && a.primary() && self.directory.incoming.is_some())
            .and_then(Account::export)
            .map(|mut transfer| {
                transfer.incoming = self.directory.incoming.clone();
                transfer
            });
        self.ui
            .state(&state, state["phase"].as_str().unwrap(), message);
    }

    async fn cancel_login(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.cancel().await;
        }
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Action>, mut stops: watch::Receiver<String>) {
        self.idle("");
        let mut search = None;
        loop {
            if let Some(account) = self.account.as_mut()
                && self.directory.connection().is_some()
            {
                self.quick.resume(account);
            }
            let deadline = self.pending.as_ref().map(|p| p.deadline);
            let action = tokio::select! {
                biased;
                _ = self.closed.cancelled() => break,
                _ = stops.changed() => {
                    search = None;
                    let message = stops.borrow_and_update().clone();
                    self.cancel_login().await;
                    self.quick.disable().await;
                    if self.directory.incoming.is_some(){self.directory.reset();}
                    self.idle(&message); continue;
                }
                _ = async { if let Some(time)=deadline { tokio::time::sleep_until(time).await; } }, if deadline.is_some() => {
                    self.cancel_login().await;
                    self.idle("登录已超时，请重新连接"); continue;
                }
                action = rx.recv() => match action { Some(a) => a, None => break },
                _ = self.quick.changed() => {
                    self.idle("");
                    continue;
                }
                change = self.directory.poll(self.account.as_mut(), &self.store, self.platform), if self.account.is_some() => {
                    if change.is_err() {
                        self.quick.disable().await;
                        self.directory.unavailable();
                        if self.account.as_ref().is_some_and(Account::invalidated) {
                            self.account=None;
                            self.directory.reset();
                            self.idle("登录已失效，请重新登录");
                        } else { self.idle(""); }
                        continue;
                    }
                    if self.directory.incoming.is_none() || self.platform=="iOS" {
                        self.idle("");
                        continue;
                    }
                    // This command can only originate from the authenticated
                    // directory, never from a WebView. It opens verification,
                    // without granting capture or sending any input.
                    Action::Command(json!({"type":"answer"}))
                }
                _ = async { if let Some((_, work)) = &mut search { work.await; } }, if search.is_some() => {
                    search = None;
                    continue;
                }
            };
            if let Action::Command(cmd) = &action
                && cmd["type"] == "machine"
            {
                if self.account.is_none() && self.pending.is_none() {
                    self.directory.machine = cmd["name"].as_str().unwrap_or_default().to_owned();
                }
                continue;
            }
            // Search is owned by this loop, so cancelling, signing in or
            // closing the client drops every outstanding check before login.
            if let Action::Discovery { request, cancel } = action {
                if cancel {
                    if search.as_ref().is_some_and(|(id, _)| *id == request) {
                        search = None;
                    }
                } else if self.account.is_none() && self.pending.is_none() {
                    search = Some((request, Box::pin(self.ui.clone().discover(request))));
                }
                continue;
            }
            search = None;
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
            if self.account.as_ref().is_some_and(Account::invalidated) {
                self.quick.disable().await;
                self.account = None;
                self.directory.reset();
            }
            self.dispatch.lock().unwrap().active = None;
            self.idle(&message);
        }
        self.quick.disable().await;
        self.directory.reset();
        let _ = self.ui.event(json!({"type":"shutdownComplete"}));
    }

    async fn execute(&mut self, action: Action, actions: mpsc::Receiver<Value>) -> Result<()> {
        let mut cmd = match action {
            Action::Discovery { .. } => unreachable!("handled by the idle loop"),
            Action::Import(text) => {
                ensure!(
                    self.account.is_none() && self.pending.is_none(),
                    "请先退出当前账号"
                );
                self.account = Some(Account::import(self.platform, &self.store, &text).await?);
                return Ok(());
            }
            Action::Command(cmd) => cmd,
        };
        match cmd["type"].as_str() {
            Some("quickLogin") if matches!(self.platform, "macOS" | "Windows") => {
                ensure!(cmd["enabled"].is_boolean(), "请确认是否允许 Rift 请求登录");
                if cmd["enabled"] == true {
                    ensure!(
                        self.account
                            .as_ref()
                            .is_some_and(|a| a.primary() && a.can_approve)
                            && self.directory.connection().is_some()
                            && self.directory.incoming.is_none(),
                        "请等待设备列表连接完成"
                    );
                    self.quick.enable(cmd["password"].take())?;
                } else {
                    self.quick.revoke().await?;
                }
                Ok(())
            }
            Some("quickDecide")
                if matches!(self.platform, "macOS" | "Windows")
                    && self.account.is_some()
                    && self.directory.incoming.is_none() =>
            {
                self.quick.decide(&cmd)
            }
            Some("refreshDevices")
                if self.account.is_some() && self.directory.incoming.is_none() =>
            {
                self.quick.pause().await;
                self.directory.reset();
                Ok(())
            }
            Some("renameDevice") if self.account.is_some() => {
                self.quick.pause().await;
                self.directory
                    .rename(&self.store, cmd["name"].as_str().unwrap_or_default())
            }
            Some("deviceKey") if self.account.is_none() && self.pending.is_none() => self
                .store
                .device_key()
                .await
                .context("生成或保存设备密钥失败"),
            Some("forget") if self.account.is_none() && self.pending.is_none() => {
                ensure!(cmd["confirm"] == true, "请确认清除本机配对记录");
                self.store.forget().context("清除本机配对记录失败")
            }
            Some("link") if self.account.is_none() && self.pending.is_none() => {
                self.pending = Some(Pending::inspect(cmd["value"].as_str().unwrap_or_default())?);
                Ok(())
            }
            Some("login") if self.account.is_none() && self.pending.is_none() => {
                self.ui.state(&self.snapshot(), "login", "正在连接 Reign");
                self.pending = Some(Pending::start(self.platform, &self.store, &cmd).await?);
                Ok(())
            }
            Some("trust" | "confirmLink" | "authenticate") if self.account.is_none() => {
                ensure!(
                    self.pending.as_ref().is_some_and(|p| p.matches(&cmd)),
                    "请重新确认当前登录请求"
                );
                let pending = self.pending.take().context("请先连接服务器")?;
                if cmd["type"] != "authenticate" {
                    self.ui.state(&self.snapshot(), "login", "正在获取授权信息");
                    self.pending = Some(pending.trust(self.platform, &self.store, &cmd).await?);
                } else {
                    self.ui.state(&self.snapshot(), "login", "正在登录 Reign");
                    let (account, opt_in) = pending.approve(cmd).await?;
                    self.account = Some(account);
                    if opt_in {
                        self.quick.enable(Value::Null)?;
                    }
                }
                Ok(())
            }
            Some("logout") => {
                self.cancel_login().await;
                self.quick.disable().await;
                self.directory.reset();
                self.ui.0.lock().unwrap().exporting = None;
                if let Some(a) = self.account.take() {
                    a.logout()
                        .await
                        .context("已退出本机，远端撤销失败，请在 Reign 中检查授权")?;
                }
                Ok(())
            }
            Some(kind @ ("acceptCall" | "connectDevice" | "answer")) if self.pending.is_none() => {
                // A remote operator must never approve a login on this device.
                self.quick.pause().await;
                let mut state = self.snapshot();
                let account = self.account.as_mut().context("请先登录 Reign")?;
                let target = match kind {
                    "connectDevice" => self.directory.dial(
                        cmd["id"].as_str().unwrap_or_default(),
                        cmd["viewOnly"] == true,
                    )?,
                    "answer" => {
                        Target::Answer(self.directory.incoming.clone().context("请求已过期")?)
                    }
                    "acceptCall" if self.platform == "iOS" => Target::Answer(
                        account
                            .incoming
                            .take()
                            .or_else(|| self.directory.incoming.clone())
                            .context("观看请求已过期")?,
                    ),
                    _ => bail!("没有待确认的连接请求"),
                };
                state["role"] = if target.host() { "host" } else { "viewer" }.into();
                state["viewOnly"] = target.view_only().into();
                state["peerName"] = target.peer().name.clone().into();
                state["peer"] = target.peer().platform.clone().into();
                self.ui.0.lock().unwrap().exporting = None;
                self.ui.state(&state, "waiting", "正在连接 Reign");
                let presence = self.directory.take();
                let (conn, listing) = match presence {
                    Some(online) => (online.conn, Some(online.stream)),
                    None => {
                        ensure!(!account.listed() && target.host(), "设备列表连接已关闭");
                        let conn = account
                            .connect()
                            .await
                            .context("Reign 授权失效或 Route 不可用，请检查网络并重新登录")?;
                        (conn, None)
                    }
                };
                let mut session = Session {
                    ui: self.ui.clone(),
                    state,
                    actions,
                    capture: None,
                    frames: watch::channel(None).1,
                    replies: mpsc::channel(16),
                    interrupt: self.interrupt.clone(),
                    network: self.network,
                    observation: account.observation(&conn),
                };
                let result = tokio::select! {
                    biased;
                    failure = account.renew(&conn) => failure,
                    result = session.run(&conn, target, listing) => result,
                };
                conn.close();
                result
            }
            _ => bail!("操作不适用于当前状态"),
        }
    }
}
