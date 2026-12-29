"""Drive the local C interface through OAuth without opening a browser or sharing a screen."""

import ctypes
import http.client
import json
import sys
import time
from urllib.parse import parse_qs, urlsplit


def verify(admin, other_token, inputs, library):
    lib = ctypes.CDLL(str(library))
    lib.remote_start.argtypes = [ctypes.c_char_p]
    lib.remote_start.restype = None
    lib.remote_command.argtypes = [ctypes.c_char_p]
    lib.remote_command.restype = None
    lib.remote_poll.argtypes = []
    lib.remote_poll.restype = ctypes.c_void_p
    lib.remote_free.argtypes = [ctypes.c_void_p]
    lib.remote_free.restype = None
    lib.remote_start(b"macOS" if sys.platform == "darwin" else b"Android")

    def command(kind, **values):
        lib.remote_command(json.dumps({"type": kind, **values}).encode())

    def wait(phase, ready=lambda _: True):
        end = time.monotonic() + 12
        while time.monotonic() < end:
            ptr = lib.remote_poll()
            if not ptr:
                time.sleep(0.01)
                continue
            try:
                event = json.loads(ctypes.string_at(ptr))
            finally:
                lib.remote_free(ptr)
            assert event["type"] not in {"capture", "frame", "input"}
            if event["type"] == "openUrl":
                assert phase == "openUrl", "Unexpected repeat authorization"
            if event.get("phase", event["type"]) == phase and ready(event):
                return event
            if event.get("phase") in {"idle", "offline"} and event.get("message"):
                raise AssertionError(
                    f"Unexpected state during {phase}: {event['message']}"
                )
        raise TimeoutError(f"Waiting for C interface event {phase}")

    def authorize(decision):
        command("login", issuer=admin.origin)
        url = wait("openUrl")["url"]
        assert url.startswith(admin.origin + "/oauth/authorize?")
        query = parse_qs(urlsplit(url).query)
        assert query["code_challenge_method"] == ["S256"]
        expected = "remote-desktop" if sys.platform == "darwin" else "remote-mobile"
        assert query["client_id"] == [expected]
        assert set(query["scope"][0].split()) == {"profile", "offline_access", "remote:connect"}
        form = inputs(admin.call(url[len(admin.origin) :])).values
        callback = admin.call("/oauth/authorize", {**form, "decision": decision}, 303)
        assert callback.startswith(query["redirect_uri"][0] + "?")
        target = urlsplit(callback)
        assert target.scheme == "http" and target.hostname == "127.0.0.1"
        assert target.path == "/auth/callback"
        # Wrong state must not consume the listener. Never forward Reign session cookies.
        for params, expected_status in (("state=wrong&code=invalid", 400), (target.query, 200)):
            conn = http.client.HTTPConnection(target.hostname, target.port, timeout=10)
            try:
                conn.request("GET", target.path + "?" + params)
                res = conn.getresponse()
                assert res.status == expected_status
                res.read()
            finally:
                conn.close()

    command("ready")
    wait("offline")
    command("host")
    assert wait("offline")["message"]
    authorize("deny")
    assert wait("offline")["message"]
    command("join", code="01234567")
    assert wait("offline")["message"]
    authorize("allow")
    assert wait("idle")["user"] == "admin"
    command("host")
    code = wait("waiting", lambda e: bool(e.get("code")))["code"]
    assert len(code) == 8 and code.isdigit()
    # A real room code cannot be redeemed in a different personal space.
    admin.route(
        ("remote", "session.attach"),
        {"role": "viewer", "code": code},
        404,
        other_token,
        bidi=True,
    )
    # A valid room code by itself never grants access.
    admin.route(
        ("remote", "session.attach"),
        {"role": "viewer", "code": code},
        status=401,
        bidi=True,
    )
    command("stop")
    wait("idle")
    # Ending a session keeps this OAuth grant, with no second browser prompt.
    command("host")
    wait("waiting", lambda e: bool(e.get("code")))
    command("stop")
    wait("idle")
    command("logout")
    assert wait("offline")["message"] == ""
    command("join", code=code)
    assert wait("offline")["message"]
    print(
        "PASS  OAuth required, denial, PKCE state, account isolation, new room without re-login, logout",
        flush=True,
    )
