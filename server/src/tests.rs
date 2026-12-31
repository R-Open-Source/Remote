use super::*;
use reign_service::{DatabaseInfo, PreviousData, Registration, Resources, sqlx};
use route::{Bytes, CancellationToken, Map, Value};

fn bootstrap() -> Bootstrap {
    let mut resources = Resources::default();
    resources.data_version = 3;
    resources.database = Some(DatabaseInfo {
        url: "postgresql://127.0.0.1:1/unused".to_string(),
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
        data_dir: Default::default(),
        resources: Some(resources),
        server_ca: String::new(),
        client_cert: String::new(),
        client_key: String::new(),
    }
}

fn fixture() -> Remote {
    let b = bootstrap();
    let settings = Settings::load(&b).unwrap();
    Remote {
        audit: b.audit().unwrap(),
        pairing: Pairing {
            db: reign_service::ServiceDb::connect_lazy(
                &b.resources().unwrap().database.as_ref().unwrap().url,
            )
            .unwrap(),
            registry: Registry::new(settings.rooms_per_space),
            max_misses: settings.misses_per_minute,
        },
        settings,
    }
}

fn operation(name: &str, session: &str) -> Open {
    let (codec, protection) = if matches!(name, SIGNAL | OBSERVE) {
        (Codec::Json, Protection::Transport)
    } else {
        (Codec::Bytes, Protection::EndToEnd)
    };
    let mut o = Open::new("remote", 1, name, Mode::Bidi, codec, protection, 5000);
    if name == OBSERVE {
        o.mode = Mode::Unary;
    }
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
    let service = fixture();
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
async fn observation_is_opted_in_approved_one_shot_and_belongs_to_the_signalling_grant() {
    let mut service = fixture();
    let mut o = operation(OBSERVE, "another-quic-connection");
    assert_eq!(service.admit(&o).err(), Some(Code::Unavailable));
    o.context
        .as_mut()
        .unwrap()
        .insert("udp_source".into(), "10.1.2.3:45001".into());
    assert!(service.admit(&o).is_ok());
    o.mode = Mode::Bidi;
    assert!(service.admit(&o).is_err());
    o.mode = Mode::Unary;
    service.settings.stun_server = "10.1.2.1:3478".into();
    assert_eq!(service.admit(&o).err(), Some(Code::Unavailable));
    assert!(parse_object::<Observation>(br#"{"session":"s","endpoint":"10.0.0.1:8000"}"#).is_err());
    let r = &service.pairing.registry;
    let host = r.join(device("host"), join(Side::Host)).unwrap();
    let mut other = device("viewer");
    other.grant = "other".into();
    let viewer = r.join(other, join(Side::Viewer)).unwrap();
    let mut probe = device("probe");
    assert!(r.observe(&probe, "host").is_err());
    host.advertise();
    viewer.advertise();
    host.approve();
    assert!(r.observe(&probe, "host").is_err());
    viewer.approve();
    assert!(r.observe(&probe, "viewer").is_err());
    assert!(r.observe(&device("host"), "host").is_err());
    probe.space.epoch += 1;
    assert!(r.observe(&probe, "host").is_err());
    probe.space.epoch -= 1;
    let lease = r.observe(&probe, "host").unwrap();
    assert_eq!(r.observe(&probe, "host").err(), Some(Code::Conflict));
    drop(viewer);
    assert!(lease.is_cancelled());
    assert!(r.observe(&probe, "host").is_err());
}

#[tokio::test]
async fn relay_needs_both_approvals_and_explicit_service_permission() {
    let mut service = fixture();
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
    let service = fixture();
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
#[ignore = "run tests/postgres.py with an isolated PostgreSQL cluster"]
async fn postgres_lifecycle() {
    let mut b = bootstrap();
    b.resources.as_mut().unwrap().database.as_mut().unwrap().url =
        std::env::var("REMOTE_TEST_DATABASE").unwrap();
    let mut service = fixture();
    let db = managed::database(&b).await.unwrap();
    service.pairing.db = db.clone();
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
    let mut service = fixture();
    service.pairing.db = managed::database(&b).await.unwrap();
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
    sqlx::query("UPDATE pairing_budget SET started=started-61 WHERE space_id='space1'")
        .execute(&db)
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

    // All racing first misses for a new space count toward the same budget.
    let mut attempts = tokio::task::JoinSet::new();
    for i in 0..30 {
        let pairing = service.pairing.clone();
        attempts.spawn(async move {
            let mut user = device(&format!("racer{i}"));
            user.space.id = "new-space".into();
            pairing
                .reserve(user, join(Side::Viewer), CancellationToken::new())
                .await
                .err()
        });
    }
    let mut misses = 0;
    while let Some(result) = attempts.join_next().await {
        match result.unwrap() {
            Some(Code::NotFound) => misses += 1,
            Some(Code::Busy) => (),
            _ => panic!("unexpected pairing result"),
        }
    }
    assert_eq!(misses, 10);
    check_import(&db).await;

    sqlx::query("UPDATE reign_migrations SET checksum='corrupt'")
        .execute(&db)
        .await
        .unwrap();
    assert!(managed::database(&b).await.is_err());
}

async fn check_import(db: &reign_service::ServiceDb) {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    let old = PreviousData {
        manifest_version: 2,
        data_version: 2,
        schema_version: Some(1),
        restoring: false,
    };
    sqlx::query("CREATE TABLE public.reign_legacy_rows(relation text, ordinal bigint, data jsonb, PRIMARY KEY(relation, ordinal))")
        .execute(db).await.unwrap();
    for n in 1..=257i64 {
        let space = URL_SAFE_NO_PAD.encode(Sha256::digest(format!("legacy\0remote\0user{n}")));
        let data = serde_json::json!({"issuer":"legacy","subject":format!("user{n}"),"space_id":space,"started":9,"misses":4});
        sqlx::query("INSERT INTO reign_legacy_rows VALUES('pairing_budget',$1,$2::jsonb)")
            .bind(n)
            .bind(data.to_string())
            .execute(db)
            .await
            .unwrap();
    }
    let counts = || async {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT count(*) FROM reign_legacy_rows),
            (SELECT count(*) FROM pairing_budget WHERE issuer='legacy' AND started=9 AND misses=4)",
        )
        .fetch_one(db)
        .await
        .unwrap()
    };
    let v1 = PreviousData {
        manifest_version: 1,
        data_version: 1,
        schema_version: None,
        restoring: false,
    };
    assert!(managed::import_legacy(db, v1).await.is_err());
    // Each invalid last row must roll back a fully inserted first batch.
    for update in [
        "relation='unknown'",
        "ordinal=300",
        "data=data || '{\"misses\":61}'::jsonb",
        "data=data || '{\"space_id\":\"wrong\"}'::jsonb",
        "data=data || '{\"extra\":1}'::jsonb",
        "data=(SELECT data FROM reign_legacy_rows WHERE ordinal=1)",
    ] {
        sqlx::query("INSERT INTO reign_legacy_rows SELECT relation,258,data FROM reign_legacy_rows WHERE ordinal=257")
            .execute(db).await.unwrap();
        sqlx::query(&format!(
            "UPDATE reign_legacy_rows SET {update} WHERE ordinal=258"
        ))
        .execute(db)
        .await
        .unwrap();
        assert!(managed::import_legacy(db, old).await.is_err());
        assert_eq!(counts().await, (258, 0));
        sqlx::query("DELETE FROM reign_legacy_rows WHERE ordinal>=258")
            .execute(db)
            .await
            .unwrap();
    }
    managed::import_legacy(db, old).await.unwrap();
    assert_eq!(counts().await, (0, 257));
    managed::import_legacy(db, old).await.unwrap();
    assert_eq!(counts().await, (0, 257));
}

#[test]
fn migration_requires_a_known_source_and_destination() {
    let mut b = bootstrap();
    for (manifest_version, data_version, schema_version, valid) in [
        (1, 1, None, false),
        (2, 2, Some(1), true),
        (3, 3, Some(1), true),
        (2, 2, None, false),
        (3, 2, Some(1), false),
        (3, 3, Some(2), false),
        (1, 3, None, false),
        (4, 4, None, false),
    ] {
        b.resources.as_mut().unwrap().previous = Some(PreviousData {
            manifest_version,
            data_version,
            schema_version,
            restoring: false,
        });
        let result = managed::validate_version(&b);
        assert_eq!(result.is_ok(), valid);
        if valid {
            assert_eq!(result.unwrap().is_some(), manifest_version < 3);
        }
    }
    b.resources.as_mut().unwrap().previous = None;
    assert!(managed::validate_version(&b).unwrap().is_none());
    b.resources.as_mut().unwrap().data_version = 2;
    assert!(managed::validate_version(&b).is_err());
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
    let service = fixture();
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
    assert_eq!(manifest["manifest_version"].as_integer(), Some(3));
    assert_eq!(manifest["min_reign"].as_str(), Some("0.5.1-pre.2"));
    assert_eq!(manifest["data_version"].as_integer(), Some(3));
    assert_eq!(manifest["database"]["engine"].as_str(), Some("postgresql"));
    assert_eq!(
        manifest["migrate_from"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_integer().unwrap())
            .collect::<Vec<_>>(),
        [2]
    );
    let clients: toml::Value = toml::from_str(include_str!("../clients.toml")).unwrap();
    let entries = clients["clients"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for (row, id) in entries.iter().zip(["remote-desktop", "remote-mobile"]) {
        assert_eq!(row["id"].as_str(), Some(id));
        assert_eq!(row["native_login"].as_bool(), Some(true));
        assert_eq!(
            row["scopes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>(),
            ["profile", "offline_access", "remote:connect"]
        );
    }
    assert_eq!(manifest["database"]["schema_version"].as_integer(), Some(1));
    assert_eq!(manifest["audit"]["enabled"].as_bool(), Some(true));
    let operations = manifest["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 3);
    for entry in operations {
        let mut o = operation(entry["name"].as_str().unwrap(), "host");
        if o.operation == OBSERVE {
            o.context
                .as_mut()
                .unwrap()
                .insert("udp_source".into(), "10.2.3.4:40000".into());
        }
        let a = service.admit(&o).unwrap();
        assert_eq!(entry["codec"].as_str(), Some(o.codec.as_str()));
        assert_eq!(entry["mode"].as_str(), Some(o.mode.as_str()));
        assert_eq!(entry["protection"].as_str(), Some(o.protection.as_str()));
        assert_eq!(entry["scope"].as_str(), Some("remote:connect"));
        assert_eq!(entry["retry"].as_str(), Some("never"));
        if o.operation == OBSERVE {
            assert_eq!(entry["udp_source"].as_bool(), Some(true));
            assert_eq!(entry["request_max"].as_integer(), Some(256));
            assert_eq!(entry["response_max"].as_integer(), Some(128));
            assert_eq!(entry["deadline_ms"].as_integer(), Some(a.budget_ms.into()));
            continue;
        }
        assert!(entry.get("udp_source").is_none());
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
