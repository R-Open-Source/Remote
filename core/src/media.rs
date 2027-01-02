//! The only place a peer message may turn into local input or a Rift launch.
//! Endpoints exchange permissions inside the authenticated channel, never
//! accepting requests to elevate them on the fly.
use crate::{Session, Ui, valid_jpeg};
use anyhow::{Context, Result, bail, ensure};
use reign_client::route;
use remote_link::Channel;
use route::CancellationToken;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, interval, sleep_until, timeout},
};

pub fn has_rift(platform: &str) -> bool {
    #[cfg(any(target_os = "macos", windows))]
    if matches!(platform, "macOS" | "Windows") {
        return remote_rift::available();
    }
    let _ = platform;
    false
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Message {
    Ready {
        host: bool,
        control: bool,
        rift: bool,
        fingerprint: String,
    },
    Input {
        event: Value,
    },
    Rift,
    Notice {
        message: String,
    },
    Tick,
}

fn input_ok(event: &Value) -> bool {
    let coordinate = |k: &str| event[k].as_f64().is_some_and(|v| (0.0..=1.0).contains(&v));
    let scroll = |k: &str| event[k].as_f64().is_some_and(|v| v.abs() <= 10_000.0);
    match event["kind"].as_str() {
        Some("release") => true,
        Some("pointer") => {
            coordinate("x")
                && coordinate("y")
                && matches!(event["button"].as_u64(), Some(0 | 2))
                && matches!(event["action"].as_str(), Some("move" | "down" | "up"))
        }
        Some("scroll") => scroll("dx") && scroll("dy"),
        Some("text") => event["text"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 4096),
        Some("key") => {
            event["code"]
                .as_str()
                .is_some_and(|s| s.is_ascii() && (1..=32).contains(&s.len()))
                && event["down"].is_boolean()
        }
        Some("system") => matches!(event["action"].as_str(), Some("back" | "home" | "recents")),
        _ => false,
    }
}

fn packet(msg: Message) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(&msg)?;
    ensure!(raw.len() <= 16384, "控制消息过长");
    Ok(raw)
}

fn parse(bytes: &[u8]) -> Result<Message> {
    ensure!(bytes.len() <= 16384, "控制消息过长");
    serde_json::from_slice(bytes).context("无法识别的远程操作")
}

pub(super) struct Active {
    ui: Ui,
    cancel: CancellationToken,
    desktop: Option<mpsc::Sender<Value>>,
    replies: mpsc::Sender<Result<String>>,
    mobile: bool,
    last_rift: Option<Instant>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel();
        if self.mobile {
            let _ = self.ui.event(json!({"type":"stopCapture"}));
        }
    }
}

impl Active {
    fn open(session: &mut Session, replies: mpsc::Sender<Result<String>>) -> Result<Self> {
        let ui = session.ui.clone();
        let control = session.state["control"] == true;
        let mobile = matches!(session.state["platform"].as_str(), Some("Android" | "iOS"));
        let cancel = CancellationToken::new();
        let desktop = if mobile {
            let (tx, frames) = watch::channel(None);
            session.frames = frames;
            ui.0.lock().unwrap().mobile = Some(tx);
            ui.event(json!({"type":"capture","control":control}))?;
            None
        } else {
            #[cfg(any(target_os = "macos", windows))]
            {
                let (commands, mut rx) = mpsc::channel(128);
                let (tx, frames) = watch::channel(None);
                session.frames = frames;
                let stop = cancel.clone();
                let reply = replies.clone();
                std::thread::Builder::new()
                    .name("Remote capture".into())
                    .spawn(move || {
                        let mut run = || -> Result<()> {
                            if stop.is_cancelled() {
                                return Ok(());
                            }
                            let mut display = remote_platform::Desktop::new(control)?;
                            let mut next = Instant::now();
                            while !stop.is_cancelled() {
                                for _ in 0..32 {
                                    let Ok(event) = rx.try_recv() else { break };
                                    if stop.is_cancelled() {
                                        return Ok(());
                                    }
                                    if let Err(e) = display.input(&event) {
                                        let _ = reply.try_send(Ok(e.to_string()));
                                    }
                                }
                                if Instant::now() >= next {
                                    next = Instant::now() + Duration::from_millis(80);
                                    let bytes = display.capture()?;
                                    if !bytes.is_empty() {
                                        ensure!(valid_jpeg(&bytes), "截屏编码异常或超过上限");
                                        tx.send_replace(Some(bytes));
                                    }
                                } else {
                                    std::thread::sleep(Duration::from_millis(4));
                                }
                            }
                            Ok(())
                        };
                        if let Err(e) = run() {
                            let _ = reply.try_send(Err(e));
                        }
                    })?;
                Some(commands)
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            bail!("本平台没有桌面采集接口");
        };
        Ok(Self {
            ui,
            cancel,
            desktop,
            replies,
            mobile,
            last_rift: None,
        })
    }

    pub(super) fn suspend(&self) -> Result<()> {
        if self.mobile {
            self.ui
                .0
                .lock()
                .unwrap()
                .events
                .retain(|e| e["type"] != "input");
            self.input(json!({"kind":"release"}))?;
        }
        Ok(())
    }

    fn input(&self, event: Value) -> Result<()> {
        ensure!(input_ok(&event), "对端输入格式无效");
        if let Some(tx) = &self.desktop {
            tx.try_send(event)
                .map_err(|_| anyhow::anyhow!("控制队列已满，停止共享"))
        } else {
            self.ui.event(json!({"type":"input","event":event}))
        }
    }

    fn rift(&mut self) -> Result<()> {
        if self
            .last_rift
            .is_some_and(|t| t.elapsed() < Duration::from_secs(12))
        {
            let _ = self
                .replies
                .try_send(Ok("请稍后再打开新的 Rift 终端".into()));
            return Ok(());
        }
        self.last_rift = Some(Instant::now());
        #[cfg(any(target_os = "macos", windows))]
        {
            let reply = self.replies.clone();
            let cancel = self.cancel.clone();
            tokio::task::spawn_blocking(move || {
                let message = remote_rift::open_if(|| !cancel.is_cancelled())
                    .unwrap_or_else(|e| e.to_string());
                let _ = reply.try_send(Ok(message));
            });
        }
        Ok(())
    }
}

impl Session {
    async fn permissions(&mut self, channel: &mut Channel, host: bool) -> Result<()> {
        let fingerprint = self.state["fingerprint"]
            .as_str()
            .context("缺少会话指纹")?
            .to_owned();
        channel
            .tx
            .send(packet(Message::Ready {
                host,
                control: host && self.state["control"] == true,
                rift: host && self.state["rift"] == true,
                fingerprint: fingerprint.clone(),
            })?)
            .await
            .context("权限协商失败")?;
        let first = channel.rx.recv().await.context("对端已断开")?;
        let Message::Ready {
            host: remote_host,
            control,
            rift,
            fingerprint: peer_fp,
        } = parse(&first)?
        else {
            bail!("对端没有确认本次权限")
        };
        ensure!(
            remote_host != host && fingerprint == peer_fp,
            "会话身份不一致"
        );
        if !host {
            ensure!(!control || self.state["peer"] != "iOS", "iOS 仅支持观看");
            ensure!(!control || self.state["viewOnly"] != true, "本次只允许观看");
            ensure!(!rift || control, "Rift 权限无效");
            self.state["control"] = control.into();
            self.state["rift"] = rift.into();
        }
        self.state["path"] = channel.path.clone().into();
        Ok(())
    }

    // A closed or timed-out data path can switch once. Malformed messages,
    // consent failures and local capture errors must instead terminate.
    pub async fn live(&mut self, channel: &mut Channel, host: bool) -> Result<bool> {
        timeout(Duration::from_secs(10), self.permissions(channel, host))
            .await
            .context("核对会话权限超时")??;
        let control = self.state["control"] == true;
        let rift = self.state["rift"] == true;

        if host && self.capture.is_none() {
            self.capture = Some(Active::open(self, self.replies.0.clone())?);
        } else if host {
            // Replay only the latest still frame from this same capture.
            self.frames.mark_changed();
        }
        let events = &mut self.replies.1;
        while self.actions.try_recv().is_ok() {}
        self.ui.state(&self.state, "live", "");
        let mut heartbeat = interval(Duration::from_secs(2));
        let mut deadline = Instant::now() + Duration::from_secs(9);
        let mut seen_frame = false;
        loop {
            let outbound = tokio::select! {
                _ = self.interrupt.cancelled(), if channel.path != "Relay" => return Ok(true),
                _ = sleep_until(deadline) => return Ok(true),
                _ = heartbeat.tick() => Message::Tick,
                changed = self.frames.changed(), if host => {
                    if changed.is_err() {
                        if let Ok(Err(e)) = events.try_recv() { return Err(e); }
                        bail!("系统已停止屏幕采集")
                    }
                    let frame = self.frames.borrow_and_update().clone();
                    if let Some(jpeg) = frame {
                        // A stale screen is worse than a skipped frame. Reserve
                        // room for the next key response or heartbeat.
                        if channel.tx.capacity() > 1 {
                            if channel.tx.try_send(jpeg).is_err() { return Ok(true); }
                            seen_frame = true;
                        } else {
                            // Retain the last pending screen when capture is static.
                            self.frames.mark_changed();
                            tokio::time::sleep(Duration::from_millis(8)).await;
                        }
                    }
                    continue
                }
                Some(event) = events.recv() => Message::Notice { message:event? },
                Some(cmd) = self.actions.recv() => {
                    if host || !control || !seen_frame { continue; }
                    match cmd["type"].as_str() {
                        Some("input") if input_ok(&cmd["event"]) => Message::Input {event:cmd["event"].clone()},
                        Some("rift") if rift => Message::Rift,
                        _ => continue,
                    }
                }
                data = channel.rx.recv() => {
                    let Some(data) = data else { return Ok(true) };
                    deadline = Instant::now() + Duration::from_secs(9);
                    if !host && valid_jpeg(&data) {
                        self.ui.0.lock().unwrap().frame = Some(data);
                        seen_frame = true;
                        continue;
                    }
                    match parse(&data)? {
                        Message::Tick => (),
                        Message::Notice { message } if !host && message.len() <= 2048 => {
                            self.ui.event(json!({"type":"notice","message":message}))?;
                        }
                        Message::Input {event} if host && control && seen_frame => {
                            self.capture.as_ref().context("输入未启动")?.input(event)?;
                        }
                        Message::Rift if host && control && rift && seen_frame => {
                            self.capture.as_mut().context("未授权 Rift")?.rift()?;
                        }
                        _ => bail!("对端请求了未授权操作，已停止共享"),
                    }
                    continue
                }
            };
            if !matches!(
                timeout(Duration::from_secs(4), channel.tx.send(packet(outbound)?)).await,
                Ok(Ok(()))
            ) {
                return Ok(true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_boundaries() {
        assert!(input_ok(
            &json!({"kind":"pointer","action":"down","button":0,"x":0.0,"y":1.0})
        ));
        assert!(!input_ok(
            &json!({"kind":"pointer","action":"move","button":0,"x":-1,"y":0})
        ));
        assert!(!input_ok(&json!({"kind":"text","text":"a".repeat(4097)})));
        assert!(!input_ok(&json!({"kind":"system","action":"shell"})));
        assert!(parse(br#"{"type":"input","event":{"kind":"release"},"control":true}"#).is_err());
    }
}
