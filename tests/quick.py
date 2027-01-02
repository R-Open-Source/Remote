"""Exercise Remote's desktop publisher on a temporary Reign and user profile."""

import argparse
import json
import os
import select
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from unittest.mock import patch

import devices
import reign
from bridge import Bridge, OtherProcess


def login(app, admin, opt_in, known=False):
    app.command("ready")
    app.wait("offline")
    app.command("login", issuer=admin.route_uri)
    if not known:
        trust = app.wait("trust")
        assert trust["serverPin"] == admin.pin
        app.command("trust", attempt=trust["attempt"], pin=admin.pin)
    consent = app.wait("credentials")
    assert consent["acceptsQuick"] and consent["clientId"] == "remote-desktop"
    app.command(
        "authenticate",
        username="admin",
        password=admin.password,
        attempt=consent["attempt"],
        allowQuick=opt_in,
    )
    app.wait("idle")


def quick(app, mode, prompt=False):
    def matches(event):
        info = event["quickLogin"]
        assert "request_id" not in str(info) and "offer_id" not in str(info)
        return info["mode"] == mode and bool(info.get("request")) == prompt

    return devices.idle(app, matches)["quickLogin"]


def interact(app, admin, lab, base, mode):
    receiver = os.environ.get(
        "REMOTE_TEST_RIFT_RECEIVER",
        str(reign.ROOT / "target/debug/examples/quick_receiver"),
    )
    with subprocess.Popen(
        [receiver], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as proc:
        try:
            proc.stdin.write(
                json.dumps(
                    {
                        "server": admin.route_uri + "#sha256=" + admin.pin,
                        "root": str(base),
                        "expected": mode,
                    }
                )
                + "\n"
            )
            proc.stdin.flush()
            assert select.select([proc.stdout], [], [], 20)[0], "No receiver prompt"
            number = proc.stdout.readline().strip()
            assert len(number) == 6 and number.isdigit()
            view = quick(app, "on", True)["request"]
            assert view["digits"] == number and view["username"] == "admin"
            assert view["clientId"] == "rift-desktop" and view["expires"] > int(
                time.time()
            )
            assert {p["id"] for p in view["permissions"]} == {
                "profile",
                "offline_access",
            }
            assert (
                lab.query("SELECT COUNT(*) FROM grants WHERE client_id='rift-desktop'")
                == "0"
            )
            if mode != "cancel":
                app.command(
                    "quickDecide", nonce=view["nonce"], approve=mode == "approve"
                )
                quick(app, "on")
            proc.stdin.write("continue\n")
            proc.stdin.flush()
            assert proc.wait(timeout=25) == 0
            assert quick(app, "on").get("request") is None
            assert (
                lab.query(
                    "SELECT COUNT(*) FROM grants WHERE client_id='remote-desktop'"
                )
                == "1"
            )
            assert (
                lab.query("SELECT COUNT(*) FROM grants WHERE client_id='rift-desktop'")
                == "0"
            )
            print(
                "PASS same code and scopes on both clients, independent grants:",
                mode,
                flush=True,
            )
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


def exercise(tmp, admin, lab):
    lib = Path(
        os.environ.get(
            "REMOTE_TEST_LIB",
            str(
                reign.ROOT
                / "target/debug"
                / (
                    "libremote_core.dylib"
                    if sys.platform == "darwin"
                    else "libremote_core.so"
                )
            ),
        )
    )
    app = Bridge(lib, tmp / "remote-profile", "macOS")
    base = Path(os.environ["XDG_DATA_HOME"])
    record = base / "ROpenSource/Reign/quick-login/v1/remote-desktop.json"
    login(app, admin, False)
    quick(app, "off")
    assert not record.parent.exists()
    app.command("quickLogin", enabled=True)
    quick(app, "password")
    assert not record.exists()
    app.command("quickLogin", enabled=True, password="invalid-fixture-password")
    assert quick(app, "off")["message"]
    assert not record.exists()
    app.command("quickLogin", enabled=True)
    quick(app, "password")
    app.command("quickLogin", enabled=True, password=admin.password)
    quick(app, "on")
    assert stat.S_IMODE(record.stat().st_mode) == 0o600
    assert stat.S_IMODE(record.parent.stat().st_mode) == 0o700

    def hint():
        doc = json.loads(record.read_bytes())
        assert set(doc) == {"version", "client_id", "offers"}
        assert doc["version"] == 1 and doc["client_id"] == "remote-desktop"
        (row,) = doc["offers"]
        assert set(row) == {"offer_id", "trusted_root", "username", "expires_at"}
        assert row["trusted_root"] == admin.pin and row["username"] == "admin"
        return row

    first = hint()
    assert first["expires_at"] > time.time()
    assert "已发布" in admin.call("/")
    print(
        "PASS explicit password opt-in, no endpoint or token in per-user hint",
        flush=True,
    )
    for mode in ["cancel", "deny", "approve"]:
        interact(app, admin, lab, base, mode)
    if os.environ.get("REMOTE_QUICK_RENEW") == "1":
        end = time.monotonic() + 81
        while time.monotonic() < end and hint()["expires_at"] == first["expires_at"]:
            time.sleep(1)
        assert hint()["expires_at"] > first["expires_at"]
        print("PASS offer renewed under the original grant", flush=True)
    if os.environ.get("REMOTE_QUICK_ROTATE") == "1":
        before = int(lab.query("SELECT min(access_expires) FROM grants"))
        while time.time() < before + 10:
            assert hint()["expires_at"] > time.time()
            time.sleep(5)
        assert int(lab.query("SELECT min(access_expires) FROM grants")) > before
        interact(app, admin, lab, base, "approve")
        print("PASS both authenticated channels survived token rotation", flush=True)
    with OtherProcess(lib, tmp / "phone", "Android") as phone:
        devices.login(phone, admin, "temporary-phone")
        target = devices.device(app, "temporary-phone", "online")
        app.command("connectDevice", id=target, viewOnly=True)
        assert app.wait("verify")["fingerprint"] == phone.wait("verify")["fingerprint"]
        assert not record.exists()
        app.command("stop")
        app.wait("idle")
        phone.wait("idle")
        quick(app, "on")
        assert record.is_file()
        phone.command("logout")
        phone.wait("offline")
    print("PASS no local login prompt during a Remote call", flush=True)
    app.command("quickLogin", enabled=False)
    quick(app, "off")
    assert not record.exists()
    assert lab.query("SELECT count(*) FROM grants WHERE quick_epoch IS NOT NULL") == "0"
    app.command("logout")
    app.wait("offline")
    login(app, admin, True, known=True)
    quick(app, "on")
    assert hint()["offer_id"] != first["offer_id"]
    app.command("logout")
    app.wait("offline")
    assert not record.exists()
    assert lab.query("SELECT count(*) FROM grants") == "0"
    print(
        "PASS disable, explicit opt-in at native login, withdrawal and logout",
        flush=True,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package-dir", type=Path)
    args = parser.parse_args()
    original = reign.configure_host

    def configure(folder, checkout, port):
        original(folder, checkout, port)
        # Only this isolated test fixture registers a login-only target.
        with (folder / "reign.toml").open("a") as config:
            config.write(
                '\n[[clients]]\nid="rift-desktop"\nname="Rift"\nscopes=["profile","offline_access"]\nnative_login=true\n'
            )

    with tempfile.TemporaryDirectory(prefix="remote-grants-") as tmp:
        tmp = Path(tmp).resolve()
        key, package = reign.bundle(tmp, args.package_dir)
        home = tmp / "home"
        base = home / (
            "Library/Application Support"
            if sys.platform == "darwin"
            else ".local/share"
        )
        base.mkdir(parents=True)
        with (
            patch.object(reign, "configure_host", configure),
            reign.disposable(tmp, key, private=True) as (admin, csrf, lab, _),
        ):
            reign.install(admin, csrf, package)
            with patch.dict(
                os.environ, {"HOME": str(home), "XDG_DATA_HOME": str(base)}
            ):
                exercise(tmp, admin, lab)


if __name__ == "__main__":
    if not __debug__ or sys.platform not in {"darwin", "linux"}:
        raise SystemExit("Use an assertion-enabled macOS or Linux integration host")
    main()
