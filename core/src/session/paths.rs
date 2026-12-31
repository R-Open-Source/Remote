//! No screen or input passes through this stream. Both clients have already
//! approved the pins. Even the rendezvous service sees only TLS records here.
use super::{Observation, Pair, Signal, Signalling};
use crate::Connectivity;
use anyhow::{Context as _, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reign_client::route::Paths;
use remote_link::{Channel, Offer, Punch};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio_util::{sync::PollSender, task::AbortOnDropHandle};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub(super) stun: String,
    pub(super) relay: bool,
}

// TLS is a byte stream. Split records into JSON envelopes below the 32 KiB
// signal limit. Respect backpressure without dropping the last path decision.
struct Tunnel<'a> {
    tx: PollSender<Signal>,
    rx: &'a mut tokio::sync::mpsc::Receiver<Signal>,
    chunk: Vec<u8>,
    offset: usize,
}
impl AsyncRead for Tunnel<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if self.offset == self.chunk.len() {
            let Some(Signal::Sealed { data }) = ready!(self.rx.poll_recv(cx)) else {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            };
            self.chunk = STANDARD
                .decode(data)
                .map_err(|_| io::ErrorKind::InvalidData)?;
            if self.chunk.is_empty() || self.chunk.len() > 16384 {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            }
            self.offset = 0;
        }
        let end = (self.offset + buf.remaining()).min(self.chunk.len());
        buf.put_slice(&self.chunk[self.offset..end]);
        self.offset = end;
        Poll::Ready(Ok(()))
    }
}
impl AsyncWrite for Tunnel<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        ready!(self.tx.poll_reserve(cx)).map_err(|_| io::ErrorKind::BrokenPipe)?;
        let len = data.len().min(16384);
        self.tx
            .send_item(Signal::Sealed {
                data: STANDARD.encode(&data[..len]),
            })
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Poll::Ready(Ok(len))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_flush(cx)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Candidates { addresses: Vec<SocketAddr> },
    Offer { candidate: Option<Offer> },
    Ready { open: bool },
    Selected { connected: bool },
}

struct Wire<T>(T);
impl<T: AsyncRead + AsyncWrite + Unpin> Wire<T> {
    async fn send(&mut self, step: Step) -> Result<()> {
        let data = serde_json::to_vec(&step)?;
        ensure!(data.len() <= 4096, "直连协商消息过长");
        self.0.write_u16(data.len() as u16).await?;
        self.0.write_all(&data).await?;
        self.0.flush().await?;
        Ok(())
    }
    async fn recv(&mut self) -> Result<Step> {
        let len = self.0.read_u16().await? as usize;
        ensure!((1..=4096).contains(&len), "无效的直连协商消息");
        let mut data = vec![0; len];
        self.0.read_exact(&mut data).await?;
        Ok(serde_json::from_slice(&data)?)
    }
    async fn exchange(&mut self, msg: Step) -> Result<Step> {
        self.send(msg).await?;
        self.recv().await
    }

    // Each endpoint can initiate: a host behind NAT can dial a reachable
    // viewer. Prefer viewer -> host when both authenticated paths work.
    async fn direct(
        &mut self,
        pair: &Pair,
        mode: Paths,
        net: Connectivity,
    ) -> Result<Option<Channel>> {
        let listen = pair.me.listen_on(&pair.peer, mode).await?;
        let available = net.direct(mode);
        let addresses = if available && net != Connectivity::OutboundOnly {
            listen.addresses()
        } else {
            vec![]
        };
        let Step::Candidates { addresses: targets } =
            self.exchange(Step::Candidates { addresses }).await?
        else {
            bail!("缺少直连地址");
        };
        let incoming = AbortOnDropHandle::new(tokio::spawn(listen.accept()));
        let outgoing = if available {
            pair.me.dial_on(&pair.peer, targets, mode).await?
        } else {
            None
        };
        let Step::Selected { connected: other } = self
            .exchange(Step::Selected {
                connected: outgoing.is_some(),
            })
            .await?
        else {
            bail!("无效的直连选择");
        };
        let reverse = if pair.host {
            !other
        } else {
            outgoing.is_none()
        };
        let mut result = if (!pair.host && outgoing.is_some()) || !other {
            outgoing
        } else {
            Some(incoming.await??)
        };
        if reverse && let Some(c) = &mut result {
            c.path.push_str(" · 反向");
        }
        Ok(result)
    }

    async fn punch(
        &mut self,
        pair: &Pair,
        observer: &str,
        v6: bool,
        net: Connectivity,
        mapping: Option<Observation>,
    ) -> Result<Option<Channel>> {
        let local = if matches!(net, Connectivity::Isolated | Connectivity::TcpOnly)
            || (v6 && net == Connectivity::PunchOnly)
        {
            None
        } else {
            let mapped = match mapping {
                Some(probe) if observer.is_empty() => {
                    Punch::via_gateway(probe.endpoint, |addr| probe.query(addr)).await
                }
                _ => None,
            };
            match mapped {
                Some(candidate) => Some(candidate),
                // The test harness can exclude all non-translated candidates.
                None if net == Connectivity::PunchOnly && observer.is_empty() => None,
                None => Punch::gather(observer, v6).await,
            }
        };
        let Step::Offer { candidate } = self
            .exchange(Step::Offer {
                candidate: local.as_ref().map(Punch::offer),
            })
            .await?
        else {
            bail!("UDP 地址协商失败");
        };
        let (Some(local), Some(remote)) = (local, candidate) else {
            return Ok(None);
        };
        let checked = local.check(remote, &pair.me, &pair.peer, pair.host).await?;
        let Step::Ready { open } = self
            .exchange(Step::Ready {
                open: checked.is_some(),
            })
            .await?
        else {
            bail!("UDP 探测确认失败");
        };
        let (Some(tunnel), true) = (checked, open) else {
            return Ok(None);
        };
        if pair.host {
            let incoming = AbortOnDropHandle::new(tokio::spawn(tunnel.accept()));
            match self.recv().await? {
                Step::Selected { connected: true } => Ok(Some(incoming.await??)),
                Step::Selected { connected: false } => Ok(None),
                _ => bail!("UDP 路径选择失败"),
            }
        } else {
            let channel = tunnel.dial(&pair.me, &pair.peer).await?;
            self.send(Step::Selected {
                connected: channel.is_some(),
            })
            .await?;
            Ok(channel)
        }
    }
}

impl Pair {
    pub(super) async fn negotiate(
        &self,
        signal: &mut Signalling,
        net: Connectivity,
        mut mapping: Option<Observation>,
    ) -> Result<Option<Channel>> {
        let Some(policy) = self.policy.as_ref() else {
            return self.direct(signal, net == Connectivity::Isolated).await;
        };
        let tunnel = Tunnel {
            tx: PollSender::new(signal.tx.clone()),
            rx: &mut signal.rx,
            chunk: vec![],
            offset: 0,
        };
        let secure = self
            .me
            .private_signals(&self.peer, self.host, tunnel)
            .await
            .context("无法验证直连协商的对端身份")?;
        let mut wire = Wire(secure);
        if let Some(channel) = wire.direct(self, Paths::Quic, net).await? {
            return Ok(Some(channel));
        }
        for v6 in [true, false] {
            let probe = mapping.take_if(|p| p.endpoint.is_ipv6() == v6);
            if let Some(channel) = wire.punch(self, &policy.stun, v6, net, probe).await? {
                return Ok(Some(channel));
            }
        }
        wire.direct(self, Paths::TcpTls, net).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use remote_link::Device;
    use std::time::Duration;
    use tokio::{io::duplex, sync::mpsc, time::timeout};

    #[tokio::test]
    async fn encrypted_signalling_hides_candidates_and_has_a_distinct_protocol() {
        let host = Device::new().unwrap();
        let viewer = Device::new().unwrap();
        let (a, mut server_to_service) = mpsc::channel(8);
        let (b, mut client_to_service) = mpsc::channel(8);
        let (sa, mut service_to_server) = mpsc::channel(8);
        let (sb, mut service_to_client) = mpsc::channel(8);
        let mut seen = Vec::new();
        let pump = async {
            loop {
                let (msg, tx) = tokio::select! {
                    v=server_to_service.recv()=>(v,&sb),
                    v=client_to_service.recv()=>(v,&sa),
                };
                let Some(Signal::Sealed { data }) = msg else {
                    break;
                };
                seen.extend_from_slice(&STANDARD.decode(&data).unwrap());
                tx.send(Signal::Sealed { data }).await.unwrap();
            }
        };
        let peer_ip = "10.234.112.123:45678";
        let round = async {
            let s = Tunnel {
                tx: PollSender::new(a),
                rx: &mut service_to_server,
                chunk: vec![],
                offset: 0,
            };
            let c = Tunnel {
                tx: PollSender::new(b),
                rx: &mut service_to_client,
                chunk: vec![],
                offset: 0,
            };
            let cert1 = host.certificate();
            let cert2 = viewer.certificate();
            let (s, c) = tokio::try_join!(
                host.private_signals(&cert2, true, s),
                viewer.private_signals(&cert1, false, c)
            )
            .unwrap();
            let mut host = Wire(s);
            let mut client = Wire(c);
            host.send(Step::Candidates {
                addresses: vec![peer_ip.parse().unwrap()],
            })
            .await
            .unwrap();
            let Step::Candidates { addresses } = client.recv().await.unwrap() else {
                panic!("missing candidates")
            };
            assert_eq!(addresses[0].to_string(), peer_ip);
        };
        timeout(Duration::from_secs(4), async {
            tokio::select! {biased; _=round=>{}, _=pump=>panic!("unexpected tunnel close")}
        })
        .await
        .unwrap();
        assert!(!seen.is_empty());
        for sensitive in [peer_ip.as_bytes(), b"candidates", b"addresses"] {
            assert!(!seen.windows(sensitive.len()).any(|x| x == sensitive));
        }
    }

    #[tokio::test]
    async fn wrong_peer_pin_fails_before_address_exchange() {
        let a = Device::new().unwrap();
        let b = Device::new().unwrap();
        let wrong = Device::new().unwrap().certificate();
        let (one, two) = duplex(65536);
        let pin = b.certificate();
        let (first, second) = tokio::join!(
            a.private_signals(&pin, true, one),
            b.private_signals(&wrong, false, two)
        );
        assert!(first.is_err() && second.is_err());
    }
}
