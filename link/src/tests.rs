use crate::{Channel, Device, MAX_MESSAGE, PEER_NAME};
use reign_client::route;
use route::{
    Admission, Bytes, Call, CallLimits, CiphertextHandler, ClientConfig, Codec, Connection,
    Credentials, Host, Mode, Open, Peer, Principal, Protection, Role, Server, ServerConfig,
    SessionInfo, Stream,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

const SENTINEL: &[u8] = b"private-frame-sentinel-not-for-relay";

pub(crate) async fn round_trip(mut client: Channel, mut server: Channel) {
    timeout(Duration::from_secs(10), async {
        // Larger than both the Route credit and an inner TLS record; send
        // concurrently to detect deadlocks and cross-frame corruption.
        let frame = vec![0xab; MAX_MESSAGE];
        let mut reply = frame.clone();
        reply[..SENTINEL.len()].copy_from_slice(SENTINEL);
        client.tx.send(frame.clone()).await.unwrap();
        server.tx.send(reply.clone()).await.unwrap();
        client.tx.send(Vec::new()).await.unwrap();
        client.tx.send(vec![1, 2, 3]).await.unwrap();
        assert_eq!(server.rx.recv().await.unwrap(), frame);
        assert_eq!(client.rx.recv().await.unwrap(), reply);
        assert_eq!(server.rx.recv().await.unwrap(), Vec::<u8>::new());
        assert_eq!(server.rx.recv().await.unwrap(), [1, 2, 3]);
        let tx = client.tx.clone();
        drop(client);
        tx.closed().await;
        assert!(server.rx.recv().await.is_none());
        assert_eq!(server.may_relay(), server.path != "Relay");
    })
    .await
    .unwrap();
}

// Two independent Route connections to a disposable ciphertext-only relay.
struct Hop {
    send: mpsc::Sender<Bytes>,
    recv: Mutex<Option<mpsc::Receiver<Bytes>>>,
    seen: Arc<Mutex<Vec<u8>>>,
}

struct Gateway(Arc<Hop>);

#[route::async_trait]
impl Host for Gateway {
    async fn authenticate(
        &self,
        _: &Peer,
        _: Role,
        _: &Credentials,
        _: Option<&Principal>,
    ) -> route::Result<Principal> {
        Ok(Principal::new("test", "test", 30000))
    }
    async fn authorize(&self, _: &SessionInfo, o: &Open) -> route::Result<Admission> {
        assert_eq!(o.protection, Protection::EndToEnd);
        let mut a = Admission::new("test", o.budget_ms);
        a.ciphertext = Some(self.0.clone());
        Ok(a)
    }
}

#[route::async_trait]
impl CiphertextHandler for Hop {
    async fn dispatch_ciphertext(&self, _: Call, stream: &mut Stream) -> route::Result<()> {
        let (tx, rx) = stream.parts();
        let mut recv = self.recv.lock().unwrap().take().unwrap();
        tokio::select! {
            _ = self.send.closed() => Ok(()),
            r = async {
                while let Some(b) = rx.recv().await? {
                    self.seen.lock().unwrap().extend_from_slice(&b);
                    self.send.send(b).await.map_err(|_| route::Code::Cancelled)?;
                }
                Ok(())
            } => r,
            r = async {
                while let Some(b) = recv.recv().await {
                    tx.send(b).await?;
                }
                Ok(())
            } => r,
        }
    }
}

async fn hop(gateway: Hop) -> (Connection, Connection, Stream) {
    let id = Device::new().unwrap();
    let roots = Device::new().unwrap().trust(&id.certificate()).unwrap();
    let s = Server::bind(
        "127.0.0.1:0".parse().unwrap(),
        ServerConfig::new(id.identity()),
    )
    .await
    .unwrap();
    let cfg = ClientConfig::new(s.local_addr(), PEER_NAME, roots);
    let (client, server) = tokio::join!(cfg.connect(Credentials::new("fixture", vec![])), async {
        s.accept()
            .await
            .unwrap()
            .authenticate(Arc::new(Gateway(Arc::new(gateway))))
            .await
    });
    let client = client.unwrap();
    let s = client
        .open_ciphertext(
            Open::new(
                "remote",
                1,
                "relay.attach",
                Mode::Bidi,
                Codec::Bytes,
                Protection::EndToEnd,
                3000,
            ),
            CallLimits::default(),
        )
        .await
        .unwrap();
    (client, server.unwrap(), s)
}

#[tokio::test]
async fn relay_is_mutually_authenticated_and_observes_only_ciphertext() {
    for reject in [true, false] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = (mpsc::channel(4), mpsc::channel(4));
        let (_c1, _s1, left) = hop(Hop {
            send: a.0,
            recv: Some(b.1).into(),
            seen: seen.clone(),
        })
        .await;
        let (_c2, _s2, right) = hop(Hop {
            send: b.0,
            recv: Some(a.1).into(),
            seen: seen.clone(),
        })
        .await;
        let host = Device::new().unwrap();
        let viewer = Device::new().unwrap();
        let host_pin = host.certificate();
        let viewer_pin = if reject {
            Device::new().unwrap().certificate()
        } else {
            viewer.certificate()
        };
        let (server, client) = tokio::join!(
            host.relay(&viewer_pin, true, left),
            viewer.relay(&host_pin, false, right)
        );
        if reject {
            assert!(server.is_err() && client.is_err());
        } else {
            let client = client.unwrap();
            assert_eq!(client.path, "Relay");
            round_trip(client, server.unwrap()).await;
            let data = seen.lock().unwrap();
            assert!(data.len() > 2 * MAX_MESSAGE);
            assert!(!data.windows(SENTINEL.len()).any(|w| w == SENTINEL));
        }
    }
}
