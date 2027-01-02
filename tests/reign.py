#!/usr/bin/env python3
"""Exercise Remote against a fresh, local Reign account and a signed service package."""

import argparse
import contextlib
import json
import os
import platform
import re
import secrets
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import bridge

ROOT = Path(__file__).resolve().parents[1]
REIGN = Path(os.environ.get("REMOTE_TEST_REIGN", ROOT.parent / "Reign")).resolve()
BIN = REIGN / "target/debug"
LEGACY = Path(
    os.environ.get("REMOTE_TEST_LEGACY", ROOT / "target/lab/Reign-04")
).resolve()
OLD = LEGACY / "target/debug"
PROGRAM = Path(
    os.environ.get("REMOTE_TEST_SERVER", ROOT / "target/debug/remote-server")
).resolve()
PROBE = ROOT / "target/debug/examples/probe"
CLIENT = "remote-desktop"
SCOPE = "profile offline_access remote:connect"
SIGNAL = ("remote", "session.attach")
DISCOVERY = "/.well-known/oauth-authorization-server"

# Use the same OAuth/CSRF and service installation fixtures as Reign. Only trust
# a local checkout, never an existing deployment or a configured test URL.
sys.dont_write_bytecode = True
sys.path.insert(0, str(REIGN / "tests"))
import e2e
import managed
import pg
import portal
from directory import ports
from services import HOME, free_port, import_file, wait_for

e2e.ROUTE = str(BIN / "examples/route-check")


def bundle(tmp, packaged, previous_sample=None, oldest=None):
    system = {"Darwin": "macos", "Linux": "linux"}[platform.system()]
    arch = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "amd64"}[platform.machine()]
    if packaged:
        files = list(packaged.glob(f"remote-server-*-{system}-{arch}.reign"))
        assert len(files) == 1, "Expected a single signed Remote service for this host"
        key = (packaged / "publisher.pub").read_text().strip()
        return key, files[0].read_bytes()
    key = tmp / "publisher.pk8"
    package = tmp / "remote.reign"
    pack = BIN / "reign-pack"
    publisher = subprocess.check_output(
        [pack, "keygen", "--key", key], text=True, timeout=10
    ).strip()
    subprocess.run(
        [
            pack,
            "pack",
            "--key",
            key,
            "--dir",
            ROOT / "server",
            "--binary",
            PROGRAM,
            "--target",
            f"{system}-{arch}",
            "--out",
            package,
        ],
        check=True,
        timeout=90,
        stdout=subprocess.DEVNULL,
    )
    if previous_sample:
        managed.previous_sample(
            tmp, previous_sample, f"{system}-{arch}", OLD / "reign-pack", key
        )
    if oldest:
        managed.previous_sample(
            tmp, oldest, f"{system}-{arch}", OLD / "reign-pack", key, "v1"
        )
    key.unlink()
    return publisher, package.read_bytes()


@contextlib.contextmanager
def running(tmp, binary, env):
    proc = subprocess.Popen([binary, "serve"], cwd=tmp, env=env)
    try:
        for _ in range(180):
            assert proc.poll() is None, "The temporary Reign process stopped"
            if (
                subprocess.run(
                    [binary, "health"],
                    cwd=tmp,
                    env=env,
                    capture_output=True,
                    timeout=5,
                    check=False,
                ).returncode
                == 0
            ):
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("Temporary Reign readiness")
        yield
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def configure_host(tmp, checkout, port):
    (tmp / "reign.toml").write_text(
        (checkout / "reign.toml").read_text().replace("8780", str(port))
    )


def migrate(tmp, env, lab, port, password, older):
    # Start the original 0.4 host with its own SQLite volume. Never mount an
    # existing deployment or attempt to install a v1/v2 package in the new host.
    assert managed.legacy_version(older) == 2, (
        "Reign 0.5 requires Remote 0.2.0-pre.2 as the migration source"
    )
    configure_host(tmp, LEGACY, port)
    subprocess.run(
        [OLD / "reign", "init"],
        input=password + "\n",
        cwd=tmp,
        env=env,
        check=True,
        text=True,
    )
    profile = tmp / "legacy.portal"
    with os.fdopen(
        os.open(profile, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb"
    ) as out:
        subprocess.run(
            [
                OLD / "reign",
                "portal-create",
                "legacy",
                "--address",
                env["REIGN_ROUTE_BIND"],
                "--management",
            ],
            cwd=tmp,
            env=env,
            stdout=out,
            check=True,
        )
    with running(tmp, OLD / "reign", env), portal.browser_adapter(profile, port):
        admin = e2e.Browser(f"http://localhost:{port}")
        csrf = admin.login("admin", password)
        if (tmp / "v1.reign").is_file():
            v1 = (tmp / "v1.reign").read_bytes()
            assert managed.legacy_version(v1) == 1
            install(admin, csrf, v1)
            install(admin, csrf, older, upgrading_to="0.2.0-pre.2")
            print("PASS  0.1.1 to v2 via the original Reign 0.4 host", flush=True)
        else:
            install(admin, csrf, older)
        configure(admin, rooms_per_space=5)
        token = admin.tokens(SCOPE, CLIENT)["access_token"]
        space = admin.route(
            ("core", "spaces.list"), {"service_id": "remote"}, token=token
        )["spaces"][0]["space_id"]
        admin.route(
            SIGNAL, {"role": "viewer", "code": "00101110"}, 404, token, bidi=True
        )
    configure_host(tmp, REIGN, port)
    (tmp / "data").rename(tmp / "legacy")
    subprocess.run(
        [
            sys.executable,
            REIGN / "scripts/migrate-sqlite.py",
            "--source",
            tmp / "legacy",
            "--output",
            tmp / "before",
        ],
        cwd=tmp,
        env=env,
        check=True,
        timeout=60,
    )
    env["REIGN_DATABASE_URL"] = lab.url()
    subprocess.run(
        [BIN / "reign", "import-legacy", "--input", tmp / "before"],
        cwd=tmp,
        env=env,
        check=True,
        timeout=90,
    )
    assert (
        lab.query("SELECT count(*) FROM legacy_rows WHERE service_id='remote'") == "1"
    )
    assert lab.query("SELECT count(*) FROM grants") == "0"
    return space, token


@contextlib.contextmanager
def disposable(tmp, publisher, private=False, older=None):
    with pg.Lab() as lab:
        port = free_port()
        origin = f"http://localhost:{port}"
        (tmp / "plugins").mkdir()
        configure_host(tmp, REIGN, port)
        password = secrets.token_urlsafe(24)
        env = {k: v for k, v in lab.process_env.items() if not k.startswith("ROUTE_")}
        env.update(
            REIGN_SERVICE_BIND="127.0.0.1:0",
            REIGN_PUBLISHERS=publisher,
            REIGN_GITHUB_CATALOG="0",
        )
        portal.configure(env, port)
        migrated = migrate(tmp, env, lab, port, password, older) if older else None
        env["REIGN_DATABASE_URL"] = lab.url()
        if not older:
            subprocess.run(
                [BIN / "reign", "init"],
                cwd=tmp,
                env=env,
                text=True,
                input=password + "\n",
                check=True,
                timeout=30,
            )
        uri = "route://" + env["REIGN_ROUTE_BIND"]
        env.update(
            REIGN_ROUTE_PUBLIC=uri, REIGN_DIRECTORY_BIND=f"127.0.0.1:{ports(1)[0]}"
        )
        env["REIGN_ROUTE_DIRECTORY"] = "route://" + env["REIGN_DIRECTORY_BIND"]
        if private:
            env["REIGN_ROUTE_PORT"] = str(port)
        else:
            env["REIGN_BIND"] = f"127.0.0.1:{port}"
        profile = portal.provision(tmp, env, name="remote-tests") if private else None

        def cli(*args, text=True):
            return subprocess.run(
                [BIN / "reign", *args],
                cwd=tmp,
                env=env,
                check=True,
                capture_output=True,
                text=text,
                timeout=30,
            )

        with running(tmp, BIN / "reign", env):
            info = cli(
                "route-info", "--address", env["REIGN_ROUTE_BIND"]
            ).stdout.splitlines()
            assert info[0] == uri and info[1].startswith("SHA-256 ")
            with (
                portal.browser_adapter(profile, port)
                if private
                else contextlib.nullcontext()
            ):
                admin = e2e.Browser(origin)
                admin.cli, admin.route_uri, admin.pin, admin.password = (
                    cli,
                    uri,
                    info[1].split()[-1],
                    password,
                )
                discovery = admin.call(DISCOVERY)
                assert discovery["issuer"] == origin
                if private:
                    assert discovery["route_dial_address"] == env["REIGN_ROUTE_BIND"]
                    admin.route(SIGNAL, token=None, bidi=True, status=401)
                csrf = admin.login("admin", password)
                if older:
                    import_file(admin, csrf, older, status=400)
                    assert "旧服务" in admin.call("/admin/data?service=remote")
                yield admin, csrf, lab, migrated


def verify_migration(admin, lab, migrated):
    space, token = migrated
    admin.route(SIGNAL, token=token, bidi=True, status=401)
    fresh = admin.tokens(SCOPE, CLIENT)["access_token"]
    assert (
        admin.route(("core", "spaces.list"), {"service_id": "remote"}, token=fresh)[
            "spaces"
        ][0]["space_id"]
        == space
    )
    assert (
        lab.query("SELECT count(*) FROM legacy_rows WHERE service_id='remote'") == "0"
    )
    db = lab.query(
        "SELECT name FROM service_databases WHERE ready AND service_id='remote'"
    )
    assert db and "\n" not in db
    assert (
        lab.query("SELECT space_id||'|'||misses FROM pairing_budget", db)
        == space + "|1"
    )
    assert 'value="5"' in admin.call("/admin/data?service=remote")
    print(
        "PASS  v2 offline import to v3, old package refused, space and budget verified, old grant revoked",
        flush=True,
    )


def install(admin, csrf, package, upgrading_to=None):
    scopes = admin.call(DISCOVERY)["scopes_supported"]
    assert ("remote:connect" in scopes) == bool(upgrading_to)
    damaged = package[:-1] + bytes([package[-1] ^ 1])
    import_file(admin, csrf, damaged, status=400)
    ticket = import_file(admin, csrf, package)
    preview = admin.call(f"{HOME}?preview={ticket}")
    assert "发布签名已验证" in preview
    if "udp.observe" in preview:
        assert "申请读取以下操作的 QUIC 来源 IP 和 UDP 端口" in preview
    fields = e2e.Inputs(preview).values
    assert fields["service"] == "remote"
    admin.call(HOME + "/action", dict(fields, action="install"), 303)
    wait_for(
        admin,
        lambda page: "运行中" in page and (not upgrading_to or upgrading_to in page),
    )
    assert "remote:connect" in admin.call(DISCOVERY)["scopes_supported"]
    print(
        "PASS  signature rejection, installation, mTLS registration and readiness",
        flush=True,
    )


def permissions(admin, csrf):
    password = secrets.token_urlsafe(24)
    admin.call(
        "/admin/users",
        {
            "username": "second",
            "password": password,
            "display_name": "Second",
            "role": "member",
            "csrf": csrf,
        },
        303,
    )
    second = e2e.Browser(admin.origin)
    second.login("second", password)
    second_token = second.tokens(SCOPE, CLIENT)["access_token"]

    def space(token):
        resp = admin.route(
            ("core", "spaces.list"), {"service_id": "remote"}, token=token
        )
        return resp["spaces"][0]["space_id"]

    second_space = space(second_token)
    owner = None
    for client in (CLIENT, "remote-mobile"):
        token = admin.tokens(SCOPE, client)["access_token"]
        current = space(token)
        assert current != second_space and (not owner or current == owner)
        owner = current
        services = admin.route(("core", "services.list"), token=token)["services"]
        assert len(services) == 1 and services[0]["service_id"] == "remote"
        assert set(services[0]["operations"]) == {
            "session.attach",
            "devices.attach",
            "relay.attach",
            "udp.observe",
        }
        limited = admin.tokens("profile", client)["access_token"]
        observe = ("remote", "udp.observe")
        admin.route(observe, token=limited, status=403)
        admin.route(observe, {"session": "unpaired"}, token=token, status=403)
        admin.route(
            observe,
            {"session": "unpaired", "endpoint": "192.0.2.1:8000"},
            token=token,
            status=422,
        )
        admin.route(observe, {"session": "unpaired"}, token=token, tcp=True, status=503)
        admin.route(("remote", "devices.attach"), token=limited, bidi=True, status=403)
        admin.route(SIGNAL, token=limited, bidi=True, status=403)
        admin.route(SIGNAL, token=token, bidi=True, space=second_space, status=403)
        second.route(SIGNAL, token=second_token, bidi=True, space=current, status=403)
        admin.route(("remote", "relay.attach"), token=token, bidi=True, status=403)
        admin.route(SIGNAL, {"role": "host", "code": "bad"}, 422, token, bidi=True)
    # Keep the admin budget separate from the imported v2 test failure and
    # the cross-account check when the administrator lowers the limit to two.
    admin.route(SIGNAL, {"target": "0" * 64}, 404, second_token, bidi=True)
    print(
        "PASS  desktop/mobile OAuth PKCE, scopes, two-account isolation, relay protection and signal validation",
        flush=True,
    )
    return second_token


def event(proc, timeout):
    if not select.select([proc.stdout], [], [], timeout)[0]:
        raise TimeoutError("Timed out waiting for Remote probe")
    line = proc.stdout.readline()
    assert line, "Remote probe closed its output early"
    return json.loads(line)


def session(
    admin, relay=False, readonly=False, handover=False, network="auto", address=None
):
    viewer_client = "remote-mobile" if readonly else CLIENT
    host, viewer = (
        admin.tokens(SCOPE, "remote-mobile"),
        admin.tokens(SCOPE, viewer_client),
    )
    request = {
        "address": address or admin.route_uri,
        "pin": admin.pin,
        "host": host,
        "viewer": viewer,
        "host_name": "test-host-" + secrets.token_hex(8),
        "viewer_name": "test-viewer-" + secrets.token_hex(8),
        "relay": relay,
        "network": network,
        "readonly": readonly,
        "handover": handover,
    }
    proc = subprocess.Popen([PROBE], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        proc.stdin.write((json.dumps(request) + "\n").encode())
        proc.stdin.close()
        live = event(proc, 40)
        if network == "relay-disabled":
            assert live == {"relay_denied": True} and proc.wait(timeout=5) == 0
            print(
                "PASS  direct-only policy prevents fallback when unreachable",
                flush=True,
            )
            return
        expected = {
            "punch": {"P2P · QUIC · UDP 打洞"},
            "blocked-punch": {"Relay"},
            "server-punch": {"P2P · QUIC · UDP 打洞"},
            "blocked-server": {"Relay"},
            "reverse": {"P2P · QUIC · 反向"},
            "tcp": {"P2P · TCP"},
            "legacy": {"P2P · QUIC"},
        }.get(network, {"Relay"} if relay else {"P2P · QUIC"})
        assert (
            live["ok"] is True
            and live["path"] in expected
            and live["switched"] == handover
        )
        # A revocation must end the active direct link as well as the relay.
        # The read-only pair must survive past the initial 12-second grant lease.
        wait = 12.5 if readonly else 1.0
        assert not select.select([proc.stdout], [], [], wait)[0], "Premature disconnect"
        start = time.monotonic()
        admin.call(
            "/oauth/revoke",
            {"client_id": viewer_client, "token": viewer["access_token"]},
        )
        assert event(proc, 12)["revoked"] is True
        elapsed = time.monotonic() - start
        assert proc.wait(timeout=5) == 0
        admin.route(SIGNAL, token=viewer["access_token"], status=401, bidi=True)
        assert (
            admin.route(("core", "identity.get"), token=host["access_token"])[
                "username"
            ]
            == "admin"
        )
        mode = (
            "read-only, input denied and lease renewed" if readonly else "frame/input"
        )
        if handover:
            mode = "→ Relay, static frame and new input only"
        print(
            f"PASS  {network} {live['path']} {mode}, connect={live['connect_ms']}ms, switch={live['switch_ms']}ms, revoked in {elapsed:.2f}s, host grant intact",
            flush=True,
        )
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdin.close()
        proc.stdout.close()


def data_fields(admin):
    page = admin.call("/admin/data?service=remote")
    assert 'id="data-refresh"' not in page
    fields = e2e.Inputs(page).values
    return {k: fields[k] for k in ("csrf", "service", "generation")}


def configure(admin, **overrides):
    fields = data_fields(admin)
    changes = {"value." + k: str(v) for k, v in overrides.items()}
    admin.call("/admin/data/config", {**fields, **changes}, 303)
    wait_for(admin, lambda page: "运行中" in page)
    assert data_fields(admin)["generation"] != fields["generation"]


def update(admin, csrf, previous, package):
    """Upgrade a v3 installation without re-importing its database."""
    import tomllib

    def personal_space(token):
        spaces = admin.route(
            ("core", "spaces.list"), {"service_id": "remote"}, token=token
        )["spaces"]
        return spaces[0]["space_id"]

    install(admin, csrf, previous)
    configure(admin, rooms_per_space=7)
    old = admin.tokens(SCOPE, CLIENT)["access_token"]
    space = personal_space(old)
    services = admin.route(("core", "services.list"), token=old)["services"]
    ops = set(services[0]["operations"])
    supports_udp = "udp.observe" in ops
    supports_devices = "devices.attach" in ops
    assert ops - {"udp.observe", "devices.attach"} == {"session.attach", "relay.attach"}
    assert ("可读取 QUIC 来源 IP 和 UDP 端口" in admin.call(HOME)) == supports_udp
    with (ROOT / "server/service.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["release"]
    install(admin, csrf, package, upgrading_to=version)
    assert "可读取 QUIC 来源 IP 和 UDP 端口" in admin.call(HOME)
    if supports_devices:
        assert personal_space(old) == space
    else:
        admin.route(("core", "identity.get"), token=old, status=401)
    fresh = admin.tokens(SCOPE, CLIENT)["access_token"]
    assert personal_space(fresh) == space
    page = admin.call("/admin/data?service=remote")
    assert re.search(r'name="value\.rooms_per_space"[^>]* value="7"', page)
    assert re.search(r'name="value\.stun_server"[^>]* value=""', page)
    print(
        "PASS  v3 in-place update, UDP permission visible, old grant "
        + ("retained" if supports_devices else "revoked")
        + ", space and settings retained",
        flush=True,
    )


def nat_checks(admin):
    from nat import local_ipv4, server_nats, two_nats
    from services import exported

    def observations():
        return [
            e
            for e in exported(admin, "/admin/audit/download?service=remote")
            if e["source"] == "service" and e["action"] == "udp.observe"
        ]

    before = len(observations())

    # No extra UDP server or configuration. Let the real Route gateway see
    # the translated ports, and the real Remote service authorize each reply.
    for blocked, dropped in ((False, 0), (False, 4), (True, 0)):
        with server_nats(admin.route_uri, blocked, dropped) as address:
            session(
                admin,
                address=address,
                network="blocked-server" if blocked else "server-punch",
                handover=not blocked,
            )

    events = observations()
    assert len(events) == before + 6
    assert all(
        e["target"] == "udp.observe" and e["result"] == "success" for e in events
    )
    assert local_ipv4() not in json.dumps(events)
    assert local_ipv4() not in admin.call("/admin/logs/download?service=remote")
    print(
        "PASS  two authorized observations per pair and no mapped addresses in audit or logs",
        flush=True,
    )

    for blocked, drop_first in ((False, 0), (False, 4), (True, 0)):
        with two_nats(blocked, drop_first) as endpoint:
            configure(admin, stun_server=endpoint)
            session(
                admin,
                network="blocked-punch" if blocked else "punch",
                handover=not blocked,
            )
    configure(admin, stun_server="")
    assert len(observations()) == len(events)


def main():
    if not __debug__:
        raise SystemExit("Run without -O, tests require assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--service-only", action="store_true", help="skip the Remote client pair"
    )
    parser.add_argument(
        "--with-bridge",
        action="store_true",
        help="also check the native debug library and Route login",
    )
    parser.add_argument(
        "--package-dir",
        type=Path,
        help="install the matching trusted release and publisher.pub instead of a temporary build",
    )
    parser.add_argument(
        "--upgrade-from",
        type=Path,
        help="migrate a v2 package through the old Reign host before --package-dir",
    )
    parser.add_argument(
        "--update-from",
        type=Path,
        help="update a previous signed v3 service in place to --package-dir",
    )
    parser.add_argument(
        "--portal",
        action="store_true",
        help="use Reign's private local browser adapter, with a separate Route port",
    )
    parser.add_argument(
        "--nat",
        action="store_true",
        help="exercise translated and deliberately blocked UDP paths",
    )
    parser.add_argument(
        "--managed",
        action="store_true",
        help="check managed data, config, logs, audits and recovery",
    )
    parser.add_argument(
        "--previous-sample",
        type=Path,
        help="test-key upgrade from the published v2 artifact",
    )
    parser.add_argument(
        "--from-v1",
        type=Path,
        help="first upgrade a v1 service on the old host using the v2 package",
    )
    args = parser.parse_args()
    if args.from_v1 and not (args.previous_sample or args.upgrade_from):
        parser.error("--from-v1 requires the intermediate v2 package")
    if args.previous_sample and (args.package_dir or args.upgrade_from):
        parser.error("--previous-sample requires disposable signing")
    if args.nat and args.service_only:
        parser.error("--nat runs paired clients")
    if args.upgrade_from and not args.package_dir:
        parser.error("--upgrade-from also requires --package-dir")
    if args.update_from and (not args.package_dir or args.upgrade_from):
        parser.error("--update-from needs --package-dir and a fresh v3 host")
    binaries = [BIN / "reign", Path(e2e.ROUTE)]
    if args.portal or args.upgrade_from or args.previous_sample:
        binaries.append(BIN / "reign-portal")
    if args.upgrade_from or args.previous_sample:
        binaries.extend([OLD / "reign", OLD / "reign-pack"])
    if not args.package_dir:
        binaries.extend([BIN / "reign-pack", PROGRAM])
    if not args.service_only:
        binaries.append(PROBE)
    suffix = "dylib" if sys.platform == "darwin" else "so"
    library = ROOT / f"target/debug/libremote_core.{suffix}"
    if args.with_bridge:
        binaries.append(library)
    for binary in binaries:
        if not os.access(binary, os.X_OK):
            raise SystemExit(f"Build missing executable {binary} (see tests/README.md)")
    with tempfile.TemporaryDirectory(prefix="remote-reign-") as directory:
        tmp = Path(directory)
        publisher, package = bundle(
            tmp, args.package_dir, args.previous_sample, args.from_v1
        )
        older = (tmp / "previous.reign").read_bytes() if args.previous_sample else None
        if args.upgrade_from:
            if args.from_v1:
                (tmp / "v1.reign").write_bytes(args.from_v1.read_bytes())
            old_publisher, older = bundle(tmp, args.upgrade_from)
            assert old_publisher == publisher, "Upgrade must use the same publisher"
        with disposable(tmp, publisher, args.portal, older) as (
            admin,
            csrf,
            lab,
            migrated,
        ):
            if args.update_from:
                previous_key, previous = bundle(tmp, args.update_from)
                assert previous_key == publisher, "Update must use the same publisher"
                update(admin, csrf, previous, package)
            else:
                install(admin, csrf, package)
            if migrated:
                verify_migration(admin, lab, migrated)
            second_token = permissions(admin, csrf)
            if args.with_bridge:
                bridge.verify(admin, second_token, tmp, library)
            if not args.service_only:
                session(admin, relay=False)
                session(admin, relay=True)
                session(admin, relay=False, handover=True)
                session(admin, relay=True, readonly=True)
                session(admin, network="reverse")
                session(admin, network="tcp")
                session(admin, network="legacy")
                if args.nat:
                    nat_checks(admin)
            if args.managed:
                if not args.service_only:
                    configure(admin, allow_relay="false")
                    session(admin, network="relay-disabled", relay=True)
                    configure(admin, allow_relay="true")
                managed.exercise(
                    admin,
                    csrf,
                    configure,
                    data_fields,
                    not args.service_only,
                )


if __name__ == "__main__":
    main()
