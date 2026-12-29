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
PROGRAM = Path(os.environ.get("REMOTE_TEST_SERVER", ROOT / "target/debug/remote-server")).resolve()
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
from services import HOME, free_port, import_file, wait_for

e2e.ROUTE = str(BIN / "examples/route-check")


def bundle(tmp, packaged):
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
    key.unlink()
    return publisher, package.read_bytes()


@contextlib.contextmanager
def disposable(tmp, publisher, private=False):
    # Fresh issuer, ports, publisher, credentials and database for each run.
    port = free_port()
    origin = f"http://localhost:{port}"
    (tmp / "plugins").mkdir()
    (tmp / "reign.toml").write_text(
        f'issuer = "{origin}"\nbind = "127.0.0.1:{port}"\n'
        'database = "data/reign.sqlite3"\nmodule_dir = "plugins"\n'
        'route_bind = "127.0.0.1:0"\nservice_bind = "127.0.0.1:0"\n'
        f'publishers = ["{publisher}"]\n'
    )
    password = secrets.token_urlsafe(24)
    env = {k: v for k, v in os.environ.items() if not k.startswith("REIGN_")}
    binary = BIN / "reign"
    if private:
        import portal

        actual = portal.configure(env, port)
        # The public name points at the local portal, the private Route gateway
        # binds a different port. This catches an SDK ignoring discovery.
        env["REIGN_ROUTE_PORT"] = str(port)
        assert actual != port
    subprocess.run(
        [binary, "init"],
        cwd=tmp,
        env=env,
        text=True,
        input=password + "\n",
        check=True,
        timeout=20,
        stdout=subprocess.DEVNULL,
    )
    if private:
        profile = portal.provision(tmp, env, name="remote-integration")
    proc = subprocess.Popen([binary, "serve"], cwd=tmp, env=env)
    try:
        for _ in range(100):
            assert proc.poll() is None, "The temporary Reign process stopped"
            health = subprocess.run(
                [binary, "health"],
                cwd=tmp,
                env=env,
                capture_output=True,
                timeout=5,
                check=False,
            )
            if health.returncode == 0:
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("Temporary Reign readiness")
        adapter = portal.browser_adapter(profile, port) if private else contextlib.nullcontext()
        with adapter:
            admin = e2e.Browser(origin)
            discovery = admin.call(DISCOVERY)
            assert discovery["issuer"] == origin
            if private:
                assert discovery["route_dial_address"] == env["REIGN_ROUTE_BIND"]
                assert discovery["route_endpoint"] == f"route://localhost:{port}"
                # A working device portal alone cannot open any personal session.
                admin.route(SIGNAL, token=None, bidi=True, status=401)
            yield admin, admin.login("admin", password)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def install(admin, csrf, package, upgrading=False):
    assert ("remote:connect" in admin.call(DISCOVERY)["scopes_supported"]) == upgrading
    if upgrading:
        token = admin.tokens(SCOPE, CLIENT)["access_token"]

        def generation():
            service, = admin.route(("core", "services.list"), token=token)["services"]
            assert service["service_id"] == "remote" and service["status"] == "ready"
            return service["generation"]

        previous = generation()
    damaged = package[:-1] + bytes([package[-1] ^ 1])
    import_file(admin, csrf, damaged, status=400)
    ticket = import_file(admin, csrf, package)
    preview = admin.call(f"{HOME}?preview={ticket}")
    assert "发布签名已验证" in preview
    fields = e2e.Inputs(preview).values
    assert fields["service"] == "remote"
    admin.call(HOME + "/action", dict(fields, action="install"), 303)
    page = wait_for(admin, lambda page: "运行中" in page)
    if upgrading:
        version = re.search(r'^release = "([^"]+)"', (ROOT / "server/service.toml").read_text(), re.M)[1]
        assert version in page and generation() > previous, "Service did not switch to this release"
        print(f"PASS  upgraded to {version}, existing OAuth grant still valid", flush=True)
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
        assert set(services[0]["operations"]) == {"session.attach", "relay.attach"}
        limited = admin.tokens("profile", client)["access_token"]
        admin.route(SIGNAL, token=limited, bidi=True, status=403)
        admin.route(SIGNAL, token=token, bidi=True, space=second_space, status=403)
        second.route(SIGNAL, token=second_token, bidi=True, space=current, status=403)
        admin.route(("remote", "relay.attach"), token=token, bidi=True, status=403)
        admin.route(SIGNAL, {"role": "host", "code": "bad"}, 422, token, bidi=True)
        admin.route(
            SIGNAL, {"role": "viewer", "code": "00001111"}, 404, token, bidi=True
        )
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


def session(admin, relay, readonly=False, handover=False):
    viewer_client = "remote-mobile" if readonly else CLIENT
    host, viewer = admin.tokens(SCOPE, CLIENT), admin.tokens(SCOPE, viewer_client)
    request = {
        "issuer": admin.origin,
        "host": host,
        "viewer": viewer,
        "relay": relay,
        "readonly": readonly,
        "handover": handover,
    }
    proc = subprocess.Popen([PROBE], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        proc.stdin.write((json.dumps(request) + "\n").encode())
        proc.stdin.close()
        live = event(proc, 40)
        expected = {"Relay"} if relay else {"P2P · QUIC", "P2P · TCP"}
        assert live["ok"] is True and live["path"] in expected and live["switched"] == handover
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
            f"PASS  {live['path']} {mode}, revoked in {elapsed:.2f}s, host grant intact",
            flush=True,
        )
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdin.close()
        proc.stdout.close()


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
        help="also check the native debug library and the PKCE callback",
    )
    parser.add_argument(
        "--package-dir", type=Path,
        help="install the matching trusted release and publisher.pub instead of a temporary build",
    )
    parser.add_argument(
        "--upgrade-from", type=Path,
        help="install an older trusted package directory before the current --package-dir",
    )
    parser.add_argument(
        "--portal", action="store_true",
        help="use Reign's private local browser adapter, with a separate Route port",
    )
    args = parser.parse_args()
    if args.upgrade_from and not args.package_dir:
        parser.error("--upgrade-from also requires --package-dir")
    binaries = [BIN / "reign", Path(e2e.ROUTE)]
    if args.portal:
        binaries.append(BIN / "reign-portal")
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
        publisher, package = bundle(tmp, args.package_dir)
        if args.upgrade_from:
            old_publisher, older = bundle(tmp, args.upgrade_from)
            assert old_publisher == publisher, "Upgrade must use the same publisher"
        with disposable(tmp, publisher, args.portal) as (admin, csrf):
            if args.upgrade_from:
                install(admin, csrf, older)
            install(admin, csrf, package, upgrading=bool(args.upgrade_from))
            second_token = permissions(admin, csrf)
            if args.with_bridge:
                bridge.verify(admin, second_token, e2e.Inputs, library)
            if not args.service_only:
                session(admin, relay=False)
                session(admin, relay=True)
                session(admin, relay=False, handover=True)
                session(admin, relay=True, readonly=True)


if __name__ == "__main__":
    main()
