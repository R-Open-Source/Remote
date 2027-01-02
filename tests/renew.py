"""Keep a live pair past the first access-token lifetime, without changing clocks."""

import base64
import ctypes
import os
import sys
import tempfile
import time
from pathlib import Path

import reign
from bridge import Bridge, OtherProcess
from devices import device


def run(tmp, admin, lab):
    library = Path(
        os.environ.get(
            "REMOTE_TEST_LIB",
            reign.ROOT
            / "target/debug"
            / (
                "libremote_core.dylib"
                if sys.platform == "darwin"
                else "libremote_core.so"
            ),
        )
    )
    host = Bridge(library, tmp / "host", "Android")
    with OtherProcess(library, tmp / "viewer", "macOS") as viewer:
        exercise(host, viewer, admin, lab)


def exercise(host, viewer, admin, lab):
    for app, client in [(host, "remote-mobile"), (viewer, "remote-desktop")]:
        app.wait("offline")
        app.command("machine", name=client)
        app.command("login", issuer=admin.route_uri)
        pin = app.wait("trust")
        assert pin["serverPin"] == admin.pin
        app.command("trust", attempt=pin["attempt"], pin=admin.pin)
        app.authorize(admin, client)
    assert lab.query("SELECT count(*) FROM grants") == "2"
    before = lab.query("SELECT min(access_expires) FROM grants")
    target = device(viewer, "remote-mobile", "online")
    viewer.command("connectDevice", id=target, viewOnly=True)
    assert host.wait("verify")["fingerprint"] == viewer.wait("verify")["fingerprint"]
    host.command("approve", control=False, rift=False)
    viewer.command("approve")
    host.wait("capture")
    active = host.wait("live")
    assert active["path"] == viewer.wait("live")["path"]
    print(
        f"Live {active['path']}, checking every 15 seconds through real Route reauthentication",
        flush=True,
    )
    start = time.monotonic()
    host.lib.remote_frame.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
    host.lib.remote_frame.restype = None
    while True:
        age = int(time.monotonic() - start)
        frame = b"\xff\xd8" + str(age).encode() + b"\xff\xd9"
        host.lib.remote_frame(frame, len(frame))
        assert base64.b64decode(viewer.wait("frame")["jpeg"]) == frame
        if age >= 915:
            break
        time.sleep(15)
    assert int(lab.query("SELECT min(access_expires) FROM grants")) > int(before)
    assert lab.query("SELECT count(*) FROM refresh_tokens WHERE used") == "2"
    assert lab.query("SELECT count(*) FROM grants") == "2"
    for app in (host, viewer):
        app.command("stop")
        app.wait("idle")
        app.command("logout")
        assert not app.wait("offline")["message"]
    assert lab.query("SELECT count(*) FROM grants") == "0"
    print(
        "PASS  both live grants rotated exactly once, frames after original expiry, both logouts revoked",
        flush=True,
    )


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require assertions")
    with tempfile.TemporaryDirectory(prefix="remote-renewal-") as root:
        tmp = Path(root)
        publisher, package = reign.bundle(tmp, None)
        with reign.disposable(tmp, publisher) as (admin, csrf, lab, _):
            reign.install(admin, csrf, package)
            run(tmp, admin, lab)
