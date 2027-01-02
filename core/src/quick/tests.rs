// These fixtures only use temporary directories and a loopback Route host.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use reign_client::route::{
    self, Admission, Call, Credentials, Host, Peer, Principal, Role, SessionInfo, Stream,
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

fn file(base: &Path) -> PathBuf {
    base.join("ROpenSource/Reign/quick-login/v1/remote-desktop.json")
}

fn publisher(base: &Path) -> Publisher {
    Publisher::new(base.into(), Store(Some(base.join("private"))))
}

fn sample(n: u8) -> Offer {
    Offer {
        offer_id: B64.encode([n; 32]),
        username: format!("user{n}"),
        trusted_root: "ab".repeat(32),
        expires_at: now() + 180,
    }
}

#[test]
fn discovery_has_only_public_hints_and_preserves_another_account() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let path = file(base);
    let mut a = publisher(base);
    let mut b = publisher(base);
    assert!(!base.join("ROpenSource").exists());
    a.remove()?;
    assert!(!base.join("ROpenSource").exists());
    a.publish(sample(1))?;
    let actual: Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(actual["version"], 1);
    assert_eq!(actual["client_id"], "remote-desktop");
    assert_eq!(actual.as_object().unwrap().len(), 3);
    let o = &actual["offers"][0];
    assert_eq!(o.as_object().unwrap().len(), 4);
    assert_eq!(o["username"], "user1");
    assert_eq!(o["trusted_root"], "ab".repeat(32));
    assert_eq!(o["offer_id"], B64.encode([1; 32]));
    assert!(o["expires_at"].as_u64().unwrap() > now());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(path.parent().unwrap())?.permissions().mode() & 0o777,
            0o700
        );
    }
    b.publish(sample(2))?;
    let mut refreshed = sample(1);
    refreshed.offer_id = B64.encode([9; 32]);
    a.publish(refreshed)?;
    let before = fs::read(&path)?;
    assert!(publisher(base).publish(sample(2)).is_err());
    assert_eq!(fs::read(&path)?, before);
    a.remove()?;
    let left: Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(left["offers"].as_array().unwrap().len(), 1);
    assert_eq!(left["offers"][0]["username"], "user2");
    drop(b);
    assert!(!path.exists());
    Ok(())
}

#[test]
fn reject_malformed_local_record_and_out_of_range_offers() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let t = now();
    let mut bad = sample(5);
    bad.expires_at = t + 301;
    assert!(!bad.valid(t));
    bad.expires_at = t;
    assert!(!bad.valid(t));
    bad = sample(5);
    bad.username = "a\u{202e}b".into();
    assert!(!bad.valid(t));
    bad = sample(5);
    bad.offer_id = "A".repeat(42);
    assert!(!bad.valid(t));
    bad = sample(5);
    bad.trusted_root = "not-a-pin".into();
    let mut handle = publisher(temp.path());
    assert!(handle.publish(bad).is_err());
    let path = file(temp.path());
    assert!(!path.exists());
    handle.publish(sample(5))?;
    let mut tampered: Value = serde_json::from_slice(&fs::read(&path)?)?;
    tampered["client_id"] = "rift-desktop".into();
    fs::write(&path, tampered.to_string())?;
    assert!(handle.publish(sample(5)).is_err());
    tampered["client_id"] = "remote-desktop".into();
    tampered["offers"][0]["unexpected"] = true.into();
    fs::write(&path, tampered.to_string())?;
    assert!(handle.publish(sample(5)).is_err());
    fs::write(&path, " ".repeat(16385))?;
    assert!(handle.publish(sample(5)).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn reject_links_and_other_users_reading_files() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let victim = tempfile::tempdir()?;
    symlink(victim.path(), base.join("ROpenSource"))?;
    let mut a = publisher(base);
    assert!(a.publish(sample(1)).is_err());
    assert_eq!(victim.path().read_dir()?.count(), 0);
    fs::remove_file(base.join("ROpenSource"))?;
    a.publish(sample(1))?;
    let path = file(base);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    assert!(a.publish(sample(1)).is_err());
    fs::remove_file(&path)?;
    let other = victim.path().join("existing");
    fs::write(&other, b"keep")?;
    symlink(&other, &path)?;
    assert!(a.publish(sample(1)).is_err());
    assert_eq!(fs::read(&other)?, b"keep");
    Ok(())
}

fn request(time: u64) -> Value {
    json!({"request_id":"private-request","name":"Rift","client_id":"rift-desktop","username":"alice",
        "user_code":"001234","scope":"profile offline_access","expires_at":time+110,
        "permissions":[{"id":"profile","label":"读取账号资料"},{"id":"offline_access","label":"保持登录"}]})
}

#[test]
fn check_account_client_lifetime_digits_and_exact_permissions() {
    let t = now();
    let valid = |v| serde_json::from_value::<Request>(v).is_ok_and(|r| r.valid("alice", t));
    assert!(valid(request(t)));
    for (key, value) in [
        ("username", json!("bob")),
        ("client_id", json!("other")),
        ("user_code", json!("12345")),
        ("user_code", json!(123456)),
        ("user_code", json!("x23456")),
        ("expires_at", json!(t)),
        ("expires_at", json!(t + 121)),
        ("scope", json!("profile offline_access admin")),
        ("scope", json!("profile offline_access rift:sync")),
        ("name", json!("abc\n")),
        ("request_id", json!("")),
        ("extra", json!("bad")),
    ] {
        let mut v = request(t);
        v[key] = value;
        assert!(!valid(v), "{key}");
    }
    let mut sync = request(t);
    sync["scope"] = json!("profile offline_access rift:manage rift:sync rift:connect");
    assert!(!valid(sync.clone()));
    for id in ["rift:connect", "rift:sync", "rift:manage"] {
        sync["permissions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"label":id}));
    }
    assert!(valid(sync.clone()));
    sync["permissions"][1]["id"] = "profile".into();
    assert!(!valid(sync));
}

#[derive(Default)]
struct HostState {
    request: Option<Value>,
    offered: bool,
    unsupported: bool,
    decisions: Vec<String>,
    removed: bool,
}
#[derive(Default)]
struct Fixture(Mutex<HostState>);

#[route::async_trait]
impl Host for Fixture {
    async fn authenticate(
        &self,
        _: &Peer,
        _: Role,
        _: &Credentials,
        _: Option<&Principal>,
    ) -> route::Result<Principal> {
        Ok(Principal::new("fixture", "fixture", 30000))
    }
    async fn authorize(&self, _: &SessionInfo, op: &Open) -> route::Result<Admission> {
        if op.service_id != "core"
            || op.api_major != 1
            || op.protection != Protection::Transport
            || op.mode != Mode::Unary
            || op.codec != Codec::Json
            || op.budget_ms > 8000
        {
            return Err(Code::Forbidden);
        }
        Ok(Admission::new("quick-test", op.budget_ms))
    }
    async fn dispatch(&self, call: Call, stream: &mut Stream) -> route::Result<()> {
        let bytes = stream.recv().await?.ok_or(Code::InvalidArgument)?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| Code::InvalidArgument)?;
        if stream.recv().await?.is_some() {
            return Err(Code::InvalidArgument);
        }
        let id = B64.encode([1u8; 32]);
        let reply = {
            let mut f = self.0.lock().unwrap();
            match call.open.operation.as_str() {
                "quick.publish" if body == json!({"target_client_id":"rift-desktop"}) => {
                    if f.unsupported {
                        return Err(Code::NotFound);
                    }
                    f.offered = true;
                    json!({"offer_id":id,"expires_at":now()+180})
                }
                "quick.pending" if body == json!({"offer_id":id}) => {
                    json!({"requests":f.request.iter().collect::<Vec<_>>()})
                }
                "quick.decide"
                    if body["request_id"] == "private-request"
                        && body.as_object().unwrap().len() == 2 =>
                {
                    f.decisions.push(body["decision"].as_str().unwrap().into());
                    f.request = None;
                    json!({"ok":true})
                }
                "quick.withdraw" if body == json!({"offer_id":id}) => {
                    f.removed = true;
                    json!({"ok":true})
                }
                _ => return Err(Code::Forbidden),
            }
        };
        stream.send(reply.to_string()).await
    }
}

async fn connect(host: Arc<Fixture>) -> Result<(Connection, Connection)> {
    let key = rcgen::KeyPair::generate()?;
    let cert =
        rcgen::CertificateParams::new(vec!["route.reign.invalid".into()])?.self_signed(&key)?;
    let mut roots = route::RootCertStore::empty();
    roots.add(cert.der().clone())?;
    let id = route::Identity {
        chain: vec![cert.der().clone()],
        key: route::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
    };
    let server = route::Server::bind("127.0.0.1:0".parse()?, route::ServerConfig::new(id)).await?;
    let cfg = route::ClientConfig::new(server.local_addr(), "route.reign.invalid", roots);
    let (a, b) = tokio::join!(
        cfg.connect(route::Credentials::new("fixture", vec![])),
        async { server.accept().await.unwrap().authenticate(host).await }
    );
    Ok((a?, b?))
}

async fn wait(source: &mut Source, predicate: impl Fn(&Value) -> bool) -> Result<Value> {
    Ok(timeout(Duration::from_secs(8), async {
        loop {
            source.changed().await;
            let mut event = json!({"platform":"Windows"});
            source.render(&mut event);
            if predicate(&event["quickLogin"]) {
                return event["quickLogin"].take();
            }
        }
    })
    .await?)
}

#[tokio::test]
async fn no_publish_without_consent_and_no_files_for_unsupported_host() -> Result<()> {
    let host = Arc::new(Fixture::default());
    let (conn, _server) = connect(host.clone()).await?;
    let tmp = tempfile::tempdir()?;
    let mut source = Source::default();
    source.resume(&conn, "alice", &"ab".repeat(32), &Store::default());
    assert!(source.active.is_none());
    host.0.lock().unwrap().unsupported = true;
    source.enable()?;
    source.start(conn, "alice".into(), "ab".repeat(32), publisher(tmp.path()));
    let view = wait(&mut source, |v| v["mode"] == "off").await?;
    assert_eq!(view["message"], UNSUPPORTED);
    assert!(!host.0.lock().unwrap().offered);
    assert!(!tmp.path().join("ROpenSource").exists());
    Ok(())
}

#[tokio::test]
async fn route_rechecks_the_displayed_request_and_withdraws_on_pause() -> Result<()> {
    for mode in ["approve", "deny", "changed", "cancel"] {
        let host = Arc::new(Fixture::default());
        host.0.lock().unwrap().request = Some(request(now()));
        let (conn, _server) = connect(host.clone()).await?;
        let tmp = tempfile::tempdir()?;
        let mut source = Source::default();
        source.enable()?;
        source.start(
            conn.clone(),
            "alice".into(),
            "ab".repeat(32),
            publisher(tmp.path()),
        );
        let view = wait(&mut source, |v| v["request"].is_object()).await?;
        let req = &view["request"];
        assert_eq!(req["digits"], "001234");
        assert_eq!(req["permissions"].as_array().unwrap().len(), 2);
        assert!(!view.to_string().contains("private-request"));
        assert!(!view.to_string().contains("offer_id"));
        assert!(file(tmp.path()).exists());
        assert!(
            source
                .decide(&json!({"nonce":"other","approve":true}))
                .is_err()
        );
        assert!(host.0.lock().unwrap().decisions.is_empty());
        if mode != "cancel" {
            if mode == "changed" {
                host.0.lock().unwrap().request.as_mut().unwrap()["permissions"][0]["label"] =
                    "已变更".into();
            }
            source.decide(&json!({"nonce":req["nonce"],"approve":mode!="deny"}))?;
            let done = wait(&mut source, |v| v["request"].is_null()).await?;
            if mode == "changed" {
                assert_eq!(done["message"], EXPIRED);
            } else {
                assert_eq!(done["mode"], "on");
            }
        }
        source.pause().await;
        let observed = host.0.lock().unwrap();
        assert!(observed.removed);
        assert_eq!(
            observed.decisions,
            match mode {
                "approve" | "deny" => vec![mode],
                _ => vec![],
            }
        );
        assert!(!file(tmp.path()).exists());
        conn.close();
    }
    Ok(())
}
