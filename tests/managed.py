"""Run only inside tests/reign.py's disposable account host."""

import hashlib
import io
import json
import re
import secrets
import subprocess
import urllib.parse
import zipfile

# Unmodified public Remote 0.1.1 fixtures. Inspect only the released bytes.
PREVIOUS = {
    "linux-amd64": "025a16ef6a69cbd24c93c2456239c61aaef28c4e8ddb7f76a05cc84e1a826406",
    "linux-arm64": "ea00eec48428e663645288ef6c3f78d30e04a84a88cb354778991835c2d9554e",
    "macos-arm64": "afd907cffe031256239f771bd04129bba025d4f1a333be38c69307d68c8646a8",
}


def previous_sample(tmp, source, target, pack, key):
    """Sign the known prior binary with the same ephemeral test key as the candidate."""
    raw = source.read_bytes()
    if hashlib.sha256(raw).hexdigest() != PREVIOUS[target] or raw[:8] != b"REIGNPK1":
        raise ValueError("Need the published v0.1.1 package for this test platform")
    old = tmp / "legacy"
    old.mkdir()
    with zipfile.ZipFile(io.BytesIO(raw[8:-64])) as archive:
        assert archive.read("platform").decode() == target
        for name in ("service.toml", "clients.toml"):
            (old / name).write_bytes(archive.read(name))
        binary = old / "server"
        binary.write_bytes(archive.read("bin/server"))
        binary.chmod(0o700)
    subprocess.run(
        [
            pack,
            "pack",
            "--dir",
            old,
            "--binary",
            binary,
            "--target",
            target,
            "--key",
            key,
            "--out",
            tmp / "previous.reign",
        ],
        stdout=subprocess.DEVNULL,
        check=True,
        timeout=90,
    )


def migrated_from_v1(previous):
    """A v2 patch update has no v1 pre-migration snapshot to restore."""
    if not previous:
        return False
    with zipfile.ZipFile(io.BytesIO(previous[8:-64])) as archive:
        manifest = archive.read("service.toml")
    version = re.search(rb"^manifest_version\s*=\s*(\d+)\s*$", manifest, re.MULTILINE)
    assert version and version[1] in (b"1", b"2")
    return version[1] == b"1"


def exercise(admin, csrf, previous, configure, data_fields, with_clients):
    import e2e
    from services import HOME, exported, wait_for

    page = "/admin/data?service=remote"
    actions = "/admin/data/action"
    settings = "/admin/data/config"
    scope = "profile offline_access remote:connect"
    client = "remote-desktop"
    services = ("core", "services.list")
    audit = "/admin/audit/download?service=remote"
    logs = "/admin/logs/download?service=remote"
    token = admin.tokens(scope, client)["access_token"]

    def running():
        wait_for(admin, lambda html: "运行中" in html)
        assert "SQLite · 结构 1" in admin.call(page)

    def restore(point):
        admin.call(
            actions,
            dict(data_fields(admin), action="restore", confirm="remote", backup=point),
            303,
        )
        running()

    def miss(grant, code="80517249"):
        request = {
            "id": "remote",
            "op": "session.attach",
            "issuer": admin.origin,
            "token": grant,
            "body": {"role": "viewer", "code": code},
            "bidi": True,
        }
        proc = subprocess.run(
            [e2e.ROUTE],
            text=True,
            input=json.dumps(request),
            capture_output=True,
            timeout=20,
            check=True,
        )
        return json.loads(proc.stdout.strip().splitlines()[-1])["error"]

    running()
    if with_clients:
        actions_seen = {
            (entry["action"], entry["target"])
            for entry in exported(admin, audit)
            if entry["source"] == "service" and entry["result"] == "success"
        }
        assert actions_seen >= {
            ("session.invite", "session.attach"),
            ("session.join", "session.attach"),
            ("session.approve", "session.attach"),
            ("relay.attach", "relay.attach"),
        }
        print("PASS  both approvals and encrypted relay attachment audited", flush=True)
    if migrated_from_v1(previous):
        html = admin.call(page)
        assert "迁移前" in html and "恢复时迁移" in html
        restore(e2e.Inputs(html).values["backup"])
        admin.route(services, status=401, token=token)
        token = admin.tokens(scope, client)["access_token"]
        assert (
            admin.route(services, token=token)["services"][0]["service_id"] == "remote"
        )
        print(
            "PASS  v1 restore into v2, no invitation restored, old OAuth revoked",
            flush=True,
        )

    password = secrets.token_urlsafe(24)
    admin.call(
        "/admin/users",
        {
            "username": "budget",
            "password": password,
            "display_name": "Limit",
            "role": "member",
            "csrf": csrf,
        },
        303,
    )
    second = e2e.Browser(admin.origin)
    second.login("budget", password)
    second.call(page, status=403)
    second.call(logs, status=403)
    fields = data_fields(admin)
    for k, v in [
        ("misses_per_minute", "0"),
        ("rooms_per_space", "13"),
        ("allow_relay", "maybe"),
        ("not_a_field", "1"),
    ]:
        admin.call(settings, {**fields, "value." + k: v}, 400)
    admin.call(settings, {**fields, "value.stun_server": "invalid endpoint"}, 303)
    wait_for(admin, lambda html: "已恢复原版本" in html and "运行中" in html)
    assert "invalid endpoint" not in admin.call(page)
    assert admin.route(services, token=token)["services"][0]["status"] == "ready"
    configure(admin, misses_per_minute=2)
    admin.call(settings, {**fields, "value.rooms_per_space": "11"}, 400)
    other = second.tokens(scope, client)["access_token"]
    assert miss(other) == "NOT_FOUND"
    admin.call(actions, dict(data_fields(admin), action="backup"), 303)
    running()
    html = admin.call(page)
    assert "手动" in html
    point = e2e.Inputs(html).values["backup"]
    assert miss(other) == "NOT_FOUND" and miss(other) == "BUSY"
    # Updating policy replaces the instance. The budget is tied to the account.
    configure(admin, rooms_per_space=1)
    assert miss(second.tokens(scope, client)["access_token"]) == "BUSY"
    assert miss(token, "80517248") == "NOT_FOUND"
    print(
        "PASS  admin-only typed policy, failed candidate rollback, per-account budget across restart",
        flush=True,
    )

    admin.call(
        actions,
        dict(data_fields(admin), action="restore", confirm="wrong", backup=point),
        400,
    )
    restore(point)
    admin.route(services, status=401, token=token)
    second.route(services, status=401, token=other)
    grant = second.tokens(scope, client)["access_token"]
    assert miss(grant) == "NOT_FOUND" and miss(grant) == "BUSY"

    # A normal stop/start invalidates authorizations, never preserves live rooms.
    def lifecycle(action, state):
        fields = e2e.Inputs(admin.call(HOME)).values
        admin.call(HOME + "/action", dict(fields, action=action), 303)
        wait_for(admin, lambda html: state in html)

    lifecycle("stop", "已停用")
    lifecycle("start", "运行中")
    second.route(services, status=401, token=grant)
    assert miss(second.tokens(scope, client)["access_token"]) == "BUSY"
    print(
        "PASS  backup and restore of SQLite and settings, service restart, grants invalidated",
        flush=True,
    )

    entries = exported(admin, audit)
    denied = next(
        e for e in entries if e["action"] == "session.deny" and e["result"] == "denied"
    )
    assert denied["source"] == "service" and denied["target"] == "session.attach"
    assert any(e["action"] == "backup.create" for e in entries)
    q = urllib.parse.urlencode({"request": denied["request_id"]})
    associated = exported(admin, logs + "&" + q)
    assert {e["source"] for e in associated} >= {"sdk", "route"}
    assert all(e["request_id"] == denied["request_id"] for e in associated)
    for path in (audit, logs):
        raw = admin.call(path)
        for secret in [
            password,
            token,
            grant,
            "80517249",
            "80517248",
            "invalid endpoint",
        ]:
            assert secret not in raw
    print(
        "PASS  correlated Reign audit and structured logs, no codes, credentials or invalid setting",
        flush=True,
    )
