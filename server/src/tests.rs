use super::*;
use route::{Bytes, Map};

fn operation(name: &str, session: &str) -> Open {
    let (codec, protection) = if name == SIGNAL {
        (Codec::Json, Protection::Transport)
    } else {
        (Codec::Bytes, Protection::EndToEnd)
    };
    let mut o = Open::new("remote", 1, name, Mode::Bidi, codec, protection, 5000);
    o.context = Some(Map::from([
        ("issuer".into(), "https://example.test".into()),
        ("sub".into(), "user1".into()),
        ("space_id".into(), "space1".into()),
        ("grant_id".into(), "grant1".into()),
        ("session_id".into(), session.into()),
        ("client_id".into(), "remote-mobile".into()),
        ("connection_epoch".into(), 1u64.into()),
        ("generation".into(), 1u64.into()),
        ("app_id".into(), "remote".into()),
        ("service_id".into(), "remote".into()),
        ("operation".into(), name.into()),
        ("api_major".into(), 1u64.into()),
        ("scopes".into(), Value::Array(vec!["remote:connect".into()])),
    ]));
    o
}

fn device(session: &str) -> Device {
    subject(&operation(SIGNAL, session)).unwrap()
}

fn join(role: Side) -> Join {
    Join {
        role,
        code: "01234567".into(),
    }
}

#[test]
fn validates_reign_context_and_rejects_weakened_protection() {
    let registry = Registry::default();
    for (key, value) in [
        ("client_id", "other".into()),
        ("app_id", "other".into()),
        ("operation", RELAY.into()),
        ("generation", 0u64.into()),
        ("session_id", "".into()),
        ("scopes", Value::Array(vec!["remote:guest".into()])),
    ] {
        let mut o = operation(SIGNAL, "viewer");
        o.context.as_mut().unwrap().insert(key.into(), value);
        assert_eq!(registry.admit(&o).err(), Some(Code::Forbidden));
    }
    let mut o = operation(SIGNAL, "host");
    o.context = None;
    assert_eq!(registry.admit(&o).err(), Some(Code::Forbidden));
    let _host = registry.join(device("host"), join(Side::Host)).unwrap();
    let _viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    let mut o = operation(RELAY, "host");
    o.protection = Protection::Transport;
    assert_eq!(registry.admit(&o).err(), Some(Code::Forbidden));
    o.protection = Protection::EndToEnd;
    let ok = registry.admit(&o).unwrap();
    assert!(ok.ciphertext.is_some());
    assert_eq!(registry.admit(&o).err(), Some(Code::Conflict));
}

#[test]
fn handshake_is_strict_and_server_events_cannot_be_forged() {
    for bad in [
        r#"["host","01234567"]"#,
        r#"{"role":"host","code":"01234567","sub":"alice"}"#,
        r#"{"role":"host","role":"viewer","code":"01234567"}"#,
        r#"{"role":"guest","code":"01234567"}"#,
        r#"{"role":"viewer","code":12345678}"#,
    ] {
        assert!(parse_object::<Join>(bad.as_bytes()).is_err());
    }
    for code in ["", "1234", "123456789", "1234-678", "１２３４"] {
        let mut request = join(Side::Host);
        request.code = code.into();
        assert_eq!(
            Registry::default().join(device("host"), request).err(),
            Some(Code::InvalidArgument)
        );
    }
    for msg in [
        PAIRED,
        WAITING,
        PONG,
        r#"{"type":"paired","type":"peer"}"#,
        r#"["ping"]"#,
    ] {
        assert!(signal_kind(msg.as_bytes()).is_err());
    }
    assert_eq!(signal_kind(br#"{"type":"ping"}"#).unwrap(), "ping");
}

#[test]
fn one_participant_per_session_and_invite_cannot_be_reused() {
    let registry = Registry::default();
    let host = registry.join(device("host"), join(Side::Host)).unwrap();
    assert!(!host.paired.is_cancelled());
    assert_eq!(registry.relay(&device("host")).err(), Some(Code::Forbidden));
    assert_eq!(
        registry.join(device("host"), join(Side::Viewer)).err(),
        Some(Code::Conflict)
    );
    assert_eq!(
        registry.join(device("other"), join(Side::Host)).err(),
        Some(Code::Conflict)
    );
    let viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    assert!(host.paired.is_cancelled());
    assert!(viewer.paired.is_cancelled());
    assert_eq!(
        registry.join(device("extra"), join(Side::Viewer)).err(),
        Some(Code::NotFound)
    );
    assert_eq!(
        registry.relay(&device("extra")).err(),
        Some(Code::Forbidden)
    );
    let mut changed = device("viewer");
    changed.grant = "new".into();
    assert_eq!(registry.relay(&changed).err(), Some(Code::Forbidden));
    let relay = registry.admit(&operation(RELAY, "host")).unwrap();
    drop(viewer);
    assert!(relay.revoked.is_cancelled());
    assert!(host.membership.stop.is_cancelled());
    let fresh = registry.join(device("host"), join(Side::Host)).unwrap();
    drop(host);
    drop(relay);
    assert!(!fresh.membership.stop.is_cancelled());
}

#[test]
fn simultaneous_viewers_cannot_both_claim_an_invite() {
    let registry = Registry::default();
    let _host = registry.join(device("host"), join(Side::Host)).unwrap();
    let ready = std::sync::Barrier::new(2);
    let replies = std::thread::scope(|scope| {
        let claim = |session| {
            ready.wait();
            registry.join(device(session), join(Side::Viewer))
        };
        let a = scope.spawn(move || claim("a"));
        let b = scope.spawn(move || claim("b"));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(replies.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        replies.iter().find_map(|r| r.as_ref().err()),
        Some(&Code::NotFound)
    );
}

#[tokio::test]
async fn same_codes_are_isolated_and_relay_shutdown_cancels_only_its_own_pair() {
    let registry = Registry::default();
    let host = registry.join(device("host"), join(Side::Host)).unwrap();
    let mut other_host = device("host2");
    other_host.space.subject = "user2".into();
    let mut other_viewer = device("viewer2");
    other_viewer.space = other_host.space.clone();
    assert_eq!(
        registry
            .join(other_viewer.clone(), join(Side::Viewer))
            .err(),
        Some(Code::NotFound)
    );
    let mut other = registry.join(other_host, join(Side::Host)).unwrap();
    let other_peer = registry.join(other_viewer, join(Side::Viewer)).unwrap();
    assert!(!host.paired.is_cancelled());
    other_peer
        .port
        .send
        .try_send(Bytes::from_static(b"hello"))
        .unwrap();
    assert_eq!(other.port.recv.recv().await.unwrap(), b"hello".as_slice());

    let viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    let (one, from_host) = registry.relay(&device("host")).unwrap();
    let (_two, mut to_viewer) = registry.relay(&device("viewer")).unwrap();
    for eom in [false, true] {
        from_host
            .send
            .try_send(Fragment {
                bytes: Bytes::from_static(&[0, 1, 0xff]),
                eom,
            })
            .unwrap();
        let part = to_viewer.recv.recv().await.unwrap();
        assert_eq!(part.bytes, [0, 1, 0xff].as_slice());
        assert_eq!(part.eom, eom);
    }
    drop(one);
    assert!(viewer.membership.stop.is_cancelled());
    assert!(host.membership.stop.is_cancelled());
    assert!(!other.membership.stop.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn expired_invitations_cannot_be_redeemed_during_shutdown() {
    let registry = Registry::default();
    let host = registry.join(device("host"), join(Side::Host)).unwrap();
    tokio::time::advance(rooms::INVITATION_TTL).await;
    assert_eq!(
        registry.join(device("late"), join(Side::Viewer)).err(),
        Some(Code::NotFound)
    );
    assert!(!host.paired.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn missed_codes_are_throttled_per_space() {
    let registry = Registry::default();
    for _ in 0..10 {
        assert_eq!(
            registry.join(device("bad"), join(Side::Viewer)).err(),
            Some(Code::NotFound)
        );
    }
    assert_eq!(
        registry.join(device("fresh"), join(Side::Viewer)).err(),
        Some(Code::Busy)
    );
    let mut other = device("other");
    other.space.id = "space2".into();
    assert_eq!(
        registry.join(other, join(Side::Viewer)).err(),
        Some(Code::NotFound)
    );
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(
        registry.join(device("fresh"), join(Side::Viewer)).err(),
        Some(Code::NotFound)
    );
}

#[test]
fn manifest_and_server_agree() {
    let manifest: toml::Value = toml::from_str(include_str!("../service.toml")).unwrap();
    assert_eq!(
        manifest["release"].as_str(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    let registry = Registry::default();
    let _host = registry.join(device("host"), join(Side::Host)).unwrap();
    let _viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    let operations = manifest["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 2);
    for entry in operations {
        let o = operation(entry["name"].as_str().unwrap(), "host");
        let a = registry.admit(&o).unwrap();
        assert_eq!(entry["codec"].as_str(), Some(o.codec.as_str()));
        assert_eq!(entry["mode"].as_str(), Some(o.mode.as_str()));
        assert_eq!(entry["protection"].as_str(), Some(o.protection.as_str()));
        assert_eq!(entry["scope"].as_str(), Some("remote:connect"));
        assert_eq!(entry["retry"].as_str(), Some("never"));
        for (field, n) in [
            ("message_max", a.limits.message_max),
            ("idle_ms", a.limits.idle.as_millis() as u32),
            ("lifetime_ms", a.limits.lifetime.as_millis() as u32),
            ("bytes_per_second", a.limits.bytes_per_second.unwrap()),
            ("deadline_ms", a.budget_ms),
        ] {
            assert_eq!(entry[field].as_integer(), Some(n.into()));
        }
    }
}
