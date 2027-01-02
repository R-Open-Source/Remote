"""End-to-end device list and consent tests with isolated native processes."""

import argparse
import base64
import ctypes
import json
import secrets
import sys
import tempfile
import time
from pathlib import Path

import reign
from bridge import Bridge, OtherProcess


def idle(app, check=lambda _: True, *, mode="ready"):
    # Snapshots are coalesced; there need not be a separate loading event.
    deadline = time.monotonic() + 18
    while time.monotonic() < deadline:
        app.command("ready")
        event = app.wait("idle")
        assert not {"key", "access", "request", "seed", "grant"} & event.keys()
        if event.get("directory") == mode and check(event):
            return event
        time.sleep(0.1)
    raise TimeoutError(f"Missing {mode} device snapshot")


def device(app, label, status):
    def match(row):
        return row["name"] == label and row["status"] == status

    state = idle(app, lambda s: any(map(match, s["devices"])))
    (row,) = [d for d in state["devices"] if match(d)]
    assert set(row) == {"name", "status", "id", "lastLogin", "platform"}
    return row["id"]


def login(app, admin, name, *, known=False, user="admin", password=None):
    app.command("ready")
    app.wait("offline")
    app.command("machine", name=name)
    app.command("login", issuer=admin.route_uri)
    if not known:
        request = app.wait("trust")
        assert request["serverPin"] == admin.pin
        app.command("trust", attempt=request["attempt"], pin=admin.pin)
    first = app.wait("credentials")
    app.command(
        "authenticate",
        attempt=first["attempt"],
        username=user,
        password=password or admin.password,
    )
    assert app.wait("idle")["user"] == user


def ready_to_share(host, viewer):
    a = host.wait("verify")
    b = viewer.wait("verify")
    assert a["fingerprint"] == b["fingerprint"] and a["fingerprint"]
    assert a["role"] == "host" and b["role"] == "viewer"
    assert a["peerName"] == "工作电脑" and "code" not in a and "code" not in b
    return a, b


def verify(tmp, admin, csrf, lib, legacy):
    host = Bridge(lib, tmp / "mobile", "Android")
    login(host, admin, "测试手机")
    if legacy:
        assert not idle(host, mode="legacy")["devices"]
        host.command("host")
        host.command("join", code="00001111")
        assert "code" not in idle(host, mode="legacy")
        host.command("logout")
        host.wait("offline")
        print("PASS previous service detected, no temporary code fallback", flush=True)
        return
    assert not idle(host)["devices"]
    with OtherProcess(lib, tmp / "view", "Windows") as viewer:
        login(viewer, admin, "工作电脑")
        ident = device(viewer, "测试手机", "online")
        device(host, "工作电脑", "online")
        host.command("renameDevice", name="客厅平板")
        assert device(viewer, "客厅平板", "online") == ident
        password = secrets.token_urlsafe(24)
        admin.call(
            "/admin/users",
            {
                "username": "guest",
                "display_name": "Guest",
                "role": "member",
                "password": password,
                "csrf": csrf,
            },
            303,
        )
        with OtherProcess(lib, tmp / "guest", "Windows") as guest:
            login(guest, admin, "同一服务器其他账号", user="guest", password=password)
            assert not idle(guest)["devices"]
            guest.command("connectDevice", id=ident)
            assert guest.wait("idle")["message"]
            guest.command("logout")
            guest.wait("offline")
        print(
            "PASS same-account presence and rename, isolated second account on the same Reign",
            flush=True,
        )
        with OtherProcess(lib, tmp / "ipad", "iOS") as ios:
            login(ios, admin, "iPad")
            tablet = device(viewer, "iPad", "online")
            viewer.command("connectDevice", id=ident)
            a, b = ready_to_share(host, viewer)
            assert a["control"] and b["peerName"] == "客厅平板"
            device(ios, "客厅平板", "busy")
            device(ios, "工作电脑", "busy")
            host.command("stop")
            host.wait("idle")
            viewer.wait("idle")
            device(viewer, "客厅平板", "online")
            print(
                "PASS incoming request shows the caller, busy state, local refusal and retry",
                flush=True,
            )
            for readonly in [True, False]:
                viewer.command("connectDevice", id=ident, viewOnly=readonly)
                a, b = ready_to_share(host, viewer)
                assert a["control"] == b["control"] == (not readonly)
                viewer.command("approve")
                # No capture should start with only the viewer's approval.
                time.sleep(0.15)
                assert host.lib.remote_poll() is None
                host.command("approve", control=True, rift=True)
                assert host.wait("capture")["control"] == (not readonly)
                a = host.wait("live")
                b = viewer.wait("live")
                assert a["control"] == b["control"] == (not readonly)
                assert a["path"] == b["path"] and not b["rift"]
                frame = b"\xff\xd8synthetic\xff\xd9"
                host.lib.remote_frame.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
                host.lib.remote_frame.restype = None
                host.lib.remote_frame(frame, len(frame))
                assert base64.b64decode(viewer.wait("frame")["jpeg"]) == frame
                host.command("stop")
                host.wait("idle")
                viewer.wait("idle")
                device(viewer, "客厅平板", "online")
                print(
                    "PASS code-free",
                    a["path"],
                    "screen frame, view only =",
                    readonly,
                    flush=True,
                )

            viewer.command("connectDevice", id=tablet)
            call = idle(ios, lambda s: "incoming" in s)
            assert (
                call["incoming"]["name"] == "工作电脑"
                and "request" not in call["incoming"]
            )
            transfer = ios.call("export")
            assert (
                "incoming" in json.loads(transfer)
                and "refresh" not in transfer.decode()
            )
            with OtherProcess(lib, tmp / "ipad", "iOS") as upload:
                upload.wait("offline")
                upload.call("import", transfer)
                upload.wait("idle")
                upload.command("acceptCall")
                a, b = ready_to_share(upload, viewer)
                assert not a["control"] and not b["control"]
                upload.command("approve", control=True, rift=True)
                viewer.command("approve")
                assert not upload.wait("capture")["control"]
                assert not viewer.wait("live")["control"]
                upload.command("stop")
                upload.wait("idle")
                viewer.wait("idle")
            ios.command("logout")
            ios.wait("offline")
            device(viewer, "iPad", "offline")
            print(
                "PASS iOS app to independent upload process under same grant, view only, offline on logout",
                flush=True,
            )
        host.command("logout")
        host.wait("offline")
        assert device(viewer, "客厅平板", "offline") == ident
        login(host, admin, "测试手机", known=True)
        assert device(viewer, "客厅平板", "online") == ident
        viewer.command("logout")
        viewer.wait("offline")
    host.command("logout")
    host.wait("offline")
    print("PASS re-login reuses the same device, no duplicate entries", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package-dir", type=Path)
    parser.add_argument("--legacy", action="store_true")
    args = parser.parse_args()
    assert __debug__
    library = reign.ROOT / (
        "target/debug/libremote_core.dylib"
        if sys.platform == "darwin"
        else "target/debug/libremote_core.so"
    )
    with tempfile.TemporaryDirectory(prefix="remote-devices-") as scratch:
        tmp = Path(scratch)
        publisher, package = reign.bundle(tmp, args.package_dir)
        with reign.disposable(tmp, publisher, private=True) as (admin, csrf, lab, _):
            reign.install(admin, csrf, package)
            verify(tmp, admin, csrf, library, args.legacy)
            assert lab.query("SELECT COUNT(*) FROM grants") == "0"
