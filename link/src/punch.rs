//! Simultaneous UDP checks. A successful probe only opens a path: the Route
//! runtime still requires the exact paired mTLS identity before opening a stream.
use crate::{Channel, Device, Listener, addresses};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    net::{UdpSocket, lookup_host},
    time::{Instant, interval, sleep, sleep_until, timeout},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

const MAGIC: u32 = 0x2112_a442;
const PROBE_LIMIT: Duration = Duration::from_millis(960);
const PROBE_INTERVAL: Duration = Duration::from_millis(120);
const LABEL: &str = "P2P · QUIC · UDP 打洞";

/// Exchanged only on the authenticated, end-to-end encrypted negotiation stream.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    endpoint: SocketAddr,
    marker: [u8; 12],
}

/// A socket lives from discovery through the entire direct session.
pub struct Punch {
    socket: UdpSocket,
    offer: Offer,
}

pub struct Punched {
    local: SocketAddr,
    listener: Option<Listener>,
    peer_ready: CancellationToken,
    forward: AbortOnDropHandle<()>,
}

fn allowed(addr: SocketAddr) -> bool {
    addr.port() >= 1024
        && addresses::eligible(addr.ip())
        && addr == SocketAddr::new(addr.ip(), addr.port())
}

// RFC 8489 Binding request (0x0001) or Binding indication (0x0011).
fn header(kind: u16, id: [u8; 12]) -> [u8; 20] {
    let mut buf = [0; 20];
    buf[..2].copy_from_slice(&kind.to_be_bytes());
    buf[4..8].copy_from_slice(&MAGIC.to_be_bytes());
    buf[8..].copy_from_slice(&id);
    buf
}

// The optional address observer is used for IPv4 only. Parse the full, padded
// attribute list and reject ambiguous responses rather than accepting a prefix.
fn mapped(buf: &[u8], id: [u8; 12]) -> Option<SocketAddr> {
    let u16_at = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]);
    if buf.len() < 20
        || u16_at(buf) != 0x0101
        || usize::from(u16_at(&buf[2..])) != buf.len() - 20
        || buf[4..20] != header(1, id)[4..]
        || !buf.len().is_multiple_of(4)
    {
        return None;
    }
    let mut fields = &buf[20..];
    let mut result = None;
    while !fields.is_empty() {
        let kind = u16_at(fields);
        let len = usize::from(u16_at(&fields[2..]));
        let value = fields.get(4..4 + len)?;
        fields = fields.get(4 + len.next_multiple_of(4)..)?;
        if kind == 0x0020 {
            if result.is_some() || len != 8 || value[1] != 1 {
                return None;
            }
            let port = u16_at(&value[2..]) ^ (MAGIC >> 16) as u16;
            let ip = Ipv4Addr::from(u32::from_be_bytes(value[4..].try_into().ok()?) ^ MAGIC);
            result = Some(SocketAddr::from((ip, port)));
        }
    }
    result.filter(|&addr| allowed(addr))
}

async fn binding(socket: &UdpSocket, observer: SocketAddr) -> Option<SocketAddr> {
    let id = rand::random();
    let msg = header(1, id);
    let mut buf = [0; 2048];
    let mut next = interval(Duration::from_millis(500));
    let deadline = Instant::now() + Duration::from_millis(1100);
    loop {
        tokio::select! {
            biased;
            _=sleep_until(deadline) => return None,
            _=next.tick() => { socket.send_to(&msg,observer).await.ok()?; }
            r=socket.recv_from(&mut buf) => {
                let (len,from)=r.ok()?;
                if from==observer && len<buf.len() && let Some(addr)=mapped(&buf[..len],id) {
                    return Some(addr);
                }
            }
        }
    }
}

async fn discover(observer: &str) -> Option<Punch> {
    let addr = lookup_host(observer)
        .await
        .ok()?
        .find(|a| a.is_ipv4() && allowed(*a))?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    let endpoint = binding(&socket, addr).await?;
    Some(Punch::new(socket, endpoint))
}

impl Punch {
    fn new(socket: UdpSocket, endpoint: SocketAddr) -> Self {
        Self {
            socket,
            offer: Offer {
                endpoint,
                marker: rand::random(),
            },
        }
    }

    /// The SDK owns its QUIC socket. Keep its encrypted observation RPC on
    /// loopback and carry its packets over the exact socket used for punching.
    /// The control connection remains independent, including during fallback.
    pub async fn via_gateway<F: Future<Output = Option<SocketAddr>>>(
        gateway: SocketAddr,
        query: impl FnOnce(SocketAddr) -> F,
    ) -> Option<Self> {
        let bind = if gateway.is_ipv4() {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        let socket = UdpSocket::bind((bind, 0)).await.ok()?;
        let local = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.ok()?;
        let address = local.local_addr().ok()?;
        let endpoint = tokio::select! {
            _ = forward(&socket, local, None, Some(gateway)) => return None,
            result = timeout(Duration::from_millis(2200), query(address)) => result.ok()??,
        };
        (endpoint.is_ipv4() == gateway.is_ipv4() && allowed(endpoint))
            .then(|| Self::new(socket, endpoint))
    }

    /// With no observer, an actual interface address can still be used to open
    /// two stateful firewalls, e.g. on a routed VPN or native IPv6 network.
    pub async fn gather(observer: &str, ipv6: bool) -> Option<Self> {
        if !ipv6
            && !observer.is_empty()
            && let Ok(Some(punch)) = timeout(Duration::from_millis(1500), discover(observer)).await
        {
            return Some(punch);
        }
        let ip: IpAddr = addresses::local_ips()
            .into_iter()
            .filter(|ip| ip.is_ipv6() == ipv6)
            .min_by_key(|ip| match ip {
                IpAddr::V4(ip) => ip.is_private(),
                IpAddr::V6(ip) => ip.is_unique_local(),
            })?;
        let socket = UdpSocket::bind((ip, 0)).await.ok()?;
        let endpoint = socket.local_addr().ok()?;
        allowed(endpoint).then(|| Self::new(socket, endpoint))
    }

    pub fn offer(&self) -> Offer {
        self.offer
    }

    pub async fn check(
        self,
        remote: Offer,
        me: &Device,
        pin: &[u8],
        host: bool,
    ) -> Result<Option<Punched>> {
        ensure!(
            allowed(remote.endpoint)
                && remote.endpoint.is_ipv4() == self.offer.endpoint.is_ipv4()
                && self.offer.marker != remote.marker,
            "无效的 UDP 打洞凭据"
        );
        if self.offer.endpoint == remote.endpoint {
            return Ok(None);
        }
        if self.socket.connect(remote.endpoint).await.is_err() {
            return Ok(None);
        }
        let sent = header(0x0011, self.offer.marker);
        let expected = header(0x0011, remote.marker);
        if !matches!(
            timeout(PROBE_LIMIT, probe(&self.socket, &sent, &expected)).await,
            Ok(Ok(()))
        ) {
            return Ok(None);
        }
        // ABI v1 owns its QUIC socket. Forward only ciphertext between this
        // one connected UDP socket and a pinned, per-session loopback endpoint.
        // Rebinding a new Internet socket here would lose the NAT mapping.
        let Ok(local) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await else {
            return Ok(None);
        };
        let local_addr = local.local_addr()?;
        let listener = if host {
            Some(me.loopback_listener(pin).await?)
        } else {
            None
        };
        let target = listener.as_ref().map(|l| l.addresses()[0]);
        let peer_ready = CancellationToken::new();
        let ready = peer_ready.clone();
        let forward = AbortOnDropHandle::new(tokio::spawn(async move {
            // Receiving one marker only proves the peer -> local direction.
            // Keep our mapping active until the encrypted Ready exchange
            // confirms that the peer also heard us. Bound even a silent peer.
            let retransmit = async {
                loop {
                    sleep(PROBE_INTERVAL).await;
                    if self.socket.send(&sent).await.is_err() {
                        break;
                    }
                }
            };
            tokio::select! {
                _ = ready.cancelled() => {},
                _ = timeout(PROBE_LIMIT, retransmit) => {},
            }
            let _ = forward(&self.socket, local, target, None).await;
        }));
        Ok(Some(Punched {
            local: local_addr,
            listener,
            peer_ready,
            forward,
        }))
    }
}

async fn probe(socket: &UdpSocket, sent: &[u8; 20], expected: &[u8; 20]) -> io::Result<()> {
    let mut timer = interval(PROBE_INTERVAL);
    let mut buf = [0; 64];
    loop {
        tokio::select! {
            _=timer.tick()=>{socket.send(sent).await?;}
            result=socket.recv(&mut buf)=>{
                let len=result?;
                if &buf[..len]==expected {
                    // Also reach a peer whose first indication was dropped
                    // before our outbound packet opened the mapping.
                    socket.send(sent).await?;
                    return Ok(());
                }
            }
        }
    }
}

async fn forward(
    external: &UdpSocket,
    local: UdpSocket,
    mut to: Option<SocketAddr>,
    gateway: Option<SocketAddr>,
) -> io::Result<()> {
    let mut incoming = vec![0; 65536];
    let mut outgoing = vec![0; 65536];
    loop {
        tokio::select! {
            read=local.recv_from(&mut outgoing)=>{
                let (n,from)=read?;
                if to.is_none() && from.ip().is_loopback() && n>=1200 && outgoing[0]&0xc0==0xc0 {
                    to=Some(from);
                }
                if to==Some(from) && n>0 {
                    match gateway {
                        Some(addr) => external.send_to(&outgoing[..n], addr).await?,
                        None => external.send(&outgoing[..n]).await?,
                    };
                }
            }
            read=external.recv_from(&mut incoming)=>{
                let (n,from)=read?;
                if gateway.is_some_and(|addr| addr != from) {continue;}
                if n==20 && incoming[..2]==[0,0x11] && incoming[4..8]==MAGIC.to_be_bytes() {continue;}
                if n>0 && let Some(target)=to {local.send_to(&incoming[..n],target).await?;}
            }
        }
    }
}

impl Punched {
    fn attach(self, mut channel: Channel) -> Channel {
        channel.udp = Some(self.forward);
        channel.path = LABEL.into();
        channel
    }

    pub async fn accept(mut self) -> Result<Channel> {
        self.peer_ready.cancel();
        let listener = self
            .listener
            .take()
            .ok_or_else(|| anyhow::anyhow!("打洞角色不匹配"))?;
        Ok(self.attach(listener.accept().await?))
    }

    pub async fn dial(self, me: &Device, pin: &[u8]) -> Result<Option<Channel>> {
        ensure!(self.listener.is_none(), "打洞角色不匹配");
        self.peer_ready.cancel();
        Ok(me
            .local_quic(pin, self.local)
            .await?
            .map(|c| self.attach(c)))
    }
}

#[cfg(test)]
mod tests;
