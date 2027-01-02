"""Test the Reign discovery handshake against an isolated loopback listener."""

import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import reign
from bridge import Bridge


def verify(tmp, packaged):
    key, package = reign.bundle(tmp, packaged)
    with reign.disposable(tmp, key) as (admin, csrf, lab, _):
        reign.install(admin, csrf, package)
        port = admin.route_uri.removeprefix("route://127.0.0.1:")
        assert port.isdecimal()
        assert lab.query("SELECT count(*) FROM grants") == "0"
        subprocess.run(
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "remote-link",
                "lan::tests::real_local_reign_is_discoverable_without_login",
                "--",
                "--ignored",
                "--exact",
            ],
            cwd=reign.ROOT,
            env={**os.environ, "REMOTE_TEST_REIGN_PORT": port},
            check=True,
            timeout=300,
        )
        assert lab.query("SELECT count(*) FROM grants") == "0"
        library = (
            reign.ROOT
            / "target/debug"
            / (
                "libremote_core.dylib"
                if sys.platform == "darwin"
                else "libremote_core.so"
            )
        )
        folder = tmp / "discovery-client"
        app = Bridge(library, folder, "Android")
        assert not app.wait("offline")["savedAddress"]
        # A web view cannot supply addresses, ports or subnets to discovery.
        app.command("discoverLan", request=1, addresses=[admin.route_uri])
        app.command("login", issuer=admin.route_uri)
        first = app.wait("trust")
        assert first["serverPin"] == admin.pin and not (folder / "trust.json").exists()
        app.command("discoverLan", request=2)
        app.command("trust", attempt=first["attempt"], pin="0" * 64)
        assert app.wait("offline")["message"]
        assert lab.query("SELECT count(*) FROM grants") == "0"
        app.command("login", issuer=admin.route_uri)
        second = app.wait("trust")
        app.command("trust", attempt=second["attempt"], pin=admin.pin)
        app.authorize(admin, "remote-mobile")
        app.command("logout")
        assert app.wait("offline")["savedAddress"] == admin.route_uri
        assert lab.query("SELECT count(*) FROM grants") == "0"
        print(
            "PASS  Reign discovered on loopback, no auto-trust, wrong pin rejected, verified login and logout"
        )


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package-dir", type=Path)
    with tempfile.TemporaryDirectory(prefix="remote-discovery-") as folder:
        verify(Path(folder), parser.parse_args().package_dir)
