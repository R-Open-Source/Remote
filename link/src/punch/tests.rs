use super::*;

fn response(endpoint: ([u8; 4], u16), transaction: [u8; 12]) -> Vec<u8> {
    let mut data = header(0x0101, transaction).to_vec();
    data.extend_from_slice(&[0x80, 0x22, 0, 3, b'r', b't', b'e', 0]); // padded SOFTWARE
    data.extend_from_slice(&[0, 0x20, 0, 8, 0, 1]);
    data.extend_from_slice(&(endpoint.1 ^ 0x2112).to_be_bytes());
    data.extend_from_slice(&(u32::from_be_bytes(endpoint.0) ^ MAGIC).to_be_bytes());
    data[2..4].copy_from_slice(&20u16.to_be_bytes());
    data
}

#[test]
fn binding_parser_requires_an_exact_transaction_and_complete_unique_mapping() {
    let id = rand::random();
    let data = response(([10, 0, 0, 7], 53839), id);
    assert_eq!(mapped(&data, id), Some("10.0.0.7:53839".parse().unwrap()));
    for end in 0..data.len() {
        assert_eq!(mapped(&data[..end], id), None);
    }
    for offset in [0, 1, 3, 4, 8, 19, 22, 23, 29, 31, 33] {
        let mut bad = data.clone();
        bad[offset] ^= 0xfe;
        assert_eq!(mapped(&bad, id), None, "offset {offset}");
    }
    let mut duplicate = data.clone();
    duplicate.extend_from_slice(&data[28..]);
    duplicate[3] = 32;
    assert!(mapped(&duplicate, id).is_none());
    for target in [
        ([127, 0, 0, 1], 5123),
        ([0, 0, 0, 0], 5123),
        ([224, 0, 1, 1], 5123),
        ([10, 2, 0, 1], 53),
    ] {
        assert!(mapped(&response(target, id), id).is_none());
    }
}

#[tokio::test]
async fn binding_ignores_wrong_observer_and_stale_transaction() {
    let local = (Ipv4Addr::LOCALHOST, 0);
    let observer = UdpSocket::bind(local).await.unwrap();
    let stranger = UdpSocket::bind(local).await.unwrap();
    let pending = UdpSocket::bind(local).await.unwrap();
    let peer = observer.local_addr().unwrap();
    let answer = async {
        let mut buf = [0; 32];
        let (n, client) = observer.recv_from(&mut buf).await.unwrap();
        assert_eq!(n, 20);
        let id = buf[8..20].try_into().unwrap();
        assert_eq!(&buf[..20], &header(1, id));
        stranger
            .send_to(&response(([10, 0, 0, 1], 7000), id), client)
            .await
            .unwrap();
        observer
            .send_to(&response(([10, 0, 0, 2], 7000), [0; 12]), client)
            .await
            .unwrap();
        observer
            .send_to(&response(([10, 0, 0, 3], 7000), id), client)
            .await
            .unwrap();
    };
    let (got, ()) = tokio::join!(binding(&pending, peer), answer);
    assert_eq!(got.unwrap(), "10.0.0.3:7000".parse().unwrap());
}

#[tokio::test]
async fn only_the_verified_peer_can_complete_the_check() {
    let local = (Ipv4Addr::LOCALHOST, 0);
    let a = UdpSocket::bind(local).await.unwrap();
    let b = UdpSocket::bind(local).await.unwrap();
    let stranger = UdpSocket::bind(local).await.unwrap();
    let port = a.local_addr().unwrap();
    a.connect(b.local_addr().unwrap()).await.unwrap();
    let sent = header(0x11, rand::random());
    let expected = header(0x11, rand::random());
    let check = probe(&a, &sent, &expected);
    tokio::pin!(check);
    stranger.send_to(&expected, port).await.unwrap();
    b.send_to(&sent, port).await.unwrap();
    b.send_to(&expected[..19], port).await.unwrap();
    assert!(
        timeout(Duration::from_millis(55), &mut check)
            .await
            .is_err()
    );
    b.send_to(&expected, port).await.unwrap();
    timeout(Duration::from_secs(1), check)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn reject_local_control_ports_and_self_replays_before_probe() {
    let me = Device::new().unwrap();
    let peer = Device::new().unwrap();
    let local = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let punch = Punch::new(local, "10.0.0.2:35000".parse().unwrap());
    let mut offer = punch.offer();
    offer.endpoint = "10.0.0.2:35001".parse().unwrap();
    assert!(
        punch
            .check(offer, &me, &peer.certificate(), false)
            .await
            .is_err()
    );
    for address in [
        "127.0.0.1:50000",
        "169.254.169.254:50000",
        "10.0.0.1:53",
        "[fd00::1%3]:4200",
    ] {
        assert!(!allowed(address.parse().unwrap()));
    }
}
