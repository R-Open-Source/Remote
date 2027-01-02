//! One approved Remote session. Exchange the certificate and compare the pair
//! fingerprint over signalling before issuing any listen, dial or relay call.
#![forbid(unsafe_code)]

mod addresses;
mod direct;
pub mod lan;
mod punch;
mod relay;
pub use direct::Listener;
pub use punch::{Offer, Punch, Punched};
use reign_client::route;

use anyhow::{Result, ensure};
use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use route::{CertificateDer, Identity, PrivateKeyDer, RootCertStore};
use time::{Duration, OffsetDateTime};
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

const PEER_NAME: &str = "peer.remote.invalid";
pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;

/// Never persist this identity or reuse it across invitations.
pub struct Device(Identity);

impl Device {
    pub fn new() -> Result<Self> {
        let key = KeyPair::generate()?;
        let now = OffsetDateTime::now_utc();
        let mut params = CertificateParams::new(vec![PEER_NAME.into()])?;
        params.not_before = now - Duration::minutes(10);
        params.not_after = now + Duration::hours(2);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        Ok(Self(Identity {
            chain: vec![params.self_signed(&key)?.der().clone()],
            key: PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        }))
    }

    pub fn certificate(&self) -> Vec<u8> {
        self.0.chain[0].to_vec()
    }

    fn identity(&self) -> Identity {
        Identity {
            chain: self.0.chain.clone(),
            key: self.0.key.clone_key(),
        }
    }

    fn peer_certificate(&self, peer: &[u8]) -> Result<CertificateDer<'static>> {
        ensure!(
            !peer.is_empty() && peer.len() <= 4096 && *peer != *self.0.chain[0],
            "无效的对端证书"
        );
        Ok(CertificateDer::from(peer.to_vec()))
    }

    fn trust(&self, peer: &[u8]) -> Result<RootCertStore> {
        let mut roots = RootCertStore::empty();
        roots.add(self.peer_certificate(peer)?)?;
        Ok(roots)
    }
}

/// Keep this value alive for the session. Dropping it closes the accepted
/// connection or aborts the driver including any blocked reads and writes.
pub struct Channel {
    pub tx: mpsc::Sender<Vec<u8>>,
    pub rx: mpsc::Receiver<Vec<u8>>,
    pub path: String,
    connection: Option<route::Connection>,
    disallow_relay: Option<route::CancellationToken>,
    driver: Option<AbortOnDropHandle<()>>,
    udp: Option<AbortOnDropHandle<()>>,
}

impl Channel {
    /// Before switching paths, the caller also checks Reign liveness and
    /// exchanges a fresh switch acknowledgement. Refuse any protocol error,
    /// authorization error or attempted second fallback.
    pub fn may_relay(&self) -> bool {
        self.disallow_relay
            .as_ref()
            .is_some_and(|blocked| !blocked.is_cancelled())
    }
}

struct Io {
    outgoing: mpsc::Receiver<Vec<u8>>,
    incoming: mpsc::Sender<Vec<u8>>,
}

fn pipe(path: &str) -> (Channel, Io) {
    let (tx, outgoing) = mpsc::channel(4);
    let (incoming, rx) = mpsc::channel(4);
    (
        Channel {
            tx,
            rx,
            path: path.into(),
            connection: None,
            disallow_relay: None,
            driver: None,
            udp: None,
        },
        Io { outgoing, incoming },
    )
}

#[cfg(test)]
mod tests;
