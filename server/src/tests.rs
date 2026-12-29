use super::*;
use reign_service::{DatabaseInfo, PreviousData, Registration, Resources};
use route::{Bytes, CancellationToken, Map, Value};

fn bootstrap(dir: &std::path::Path) -> Bootstrap {
    let db = dir.canonicalize().unwrap().join("remote.sqlite3");
    if !db.exists() {
        std::fs::File::create(&db).unwrap();
    }
    let mut resources = Resources::default();
    resources.data_version = 2;
    resources.database = Some(DatabaseInfo {
        path: db,
        schema_version: 1,
    });
    resources.audit_enabled = true;
    resources.config = serde_json::from_value(serde_json::json!({
        "rooms_per_space":3,"misses_per_minute":10,"stun_server":"","allow_relay":true
    }))
    .unwrap();
    Bootstrap {
        registration: Registration {
            service_id: "remote".into(),
            instance_id: "test".into(),
            release: env!("CARGO_PKG_VERSION").into(),
            api_major: 1,
            manifest_sha256: "unused".into(),
        },
        address: "127.0.0.1:0".parse().unwrap(),
        data_dir: dir.into(),
        resources: Some(resources),
        server_ca: String::new(),
        client_cert: String::new(),
        client_key: String::new(),
    }
}

async fn fixture(dir: &std::path::Path) -> Remote {
    let b = bootstrap(dir);
    let settings = Settings::load(&b).unwrap();
    Remote {
        audit: b.audit().unwrap(),
        pairing: Pairing {
            db: managed::database(&b).await.unwrap(),
            registry: Registry::new(settings.rooms_per_space),
            max_misses: settings.misses_per_minute,
        },
        settings,
    }
}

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
        ("request_id".into(), "request".into()),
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

#[tokio::test]
async fn validates_reign_context_and_rejects_weakened_protection() {
    let dir = tempfile::tempdir().unwrap();
    let service = fixture(dir.path()).await;
    let registry = &service.pairing.registry;
    for (key, value) in [
        ("client_id", "other".into()),
        ("app_id", "other".into()),
        ("operation", RELAY.into()),
        ("generation", 0u64.into()),
        ("session_id", "".into()),
        ("request_id", "".into()),
        ("issuer", "".into()),
        ("connection_epoch", 0u64.into()),
        ("scopes", Value::Array(vec!["remote:guest".into()])),
    ] {
        let mut o = operation(SIGNAL, "viewer");
        o.context.as_mut().unwrap().insert(key.into(), value);
        assert_eq!(service.admit(&o).err(), Some(Code::Forbidden));
    }
    let mut o = operation(SIGNAL, "host");
    o.context = None;
    assert_eq!(service.admit(&o).err(), Some(Code::Forbidden));
    let _host = registry.join(device("host"), join(Side::Host)).unwrap();
    let viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    _host.approve();
    viewer.approve();
    let mut o = operation(RELAY, "host");
    o.protection = Protection::Transport;
    assert_eq!(service.admit(&o).err(), Some(Code::Forbidden));
    o.protection = Protection::EndToEnd;
    let ok = service.admit(&o).unwrap();
    assert!(ok.ciphertext.is_some());
    assert_eq!(service.admit(&o).err(), Some(Code::Conflict));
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
    assert_eq!(signal_kind(br#"{"type":"ping"}"#).unwrap().kind, "ping");
}

#[tokio::test]
async fn relay_needs_both_approvals_and_explicit_service_permission() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = fixture(dir.path()).await;
    let registry = &service.pairing.registry;
    let host = registry.join(device("host"), join(Side::Host)).unwrap();
    let viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    let open = operation(RELAY, "viewer");
    assert_eq!(service.admit(&open).err(), Some(Code::Forbidden));
    host.approve();
    assert_eq!(service.admit(&open).err(), Some(Code::Forbidden));
    viewer.approve();
    service.settings.allow_relay = false;
    assert_eq!(service.admit(&open).err(), Some(Code::Forbidden));
    service.settings.allow_relay = true;
    assert!(service.admit(&open).is_ok());
}

#[tokio::test]
async fn one_participant_per_session_and_invite_cannot_be_reused() {
    let dir = tempfile::tempdir().unwrap();
    let service = fixture(dir.path()).await;
    let registry = &service.pairing.registry;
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
    assert_eq!(registry.relay(&device("host")).err(), Some(Code::Forbidden));
    viewer.approve();
    assert_eq!(registry.relay(&device("host")).err(), Some(Code::Forbidden));
    host.approve();
    let relay = service.admit(&operation(RELAY, "host")).unwrap();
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
    host.approve();
    viewer.approve();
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

#[tokio::test]
async fn failed_attempts_survive_restart_across_grants_and_expire() {
    let dir = tempfile::tempdir().unwrap();
    let service = fixture(dir.path()).await;
    for _ in 0..10 {
        assert_eq!(
            service
                .pairing
                .reserve(device("bad"), join(Side::Viewer), CancellationToken::new())
                .await
                .err(),
            Some(Code::NotFound)
        );
    }
    drop(service);
    let service = fixture(dir.path()).await;
    let mut new = device("new");
    new.space.epoch = 7;
    new.grant = "new-grant".into();
    assert_eq!(
        service
            .pairing
            .reserve(new, join(Side::Viewer), CancellationToken::new())
            .await
            .err(),
        Some(Code::Busy)
    );
    let mut other = device("other");
    other.space.id = "different".into();
    assert_eq!(
        service
            .pairing
            .reserve(other, join(Side::Viewer), CancellationToken::new())
            .await
            .err(),
        Some(Code::NotFound)
    );
    service
        .pairing
        .db
        .run(|conn| {
            conn.execute(
                "UPDATE pairing_budget SET started=started-61 WHERE space_id='space1'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        service
            .pairing
            .reserve(
                device("fresh"),
                join(Side::Viewer),
                CancellationToken::new()
            )
            .await
            .err(),
        Some(Code::NotFound)
    );
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        service
            .pairing
            .reserve(device("cancelled"), join(Side::Host), cancel)
            .await
            .err(),
        Some(Code::Cancelled)
    );
}

#[tokio::test]
async fn migration_is_repeatable_and_rejects_unexpected_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = bootstrap(dir.path());
    b.resources.as_mut().unwrap().previous = Some(PreviousData {
        manifest_version: 1,
        data_version: 1,
        schema_version: None,
        restoring: true,
    });
    drop(managed::database(&b).await.unwrap());
    drop(managed::database(&b).await.unwrap());
    b.resources
        .as_mut()
        .unwrap()
        .previous
        .as_mut()
        .unwrap()
        .data_version = 3;
    assert!(managed::database(&b).await.is_err());
    b.resources.as_mut().unwrap().previous = None;
    let path = b
        .resources()
        .unwrap()
        .database
        .as_ref()
        .unwrap()
        .path
        .clone();
    {
        let db = reign_service::rusqlite::Connection::open(&path).unwrap();
        db.pragma_update(None, "user_version", 4).unwrap();
    }
    assert!(managed::database(&b).await.is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(managed::database(&b).await.is_err());
    assert!(!path.exists());
}

#[test]
fn policy_and_feature_negotiation_are_bounded() {
    for good in ["", "stun.example.net:3478", "10.0.0.3:3478"] {
        assert!(managed::valid_endpoint(good));
    }
    for bad in [
        "udp://host:3478",
        "host:0",
        "user@host:3478",
        "host:22",
        "missing-port",
        "a..b:1234",
    ] {
        assert!(!managed::valid_endpoint(bad));
    }
    let registry = Registry::new(1);
    let host = registry.join(device("a"), join(Side::Host)).unwrap();
    let mut other = join(Side::Host);
    other.code = "23456789".into();
    assert_eq!(registry.join(device("b"), other).err(), Some(Code::Busy));
    let viewer = registry.join(device("c"), join(Side::Viewer)).unwrap();
    host.advertise();
    host.advertise();
    assert!(!viewer.negotiated());
    viewer.advertise();
    assert!(host.negotiated());
    assert!(!host.approved());
    host.approve();
    host.approve();
    assert!(!viewer.approved());
    viewer.approve();
    assert!(host.approved());
}

#[tokio::test]
async fn manifest_and_server_agree() {
    let dir = tempfile::tempdir().unwrap();
    let service = fixture(dir.path()).await;
    let registry = &service.pairing.registry;
    let manifest: toml::Value = toml::from_str(include_str!("../service.toml")).unwrap();
    assert_eq!(
        manifest["release"].as_str(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    let _host = registry.join(device("host"), join(Side::Host)).unwrap();
    let viewer = registry.join(device("viewer"), join(Side::Viewer)).unwrap();
    _host.approve();
    viewer.approve();
    assert_eq!(manifest["manifest_version"].as_integer(), Some(2));
    assert_eq!(manifest["min_reign"].as_str(), Some("0.4.0-pre.1"));
    assert_eq!(manifest["data_version"].as_integer(), Some(2));
    assert_eq!(manifest["database"]["schema_version"].as_integer(), Some(1));
    assert_eq!(manifest["audit"]["enabled"].as_bool(), Some(true));
    let operations = manifest["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 2);
    for entry in operations {
        let o = operation(entry["name"].as_str().unwrap(), "host");
        let a = service.admit(&o).unwrap();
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
