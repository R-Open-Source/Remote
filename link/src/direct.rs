use crate::{Channel, Device, Io, MAX_MESSAGE, PEER_NAME, addresses, pipe};
use anyhow::{Result, ensure};
use reign_client::route;
use route::{
    Admission, Call, CallLimits, CancellationToken, ClientConfig, Closed, Code, Codec,
    ConnectError, Credentials, Host, Mode, Open, Paths, Peer, Principal, Protection, Role, Server,
    ServerConfig, SessionInfo, Stream, Transport,
};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinSet, time::timeout};
use tokio_util::task::AbortOnDropHandle;

const MAX_CANDIDATES: usize = 12;
const DIAL_BUDGET: Duration = Duration::from_millis(3800);

fn operation() -> Open {
    Open::new(
        "remote",
        1,
        "peer.attach",
        Mode::Bidi,
        Codec::Bytes,
        Protection::Transport,
        1500,
    )
}

fn limits() -> CallLimits {
    CallLimits {
        message_max: MAX_MESSAGE as u32,
        ..CallLimits::default()
    }
}

fn path(t: Transport) -> &'static str {
    match t {
        Transport::Quic => "P2P · QUIC",
        Transport::TcpTls => "P2P · TCP",
    }
}

impl Device {
    // A legacy listener needs the same ephemeral port for TCP and UDP.
    // The TCP allocation can collide with a UDP socket. Retry local binding
    // only, without changing the transport, credentials or peer checks.
    async fn bind_peer(
        &self,
        mut addr: SocketAddr,
        paths: Paths,
        trust: &route::RootCertStore,
    ) -> route::ConnectResult<Server> {
        let mut retries = if paths == Paths::PreferQuic { 2 } else { 0 };
        loop {
            let mut cfg = ServerConfig::new(self.identity());
            cfg.role = Role::Peer;
            cfg.settings.paths = paths;
            cfg.client_trust = Some(trust.clone());
            cfg.settings.connect_timeout = Duration::from_secs(3);
            match Server::bind(addr, cfg).await {
                Err(ConnectError::Configuration) if retries > 0 => {
                    addr.set_port(0);
                    retries -= 1;
                }
                result => return result,
            }
        }
    }

    pub async fn listen(&self, peer: &[u8]) -> Result<Listener> {
        self.listen_on(peer, Paths::PreferQuic).await
    }

    pub async fn listen_on(&self, peer: &[u8], paths: Paths) -> Result<Listener> {
        let trust = self.trust(peer)?;
        let ips = addresses::local_ips();
        let mut servers = Vec::new();
        let mut candidates = Vec::new();
        for bind_ip in [
            IpAddr::from(Ipv4Addr::UNSPECIFIED),
            IpAddr::from(Ipv6Addr::UNSPECIFIED),
        ] {
            let family = |ip: &IpAddr| ip.is_ipv4() == bind_ip.is_ipv4();
            if !ips.iter().any(family) {
                continue;
            }
            let server = match self
                .bind_peer(SocketAddr::new(bind_ip, 0), paths, &trust)
                .await
            {
                Ok(server) => server,
                Err(ConnectError::Network | ConnectError::Timeout) => continue,
                Err(e) => return Err(e.into()),
            };
            let port = server.local_addr().port();
            candidates.extend(
                ips.iter()
                    .copied()
                    .filter(family)
                    .map(|ip| SocketAddr::new(ip, port)),
            );
            servers.push(server);
        }
        candidates.truncate(MAX_CANDIDATES);
        Ok(Listener {
            servers,
            candidates,
            pin: Arc::from(peer),
        })
    }

    /// Only a network failure or timeout yields None. In particular, a
    /// certificate, authentication or protocol failure cannot enable Relay.
    pub async fn dial(&self, peer: &[u8], addresses: Vec<SocketAddr>) -> Result<Option<Channel>> {
        self.dial_on(peer, addresses, Paths::PreferQuic).await
    }

    pub async fn dial_on(
        &self,
        peer: &[u8],
        addresses: Vec<SocketAddr>,
        paths: Paths,
    ) -> Result<Option<Channel>> {
        check_candidates(&addresses)?;
        self.connect_candidates(peer, addresses, paths).await
    }

    #[cfg(test)]
    async fn dial_validated(
        &self,
        peer: &[u8],
        addresses: Vec<SocketAddr>,
    ) -> Result<Option<Channel>> {
        self.connect_candidates(peer, addresses, Paths::PreferQuic)
            .await
    }

    // Only for the local datagram adapter after a successful two-sided probe.
    pub(super) async fn local_quic(
        &self,
        peer: &[u8],
        addr: SocketAddr,
    ) -> Result<Option<Channel>> {
        ensure!(addr.ip().is_loopback(), "非本机转发地址");
        self.connect_candidates(peer, vec![addr], Paths::Quic).await
    }

    pub(super) async fn loopback_listener(&self, peer: &[u8]) -> Result<Listener> {
        let server = self
            .bind_peer(
                (Ipv4Addr::LOCALHOST, 0).into(),
                Paths::Quic,
                &self.trust(peer)?,
            )
            .await?;
        Ok(Listener {
            candidates: vec![server.local_addr()],
            servers: vec![server],
            pin: Arc::from(peer),
        })
    }

    async fn connect_candidates(
        &self,
        peer: &[u8],
        addresses: Vec<SocketAddr>,
        paths: Paths,
    ) -> Result<Option<Channel>> {
        let trust = self.trust(peer)?;
        let pin: Arc<[u8]> = Arc::from(peer);
        let mut attempts = JoinSet::new();
        for addr in addresses {
            let mut cfg = ClientConfig::new(addr, PEER_NAME, trust.clone());
            cfg.role = Role::Peer;
            cfg.settings.paths = paths;
            cfg.settings.quic_wait = Duration::from_millis(1200);
            cfg.settings.connect_timeout = Duration::from_millis(1600);
            cfg.identity = Some(self.identity());
            let disallow_relay = CancellationToken::new();
            let verifier = Arc::new(Paired {
                pin: pin.clone(),
                ready: Mutex::new(None),
                disallow_relay: disallow_relay.clone(),
            });
            attempts.spawn(async move {
                cfg.connect_with(Credentials::new("mtls", vec![]), Some(verifier))
                    .await
                    .map(|c| (c, disallow_relay))
            });
        }

        // Race network interfaces, not streams. Only the winning authenticated
        // connection may OPEN a stream, so an abandoned candidate never wins
        // on the listening side.
        let establish = async {
            while let Some(result) = attempts.join_next().await {
                let (c, disallow_relay) = match result? {
                    Ok(c) => c,
                    Err(ConnectError::Network | ConnectError::Timeout) => continue,
                    Err(e) => return Err(e.into()),
                };
                attempts.abort_all();
                let mut stream = match c.open_with(operation(), limits()).await {
                    Ok(stream) => stream,
                    Err(code) if interrupted(code) && !disallow_relay.is_cancelled() => {
                        return Ok(None);
                    }
                    Err(code) => return Err(code.into()),
                };
                let (mut channel, io) = pipe(path(c.peer().transport));
                channel.connection = Some(c);
                channel.disallow_relay = Some(disallow_relay.clone());
                channel.driver = Some(AbortOnDropHandle::new(tokio::spawn(async move {
                    let _ = transfer(&mut stream, io, &disallow_relay).await;
                })));
                return Ok(Some(channel));
            }
            Ok(None)
        };
        timeout(DIAL_BUDGET, establish).await.unwrap_or(Ok(None))
    }
}

fn check_candidates(addrs: &[SocketAddr]) -> Result<()> {
    let mut port = [None, None];
    ensure!(addrs.len() <= MAX_CANDIDATES, "直连候选地址过多");
    for (i, &addr) in addrs.iter().enumerate() {
        // A listener publishes one high port per family, never a list of
        // services on a machine. Scope and flow labels are local-only.
        ensure!(
            addr.port() >= 1024
                && addresses::eligible(addr.ip())
                && SocketAddr::new(addr.ip(), addr.port()) == addr
                && !addrs[..i].contains(&addr)
                && *port[usize::from(addr.is_ipv6())].get_or_insert(addr.port()) == addr.port(),
            "无效的直连候选地址"
        );
    }
    Ok(())
}

pub struct Listener {
    servers: Vec<Server>,
    candidates: Vec<SocketAddr>,
    pin: Arc<[u8]>,
}

impl Listener {
    pub fn addresses(&self) -> Vec<SocketAddr> {
        self.candidates.clone()
    }

    /// Remain cancellable by the signalling layer throughout. A stray packet
    /// or a stalled unauthenticated socket must not displace the paired device.
    pub async fn accept(self) -> Result<Channel> {
        // A Route accept may already own an incoming handshake when its future
        // is woken. Keep one pending operation per listener across select rounds
        // so activity on another interface cannot discard that handshake.
        async fn next(server: Server) -> (Server, route::ConnectResult<route::Incoming>) {
            let result = server.accept().await;
            (server, result)
        }
        let mut listeners = JoinSet::new();
        for server in self.servers {
            listeners.spawn(next(server));
        }
        let mut handshakes = JoinSet::new();
        loop {
            tokio::select! {
                Some(result) = listeners.join_next(), if handshakes.len() < MAX_CANDIDATES * 2 => {
                    let (server, incoming) = result?;
                    let incoming = incoming?;
                    listeners.spawn(next(server));
                    let pin = self.pin.clone();
                    handshakes.spawn(async move {
                        timeout(Duration::from_secs(5), async {
                            let (send, recv) = oneshot::channel();
                            let host = Paired {
                                pin,
                                ready: Mutex::new(Some(send)),
                                disallow_relay: CancellationToken::new(),
                            };
                            let connection = incoming.authenticate(Arc::new(host)).await.ok()?;
                            tokio::select! {
                                _ = connection.closed() => None,
                                ready = recv => {
                                    let mut channel = ready.ok()?;
                                    channel.connection = Some(connection);
                                    Some(channel)
                                }
                            }
                        }).await.ok().flatten()
                    });
                }
                Some(result) = handshakes.join_next(), if !handshakes.is_empty() => {
                    if let Some(channel) = result? { return Ok(channel); }
                }
                // No usable local addresses. Await the viewer's relay decision.
                else => std::future::pending().await,
            }
        }
    }
}

fn interrupted(code: Code) -> bool {
    matches!(
        code,
        Code::OutcomeUnknown | Code::Unavailable | Code::Deadline
    )
}

struct Paired {
    pin: Arc<[u8]>,
    disallow_relay: CancellationToken,
    ready: Mutex<Option<oneshot::Sender<Channel>>>,
}

#[route::async_trait]
impl Host for Paired {
    async fn verify_endpoint(&self, p: &Peer, role: Role) -> route::Result<()> {
        if role != Role::Peer || p.certificates.first().map(|c| c.as_ref()) != Some(&self.pin) {
            return Err(Code::Forbidden);
        }
        Ok(())
    }

    async fn authenticate(
        &self,
        p: &Peer,
        role: Role,
        c: &Credentials,
        old: Option<&Principal>,
    ) -> route::Result<Principal> {
        self.verify_endpoint(p, role).await?;
        if c.scheme != "mtls" || !c.proof.is_empty() || old.is_some() {
            return Err(Code::Unauthenticated);
        }
        let id = format!("{:032x}", rand::random::<u128>());
        Ok(Principal::new(id.clone(), id, 3_600_000))
    }

    async fn authorize(&self, session: &SessionInfo, open: &Open) -> route::Result<Admission> {
        self.verify_endpoint(&session.peer, session.role).await?;
        let mut expected = operation();
        if open.budget_ms > expected.budget_ms {
            return Err(Code::Forbidden);
        }
        expected.budget_ms = open.budget_ms;
        if *open != expected || session.principal.is_none() {
            return Err(Code::Forbidden);
        }
        let mut a = Admission::new(session.session_id.clone(), open.budget_ms);
        a.limits = limits();
        // Take the only invitation atomically at admission, before ACCEPT.
        let ready = self.ready.lock().unwrap().take().ok_or(Code::Forbidden)?;
        a.context = Some(Arc::new(Mutex::new(Some(ready))));
        Ok(a)
    }

    async fn dispatch(&self, call: Call, stream: &mut Stream) -> route::Result<()> {
        let (mut channel, io) = pipe(path(call.session.peer.transport));
        channel.disallow_relay = Some(self.disallow_relay.clone());
        let ready = call
            .admission
            .context
            .as_ref()
            .and_then(|c| c.downcast_ref::<Mutex<Option<oneshot::Sender<Channel>>>>())
            .and_then(|v| v.lock().ok()?.take())
            .ok_or(Code::Forbidden)?;
        ready.send(channel).map_err(|_| Code::Cancelled)?;
        transfer(stream, io, &self.disallow_relay).await
    }

    fn close(&self, closed: Closed) {
        if closed.reason.is_some_and(|code| !interrupted(code)) {
            self.disallow_relay.cancel();
        }
    }
}

async fn transfer(
    stream: &mut Stream,
    mut io: Io,
    disallow_relay: &CancellationToken,
) -> route::Result<()> {
    let (tx, rx) = stream.parts();
    let result = tokio::select! {
        r = async {
            while let Some(packet) = io.outgoing.recv().await {
                tx.send(packet).await?;
            }
            Ok(())
        } => r,
        r = async {
            while let Some(packet) = rx.recv().await? {
                io.incoming.send(packet.to_vec()).await.map_err(|_| Code::Cancelled)?;
            }
            Ok(())
        } => r,
    };
    // Record errors before the app sees EOF from a dropped message queue.
    if let Err(code) = result
        && !interrupted(code)
    {
        disallow_relay.cancel();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::round_trip;
    use route::Paths;

    async fn local_listener(host: &Device, peer: &[u8], paths: Paths) -> Listener {
        let server = host
            .bind_peer(
                "127.0.0.1:0".parse().unwrap(),
                paths,
                &host.trust(peer).unwrap(),
            )
            .await
            .unwrap();
        Listener {
            candidates: vec![server.local_addr()],
            servers: vec![server],
            pin: peer.into(),
        }
    }

    #[tokio::test]
    async fn legacy_listener_recovers_from_udp_port_collision() {
        let host = Device::new().unwrap();
        let peer = Device::new().unwrap();
        let trust = host.trust(&peer.certificate()).unwrap();
        let occupied = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = occupied.local_addr().unwrap();
        assert!(matches!(
            host.bind_peer(addr, Paths::Quic, &trust).await,
            Err(ConnectError::Configuration)
        ));
        let listener = host
            .bind_peer(addr, Paths::PreferQuic, &trust)
            .await
            .unwrap();
        assert_ne!(listener.local_addr(), addr);
    }

    #[tokio::test]
    async fn quic_then_tcp_on_udp_timeout() {
        for (paths, expected) in [
            (Paths::PreferQuic, "P2P · QUIC"),
            (Paths::TcpTls, "P2P · TCP"),
        ] {
            let host = Device::new().unwrap();
            let viewer = Device::new().unwrap();
            let listener = local_listener(&host, &viewer.certificate(), paths).await;
            let addresses = listener.addresses();
            let accept = AbortOnDropHandle::new(tokio::spawn(listener.accept()));
            let client = viewer
                .dial_validated(&host.certificate(), addresses)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(client.path, expected);
            let server = timeout(Duration::from_secs(2), accept)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(server.path, expected);
            round_trip(client, server).await;
        }
    }

    #[tokio::test]
    async fn no_direct_candidate_or_network_failure_permits_relay_but_wrong_pin_does_not() {
        let host = Device::new().unwrap();
        let viewer = Device::new().unwrap();
        let wrong = Device::new().unwrap();
        assert!(
            viewer
                .dial(&host.certificate(), vec![])
                .await
                .unwrap()
                .is_none()
        );
        assert!(viewer.dial(&[], vec![]).await.is_err());
        assert!(viewer.dial(&viewer.certificate(), vec![]).await.is_err());
        // A host without a routable interface still waits for the viewer's
        // selection on the authenticated signalling channel.
        let empty = Listener {
            servers: vec![],
            candidates: vec![],
            pin: Arc::from(viewer.certificate()),
        };
        assert!(
            timeout(Duration::from_millis(20), empty.accept())
                .await
                .is_err()
        );
        let listener = local_listener(&host, &viewer.certificate(), Paths::PreferQuic).await;
        let addr = listener.addresses();
        let task = AbortOnDropHandle::new(tokio::spawn(listener.accept()));
        assert!(
            viewer
                .dial_validated(&wrong.certificate(), addr.clone())
                .await
                .is_err()
        );
        // A bad client certificate can fail after the viewer received the
        // server certificate, but still before authenticated Route READY.
        assert!(
            wrong
                .dial_validated(&host.certificate(), addr.clone())
                .await
                .is_err()
        );
        task.abort();
        let _ = task.await;
        assert!(
            viewer
                .dial_validated(&host.certificate(), addr)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn races_candidates_without_exposing_losers_or_blocking_on_slow_handshakes() {
        let host = Device::new().unwrap();
        let viewer = Device::new().unwrap();
        let mut listener = local_listener(&host, &viewer.certificate(), Paths::PreferQuic).await;
        let alternate = local_listener(&host, &viewer.certificate(), Paths::PreferQuic).await;
        listener.candidates.extend(alternate.addresses());
        listener.servers.extend(alternate.servers);
        let addresses = listener.addresses();
        let _slow = tokio::net::TcpStream::connect(addresses[0]).await.unwrap();
        let accept = AbortOnDropHandle::new(tokio::spawn(listener.accept()));
        let client = viewer
            .dial_validated(&host.certificate(), addresses)
            .await
            .unwrap()
            .unwrap();
        let mut server = timeout(Duration::from_secs(2), accept)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        client.tx.send(vec![4, 5, 6]).await.unwrap();
        assert_eq!(
            timeout(Duration::from_secs(2), server.rx.recv())
                .await
                .unwrap()
                .unwrap(),
            [4, 5, 6]
        );
        assert!(client.may_relay() && server.may_relay());
        client.tx.send(vec![0; MAX_MESSAGE + 1]).await.unwrap();
        timeout(Duration::from_secs(2), client.tx.closed())
            .await
            .unwrap();
        assert!(!client.may_relay());
    }

    #[test]
    fn authentication_and_protocol_errors_disable_fallback() {
        for code in [
            Code::Protocol,
            Code::Version,
            Code::Revoked,
            Code::Unauthenticated,
            Code::Forbidden,
            Code::TooLarge,
        ] {
            let peer = Paired {
                pin: Arc::from([]),
                ready: Mutex::new(None),
                disallow_relay: CancellationToken::new(),
            };
            peer.close(Closed {
                session_id: "test".into(),
                channel: Some(4),
                reason: Some(code),
            });
            assert!(peer.disallow_relay.is_cancelled());
        }
    }

    #[test]
    fn untrusted_addresses_are_rejected_before_dialling() {
        for raw in [
            "127.0.0.1:50000",
            "10.0.0.2:80",
            "[fd00::1%4]:50000",
            "169.254.169.254:50000",
        ] {
            assert!(check_candidates(&[raw.parse().unwrap()]).is_err());
        }
        let a = "10.0.0.2:50000".parse().unwrap();
        let b = "10.0.0.2:50001".parse().unwrap();
        assert!(check_candidates(&[a, a]).is_err());
        assert!(check_candidates(&[a, b]).is_err());
        assert!(check_candidates(&[a, "[fd00::2]:51000".parse().unwrap()]).is_ok());
    }
}
