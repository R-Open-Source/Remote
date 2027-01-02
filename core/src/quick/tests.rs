use super::*;

#[test]
fn allow_only_rift_login_or_explicit_complete_sync() {
    assert!(allowed("profile offline_access"));
    assert!(allowed(
        "rift:sync rift:connect offline_access profile rift:manage"
    ));
    for scope in [
        "profile",
        "profile offline_access rift:sync",
        "profile profile offline_access",
        "profile offline_access remote:connect",
        "profile offline_access rift:admin",
    ] {
        assert!(!allowed(scope));
    }
    assert!(!readable("Rift\u{202e}"));
    assert!(!readable("\n"));
}

fn request() -> Request {
    serde_json::from_value(json!({
        "request_id":"fixture","client_id":"rift-desktop","username":"alice","name":"Rift",
        "user_code":"001234","expires_at":200,"scope":"profile offline_access",
        "permissions":[{"id":"profile","label":"读取资料"},{"id":"offline_access","label":"保持登录"}]
    })).unwrap()
}

#[test]
fn match_exact_request_and_keep_private_identifiers_out_of_ui() {
    let prompt = Prompt {
        request: request(),
        nonce: "local".into(),
    };
    let mut other = request();
    assert!(prompt.matches(&other));
    other.permissions[1].label = "other".into();
    assert!(!prompt.matches(&other));
    let mut replacement = request();
    replacement.username = "bob".into();
    assert!(!prompt.matches(&replacement));
    replacement = request();
    replacement.user_code = "000000".into();
    assert!(!prompt.matches(&replacement));
    let view = prompt.display();
    assert_eq!(view["digits"], "001234");
    assert_eq!(view["clientId"], "rift-desktop");
    assert_eq!(view["permissions"].as_array().unwrap().len(), 2);
    assert!(!view.to_string().contains("fixture"));
    assert_eq!(view["nonce"], "local");
}

#[test]
fn prompt_requires_interactive_confirmation_and_is_desktop_only() {
    let mut source = Source::default();
    let mut state = json!({"platform":"Windows"});
    source.render(&mut state);
    assert_eq!(state["quickLogin"]["mode"], "off");
    assert!(
        source
            .decide(&json!({"nonce":"old","approve":true}))
            .is_err()
    );
    assert!(source.enable(json!("unrequested")).is_err());
    source.last = json!({"mode":"password"});
    source.enable(json!("test-only")).unwrap();
    let mut phone = json!({"platform":"iOS"});
    source.render(&mut phone);
    assert!(phone.get("quickLogin").is_none());
    source.render(&mut state);
    assert!(!state.to_string().contains("test-only"));
}
