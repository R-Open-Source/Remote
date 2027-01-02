"""Drive the real local C bridge over Route. No real desktop capture or input."""

import ctypes
import json
import multiprocessing
import os
import sys
import time


class Bridge:
    def __init__(self, library, folder, platform):
        self.stopping = False
        lib = self.lib = ctypes.CDLL(str(library))
        lib.remote_start_at.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        lib.remote_start_at.restype = None
        lib.remote_command.argtypes = [ctypes.c_char_p]
        lib.remote_command.restype = None
        lib.remote_poll.argtypes = []
        lib.remote_poll.restype = ctypes.c_void_p
        lib.remote_free.argtypes = [ctypes.c_void_p]
        lib.remote_free.restype = None
        lib.remote_start_at(platform.encode(), os.fsencode(folder))

    def command(self, kind, **values):
        self.stopping = kind == "stop"
        self.lib.remote_command(json.dumps({"type": kind, **values}).encode())

    def wait(self, phase, ready=lambda _: True):
        end = time.monotonic() + 25
        while time.monotonic() < end:
            ptr = self.lib.remote_poll()
            if not ptr:
                time.sleep(0.01)
                continue
            try:
                event = json.loads(ctypes.string_at(ptr))
            finally:
                self.lib.remote_free(ptr)
            if event["type"] == phase and phase in {"capture", "frame"}:
                return event
            # A frame may already be queued when the local stop is requested.
            if (
                self.stopping
                and event["type"] in {"stopCapture", "frame"}
                and phase == "idle"
            ):
                continue
            assert event["type"] == "state", "Unexpected native event"
            assert not (
                {
                    "password",
                    "secret",
                    "access",
                    "refresh_token",
                    "ticket",
                    "offer",
                    "pin",
                }
                & event.keys()
            )
            if event["phase"] == phase and ready(event):
                return event
            if event["phase"] in {"idle", "offline"} and event.get("message"):
                raise AssertionError(
                    f"Unexpected state during {phase}: {event['message']}"
                )
        raise TimeoutError(f"Waiting for C interface state {phase}")

    def authorize(self, admin, application):
        state = self.wait("credentials")
        assert state["clientId"] == application
        assert {p["id"] for p in state["permissions"]} == {
            "profile",
            "offline_access",
            "remote:connect",
        }
        self.command(
            "authenticate",
            attempt=state["attempt"],
            username="admin",
            password=admin.password,
        )
        assert self.wait("idle")["user"] == "admin"


def _worker(pipe, library, folder, platform):
    # A separate native singleton, as in the iOS upload extension. Only a
    # private pipe carries these test messages. No callback or test TCP port.
    app = Bridge(library, folder, platform)
    lib = app.lib
    lib.remote_export_login.argtypes = []
    lib.remote_export_login.restype = ctypes.c_void_p
    lib.remote_import_login.argtypes = [ctypes.c_char_p]
    lib.remote_import_login.restype = None
    with pipe:
        while packet := pipe.recv():
            method, args = packet
            if method == "command":
                app.command(args[0], **args[1])
                pipe.send(None)
            elif method == "wait":
                pipe.send(app.wait(args))
            elif method == "export":
                ptr = lib.remote_export_login()
                if not ptr:
                    pipe.send(None)
                    continue
                try:
                    pipe.send(ctypes.string_at(ptr))
                finally:
                    lib.remote_free(ptr)
            elif method == "import":
                lib.remote_import_login(args)
                pipe.send(None)
            else:
                raise AssertionError("Unexpected test message")


class OtherProcess:
    def __init__(self, library, folder, platform):
        ctx = multiprocessing.get_context("spawn")
        self.pipe, child = ctx.Pipe()
        self.worker = ctx.Process(
            target=_worker, args=(child, library, folder, platform)
        )
        self.worker.start()
        child.close()

    def __enter__(self):
        return self

    def __exit__(self, *unused):
        if self.worker.is_alive():
            try:
                self.pipe.send(None)
            except (EOFError, BrokenPipeError):
                pass
        self.pipe.close()
        self.worker.join(5)
        if self.worker.is_alive():
            self.worker.terminate()
            self.worker.join(5)
        assert self.worker.exitcode == 0

    def call(self, method, args=None):
        self.pipe.send((method, args))
        if not self.pipe.poll(30):
            raise TimeoutError("Remote test process")
        return self.pipe.recv()

    def command(self, kind, **values):
        self.call("command", (kind, values))

    def wait(self, phase):
        return self.call("wait", phase)

    authorize = Bridge.authorize


def extension(library, folder, admin, uri):
    with OtherProcess(library, folder, "iOS") as app:
        assert app.wait("offline")["savedAddress"] == uri
        from devices import device, idle, login

        app.command("machine", name="配对的 iPad")
        app.command("login", issuer=uri)
        app.authorize(admin, "remote-mobile")
        idle(app)
        assert app.call("export") is None
        with OtherProcess(library, folder.parent / "caller", "Windows") as caller:
            login(caller, admin, "测试端")
            target = device(caller, "配对的 iPad", "online")
            caller.command("connectDevice", id=target)
            idle(app, lambda event: "incoming" in event)
            grant = app.call("export")
            assert set(json.loads(grant)) == {"server", "access", "until", "incoming"}
            assert "secret" not in grant.decode()
            with OtherProcess(library, folder, "iOS") as uploader:
                uploader.wait("offline")
                uploader.call("import", grant)
                assert uploader.wait("idle")["issuer"] == uri
                uploader.command("acceptCall")
                assert (
                    uploader.wait("verify")["fingerprint"]
                    == caller.wait("verify")["fingerprint"]
                )
                uploader.command("stop")
                uploader.wait("idle")
                caller.wait("idle")
            caller.command("logout")
            caller.wait("offline")
        app.command("logout")
        assert not app.wait("offline")["message"]
    print(
        "PASS  paired ID survives process restart, iOS extension only receives short-lived access",
        flush=True,
    )


def verify(admin, other_token, tmp, library):
    folder = tmp / "client"
    app = Bridge(library, folder, "macOS" if sys.platform == "darwin" else "Android")
    client = "remote-desktop" if sys.platform == "darwin" else "remote-mobile"
    command, wait = app.command, app.wait
    wait("offline")
    command("connectDevice", id="0" * 64)
    assert wait("offline")["message"]
    command("login", issuer=admin.origin)
    assert wait("offline")["message"]
    command("login", issuer=admin.route_uri)
    first = wait("trust")
    assert first["serverPin"] == admin.pin
    command("trust", attempt=first["attempt"], pin="0" * 64)
    assert wait("offline")["message"]
    assert not (folder / "trust.json").exists()
    command("login", issuer=admin.route_uri)
    state = wait("trust")
    assert state["attempt"] != first["attempt"]
    command("trust", attempt=state["attempt"], pin=admin.pin)
    consent = wait("credentials")
    command("stop")
    wait("offline")
    command("login", issuer=admin.route_uri)
    new = wait("credentials")
    assert new["attempt"] != consent["attempt"]
    command(
        "authenticate", attempt=consent["attempt"], username="admin", password="invalid"
    )
    assert wait("credentials")["message"]
    command(
        "authenticate",
        attempt=new["attempt"],
        username="admin",
        password=admin.password,
    )
    assert wait("idle")["user"] == "admin"
    command("ready")
    assert "code" not in wait("idle", lambda event: event.get("directory") == "ready")
    admin.route(
        ("remote", "session.attach"),
        {"role": "viewer", "code": "01234567"},
        422,
        other_token,
        bidi=True,
    )
    admin.route(
        ("remote", "session.attach"), {"target": "0" * 64}, status=401, bidi=True
    )
    command("logout")
    assert wait("offline")["message"] == ""
    command("connectDevice", id="0" * 64)
    assert wait("offline")["message"]
    print(
        "PASS  native Route pin, consent cancellation, stale approval rejected, account isolation, logout",
        flush=True,
    )

    def settings():
        data = (folder / "trust.json").read_text()
        for sensitive in [admin.password, "access_token", "refresh_token", "01234567"]:
            assert sensitive not in data
        return json.loads(data)

    for offline in (True, False):
        command("deviceKey")
        public = wait("offline")["devicePublic"]
        assert len(public) == 43
        flags = ["--offline", "--address", admin.route_uri] if offline else []
        result = admin.cli("route-invite", "--device-public", public, *flags)
        offer = result.stdout
        pairing = json.loads(offer)
        assert pairing["format"] == (1 if offline else 2)
        pin = next(
            v.split()[-1]
            for v in result.stderr.splitlines()
            if v.startswith("Pairing SHA-256 ")
        )
        command("login", offer=offer, pin=admin.pin)
        assert wait("offline")["message"] and settings()["device"]["binding"] is None
        command("login", offer=offer, pin=pin)
        app.authorize(admin, client)
        command("logout")
        saved = wait("offline")
        assert not saved["message"]
        uri = "route://id/" + pairing["id"]
        assert saved["boundId"] == uri and saved["savedAddress"] == uri
        assert (folder / "trust.json").stat().st_mode & 0o077 == 0
        before = settings()["device"]["binding"]["mark"]
        if not offline:
            admin.cli(
                "route-directory", "publish", "--address", admin.route_uri, "--refresh"
            )
        command("login", issuer=uri)
        app.authorize(admin, client)
        command("logout")
        assert wait("offline")["message"] == ""
        current = settings()["device"]["binding"]["mark"]
        if offline:
            assert current == before
        else:
            assert current["version"] > before["version"]
            extension(library, folder, admin, uri)
            admin.cli("route-directory", "revoke", "--device-public", public)
            command("login", issuer=uri)
            assert (
                wait("offline")["message"]
                and settings()["device"]["binding"]["mark"] == current
            )
        command("forget", confirm=True)
        assert wait("offline")["devicePublic"] == ""
        assert settings()["device"] is None
    print(
        "PASS  device-bound offline and online ID, independent pin, version checkpoint, revocation without fallback",
        flush=True,
    )
