//! Reign remains the authority for the whole session, even after direct
//! connectivity has been established. Dropping the control flow drops media.
mod paths;
use crate::{Connectivity, Session, devices::Target};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reign_client::route;
use remote_link::{Channel, Device};
use route::{CallLimits, Codec, Connection, Mode, Open, Protection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Instant, interval, sleep_until, timeout},
};

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Signal {
    Paired,
    Pong {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paths: Option<paths::Policy>,
    },
    Sealed {
        data: String,
    },
    Commit {
        digest: String,
    },
    Hello {
        version: u8,
        host: bool,
        platform: String,
        certificate: String,
        rift: bool,
    },
    Approved,
    Candidates {
        addresses: Vec<SocketAddr>,
    },
    Selected {
        direct: bool,
    },
    Switch,
}

struct Signalling {
    tx: mpsc::Sender<Signal>,
    rx: mpsc::Receiver<Signal>,
}
impl Signalling {
    async fn send(&self, signal: Signal) -> Result<()> {
        self.tx.send(signal).await.context("信令已关闭")
    }
    async fn recv(&mut self) -> Result<Signal> {
        self.rx.recv().await.context("信令已关闭")
    }
}

// Each side must commit to its own ephemeral identity before either side
// reveals it. The out-of-band comparison includes both ends and their roles.
fn commitment(hello: &Signal) -> String {
    STANDARD.encode(Sha256::digest(serde_json::to_vec(hello).unwrap()))
}

fn fingerprint(host: &[u8], viewer: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"remote/1");
    for cert in [host, viewer] {
        hash.update((cert.len() as u32).to_be_bytes());
        hash.update(cert);
    }
    let sum = hash.finalize();
    format!(
        "{:02X}{:02X} {:02X}{:02X} {:02X}{:02X}",
        sum[0], sum[1], sum[2], sum[3], sum[4], sum[5]
    )
}

struct Pair {
    me: Device,
    peer: Vec<u8>,
    host: bool,
    policy: Option<paths::Policy>,
}

/// Ephemeral, native-only inputs for a second, QUIC-only Route connection.
/// Its access proof is zeroized on drop and never enters the peer tunnel.
pub(super) struct Observation {
    pub endpoint: SocketAddr,
    pub signal: String,
    pub roots: route::RootCertStore,
    pub credentials: route::Credentials,
}

impl Observation {
    async fn query(self, local: SocketAddr) -> Option<SocketAddr> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reply {
            endpoint: SocketAddr,
        }
        let mut config = route::ClientConfig::new(local, "route.reign.invalid", self.roots);
        config.settings.paths = route::Paths::Quic;
        config.settings.connect_timeout = Duration::from_millis(1500);
        let conn = config.connect(self.credentials).await.ok()?;
        let op = Open::new(
            "remote",
            1,
            "udp.observe",
            Mode::Unary,
            Codec::Json,
            Protection::Transport,
            2000,
        );
        let reply = conn
            .unary(op, json!({"session":self.signal}).to_string())
            .await;
        conn.close();
        let raw = reply.ok()?;
        if raw.len() > 128 || !raw.starts_with(b"{") {
            return None;
        }
        Some(serde_json::from_slice::<Reply>(&raw).ok()?.endpoint)
    }
}

pub(super) async fn operations(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    let list = Open::new(
        "core",
        1,
        "services.list",
        Mode::Unary,
        Codec::Json,
        Protection::Transport,
        5000,
    );
    let available: serde_json::Value = serde_json::from_slice(&conn.unary(list, "{}").await?)?;
    let operations = available["services"]
        .as_array()
        .and_then(|services| {
            services
                .iter()
                .find(|s| {
                    s["service_id"] == "remote" && s["api_major"] == 1 && s["status"] == "ready"
                })?
                .get("operations")?
                .as_array()
        })
        .context("请检查 Reign 服务中心的 Remote 服务和当前授权")?;
    let supports = |name: &str| operations.iter().any(|o| o == name);
    ensure!(
        supports("session.attach") && supports("relay.attach"),
        "请检查 Reign 服务中心的 Remote 服务和当前授权"
    );
    Ok(operations.clone())
}

impl Session {
    pub async fn run(
        &mut self,
        conn: &Connection,
        target: Target,
        listing: Option<route::Stream>,
    ) -> Result<()> {
        let host = target.host();
        if !operations(conn)
            .await?
            .iter()
            .any(|item| item == "udp.observe")
        {
            self.observation = None;
        }
        let open = Open::new(
            "remote",
            1,
            "session.attach",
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
            .await
            .context("无法加入 Remote，请检查 Reign 服务中心和账号授权")?;
        stream.send(serde_json::to_vec(&target.payload())?).await?;
        // Old services treat this as a normal heartbeat. A v2 service offers
        // sealed negotiation only when both participants opted in.
        if self.network != Connectivity::Legacy {
            stream.send(r#"{"type":"ping","paths":2}"#).await?;
        }
        let (out_tx, mut out_rx) = mpsc::channel(8);
        let (in_tx, in_rx) = mpsc::channel(8);
        let mut signal = Signalling {
            tx: out_tx,
            rx: in_rx,
        };
        let (tx, rx) = stream.parts();
        let monitor = async {
            let mut ping = interval(Duration::from_secs(3));
            let mut deadline = Instant::now() + Duration::from_secs(10);
            loop {
                tokio::select! {
                    biased;
                    _ = sleep_until(deadline) => bail!("Reign 心跳超时，共享已停止"),
                    _ = ping.tick() => {
                        timeout(Duration::from_secs(3),tx.send(r#"{"type":"ping"}"#)).await??;
                    }
                    msg = rx.recv() => {
                        let raw = msg.map_err(|e| match e {
                            route::Code::NotFound => anyhow::anyhow!("设备已离线或请求已取消"),
                            route::Code::Busy | route::Code::Conflict => anyhow::anyhow!("设备正忙，请稍后再试"),
                            route::Code::Deadline => anyhow::anyhow!("对方没有响应，连接请求已超时"),
                            route::Code::Revoked | route::Code::Unauthenticated => anyhow::anyhow!("对方已离开或 Reign 授权失效，会话已结束"),
                            _ => anyhow::anyhow!("Reign 连接已断开或对方已结束共享")
                        })?.context("会话已结束")?;
                        match serde_json::from_slice(&raw).context("无法识别的信令")? {
                            Signal::Pong{paths:None} => deadline = Instant::now() + Duration::from_secs(10),
                            event => in_tx.try_send(event).map_err(|_| anyhow::anyhow!("异常的信令频率"))?,
                        }
                    }
                    Some(msg) = out_rx.recv() => {
                        timeout(Duration::from_secs(3),tx.send(serde_json::to_vec(&msg)?)).await??;
                    }
                }
            }
        };
        let session = async {
            ensure!(
                matches!(signal.recv().await?, Signal::Paired),
                "未找到共享设备"
            );
            // Both signalling streams now own the room. Idle presence is
            // no longer needed, even if the session survives a path switch.
            drop(listing);
            let pair = timeout(Duration::from_secs(120), self.verify(&mut signal, host))
                .await
                .context("核对超时，已取消本次共享")??;
            let direct = timeout(
                Duration::from_secs(24),
                pair.negotiate(&mut signal, self.network, self.observation.take()),
            )
            .await
            .context("直连协商超时")??;
            let relay_allowed = pair.policy.as_ref().is_none_or(|p| p.relay);
            if let Some(mut direct) = direct {
                let mut switching = false;
                let disconnected = tokio::select! {
                    result = self.live(&mut direct, host) => result?,
                    msg = signal.recv() => {
                        ensure!(matches!(msg?, Signal::Switch), "无效的切换请求");
                        switching = true;
                        true
                    }
                };
                ensure!(direct.may_relay(), "直连权限或协议校验失败，共享已停止");
                if let Some(active) = &self.capture {
                    if matches!(self.state["platform"].as_str(), Some("iOS" | "Android")) {
                        if self.state["control"] == true {
                            active.suspend()?;
                        }
                    } else {
                        self.capture = None;
                    }
                }
                if !disconnected {
                    return Ok(());
                }
                ensure!(relay_allowed, "直连中断，管理员已关闭中继");
                // Never queue actions through a handover. Both endpoints must
                // still be online in the original, authorized Reign room.
                self.ui
                    .state(&self.state, "connecting", "直连中断，正在切换到中继");
                signal.send(Signal::Switch).await?;
                if !switching {
                    ensure!(
                        matches!(
                            timeout(Duration::from_secs(8), signal.recv()).await??,
                            Signal::Switch
                        ),
                        "对方未确认切换"
                    );
                }
                // Keep the original socket alive until the signalling exchange
                // completes. Otherwise a local close can race the peer's switch.
                drop(direct);
            } else {
                ensure!(relay_allowed, "无法直连，管理员已关闭中继");
                self.ui
                    .state(&self.state, "connecting", "无法直连，正在建立加密中继");
            }
            let open = Open::new(
                "remote",
                1,
                "relay.attach",
                Mode::Bidi,
                Codec::Bytes,
                Protection::EndToEnd,
                5000,
            );
            let relay = conn
                .open_ciphertext(open, CallLimits::default())
                .await
                .context("Reign 中继未获准或暂不可用")?;
            let mut channel = pair
                .me
                .relay(&pair.peer, host, relay)
                .await
                .context("中继端到端验证失败")?;
            tokio::select! {
                result = self.live(&mut channel, host) => {
                    ensure!(!result?, "中继连接已断开");
                    Ok(())
                }
                _ = signal.recv() => bail!("中继信令异常，已停止共享"),
            }
        };
        tokio::select! {
            biased;
            result = monitor => result,
            result = session => result,
        }
    }

    async fn verify(&mut self, signal: &mut Signalling, host: bool) -> Result<Pair> {
        let me = Device::new()?;
        let local_cert = me.certificate();
        let platform = self.state["platform"].as_str().unwrap().to_owned();
        let rift = host && crate::media::has_rift(&platform);
        let hello = Signal::Hello {
            version: 1,
            host,
            platform: platform.clone(),
            certificate: STANDARD.encode(&local_cert),
            rift,
        };
        signal
            .send(Signal::Commit {
                digest: commitment(&hello),
            })
            .await?;
        let Signal::Commit { digest } = signal.recv().await? else {
            bail!("无法建立设备身份")
        };
        signal.send(hello).await?;
        let (policy, other) = match signal.recv().await? {
            Signal::Pong {
                paths: Some(policy),
            } if self.network != Connectivity::Legacy => {
                ensure!(policy.stun.len() <= 260, "无效的 UDP 地址服务配置");
                (Some(policy), signal.recv().await?)
            }
            other => (None, other),
        };
        ensure!(digest == commitment(&other), "对端身份发生变化，已取消");
        let Signal::Hello {
            version: 1,
            host: other_host,
            platform: peer_platform,
            certificate,
            rift: installed,
        } = other
        else {
            bail!("设备版本不兼容")
        };
        ensure!(
            other_host != host
                && self.state["peer"]
                    .as_str()
                    .is_none_or(|expected| expected.is_empty() || expected == peer_platform)
                && matches!(
                    peer_platform.as_str(),
                    "macOS" | "Windows" | "iOS" | "Android"
                ),
            "设备信息异常"
        );
        let peer = STANDARD.decode(certificate)?;
        ensure!(
            !peer.is_empty() && peer.len() <= 4096 && peer != local_cert,
            "对端证书无效"
        );
        let fp = if host {
            fingerprint(&local_cert, &peer)
        } else {
            fingerprint(&peer, &local_cert)
        };
        let capable = self.state["viewOnly"] != true
            && if host {
                platform != "iOS"
            } else {
                peer_platform != "iOS"
            };
        self.state["serverProbe"] = (self.observation.is_some()
            && policy.as_ref().is_some_and(|p| p.stun.is_empty()))
        .into();
        self.state["stun"] = policy
            .as_ref()
            .map(|p| p.stun.as_str())
            .unwrap_or_default()
            .into();
        self.state["peer"] = peer_platform.into();
        self.state["fingerprint"] = fp.into();
        self.state["control"] = capable.into();
        self.state["rift"] = if host { rift } else { installed }.into();
        self.ui
            .state(&self.state, "verify", "请确认两端显示的指纹相同");
        let cmd = self.actions.recv().await.context("已停止")?;
        ensure!(cmd["type"] == "approve", "未授权本次会话");
        let control = host && capable && cmd["control"] == true;
        self.state["control"] = control.into();
        self.state["rift"] = (control && rift && cmd["rift"] == true).into();
        self.ui.state(&self.state, "connecting", "等待对方确认");
        signal.send(Signal::Approved).await?;
        ensure!(
            matches!(signal.recv().await?, Signal::Approved),
            "对端没有确认连接"
        );
        self.ui
            .state(&self.state, "connecting", "正在尝试 P2P 直连");
        Ok(Pair {
            me,
            peer,
            host,
            policy,
        })
    }
}

impl Pair {
    async fn direct(&self, signal: &mut Signalling, isolated: bool) -> Result<Option<Channel>> {
        if self.host {
            let listener = self.me.listen(&self.peer).await?;
            let addresses = if isolated {
                vec![]
            } else {
                listener.addresses()
            };
            signal.send(Signal::Candidates { addresses }).await?;
            // Poll accept while waiting for the viewer's confirmed path. No
            // application data can flow just because a socket happened to open.
            let accept = listener.accept();
            tokio::pin!(accept);
            let mut channel = None;
            let selected = loop {
                tokio::select! {
                    result = &mut accept, if channel.is_none() => channel = Some(result?),
                    choice = signal.recv() => break choice?,
                }
            };
            match selected {
                Signal::Selected { direct: false } => Ok(None),
                Signal::Selected { direct: true } => match channel {
                    Some(c) => Ok(Some(c)),
                    None => Ok(Some(accept.await?)),
                },
                _ => bail!("无法确认连接路径"),
            }
        } else {
            let Signal::Candidates { addresses } = signal.recv().await? else {
                bail!("缺少直连候选地址")
            };
            let channel = self
                .me
                .dial(&self.peer, addresses)
                .await
                .context("直连安全检查或协议协商失败，已停止")?;
            signal
                .send(Signal::Selected {
                    direct: channel.is_some(),
                })
                .await?;
            Ok(channel)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binding_covers_both_roles_and_framing() {
        assert_ne!(fingerprint(b"a", b"bc"), fingerprint(b"ab", b"c"));
        assert_ne!(fingerprint(b"a", b"b"), fingerprint(b"b", b"a"));
        assert_ne!(commitment(&Signal::Approved), commitment(&Signal::Switch));
        assert!(
            serde_json::from_str::<Signal>(r#"{"type":"candidates","addresses":[],"host":true}"#)
                .is_err()
        );
    }
}
