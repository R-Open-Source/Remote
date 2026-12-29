//! The Reign stream carries only TLS records. A separate mTLS handshake
//! authenticates both endpoints using their pre-approved per-session pins.
use crate::{Channel, Device, Io, MAX_MESSAGE, PEER_NAME, pipe};
use anyhow::{Result, ensure};
use reign_client::route;
use rustls::{
    crypto::aws_lc_rs::{cipher_suite::TLS13_AES_256_GCM_SHA384, default_provider, kx_group::*},
    server::WebPkiClientVerifier,
    version::TLS13,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream},
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};
use tokio_util::task::AbortOnDropHandle;

const ALPN: &[u8] = b"remote-content/1";

impl Device {
    /// Only a Route relay.attach ciphertext stream from the active pairing
    /// may be used here. Keep the Reign connection alive while this runs.
    pub async fn relay(&self, peer: &[u8], host: bool, stream: route::Stream) -> Result<Channel> {
        let (wire, socket) = io::duplex(64 * 1024);
        let mut pump = Box::pin(forward(stream, wire));
        let tls = tokio::select! {
            result = timeout(Duration::from_secs(8), self.handshake(peer, host, socket, ALPN)) => result??,
            _ = &mut pump => anyhow::bail!("中继在验证对端时断开"),
        };
        let (mut channel, io) = pipe("Relay");
        channel.driver = Some(AbortOnDropHandle::new(tokio::spawn(async move {
            tokio::select! {
                _ = pump => (),
                _ = transfer(tls, io) => (),
            }
        })));
        Ok(channel)
    }

    /// Encrypt address exchange with the already verified session pins. Keep
    /// this ALPN separate from media so the two streams are not interchangeable.
    pub async fn private_signals<T: AsyncRead + AsyncWrite + Unpin>(
        &self,
        peer: &[u8],
        host: bool,
        socket: T,
    ) -> Result<impl AsyncRead + AsyncWrite + Unpin + use<T>> {
        self.handshake(peer, host, socket, b"remote-paths/2").await
    }

    async fn handshake<T: AsyncRead + AsyncWrite + Unpin>(
        &self,
        peer: &[u8],
        host: bool,
        socket: T,
        alpn: &[u8],
    ) -> Result<TlsStream<T>> {
        let id = self.identity();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.peer_certificate(peer)?)?;
        let mut provider = default_provider();
        provider.cipher_suites = vec![TLS13_AES_256_GCM_SHA384];
        provider.kx_groups = vec![X25519, SECP256R1];
        let provider = Arc::new(provider);
        let mut tls: TlsStream<_> = if host {
            let verifier =
                WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                    .build()?;
            let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&TLS13])?
                .with_client_cert_verifier(verifier)
                .with_single_cert(id.chain, id.key)?;
            cfg.send_tls13_tickets = 0;
            cfg.max_early_data_size = 0;
            cfg.alpn_protocols = vec![alpn.to_vec()];
            TlsAcceptor::from(Arc::new(cfg))
                .accept(socket)
                .await?
                .into()
        } else {
            let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&TLS13])?
                .with_root_certificates(roots)
                .with_client_auth_cert(id.chain, id.key)?;
            cfg.resumption = rustls::client::Resumption::disabled();
            cfg.enable_early_data = false;
            cfg.alpn_protocols = vec![alpn.to_vec()];
            TlsConnector::from(Arc::new(cfg))
                .connect(PEER_NAME.try_into()?, socket)
                .await?
                .into()
        };
        let (_, state) = tls.get_ref();
        ensure!(
            state.alpn_protocol() == Some(alpn)
                && state
                    .peer_certificates()
                    .and_then(|c| c.first())
                    .map(|c| c.as_ref())
                    == Some(peer),
            "中继对端身份不匹配"
        );

        // A TLS 1.3 client can finish before the server has verified its
        // certificate. Wait for the server's authenticated acknowledgement.
        if host {
            tls.write_u8(1).await?;
            tls.flush().await?;
        } else {
            ensure!(tls.read_u8().await? == 1, "中继版本不匹配");
        }
        Ok(tls)
    }
}

/// Map streaming TLS records onto bounded Route ciphertext messages; never
/// let one blocked direction stall reads from the other direction.
async fn forward(mut stream: route::Stream, mut wire: DuplexStream) -> Result<()> {
    let (tx, rx) = stream.parts();
    let (mut reader, mut writer) = io::split(&mut wire);
    tokio::select! {
        r = async {
            let mut chunk = vec![0; 64 * 1024];
            loop {
                let n = reader.read(&mut chunk).await?;
                if n == 0 { return Ok(()); }
                tx.send(chunk[..n].to_vec()).await?;
            }
        } => r,
        r = async {
            while let Some(chunk) = rx.recv_fragment().await? {
                ensure!(!chunk.bytes.is_empty(), "中继数据为空");
                writer.write_all(&chunk.bytes).await?;
            }
            Ok(())
        } => r,
    }
}

async fn transfer(tls: TlsStream<DuplexStream>, mut io: Io) -> Result<()> {
    let (mut reader, mut writer) = io::split(tls);
    tokio::select! {
        r = async {
            while let Some(msg) = io.outgoing.recv().await {
                ensure!(msg.len() <= MAX_MESSAGE, "中继数据超限");
                writer.write_u32(msg.len() as u32).await?;
                writer.write_all(&msg).await?;
                writer.flush().await?;
            }
            Ok(())
        } => r,
        r = async {
            loop {
                let len = reader.read_u32().await? as usize;
                ensure!(len <= MAX_MESSAGE, "中继数据超限");
                let mut msg = vec![0; len];
                reader.read_exact(&mut msg).await?;
                if io.incoming.send(msg).await.is_err() { return Ok(()); }
            }
        } => r,
    }
}
