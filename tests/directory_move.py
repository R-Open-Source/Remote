"""Move a disposable Route endpoint while the signed-in Remote client stays up."""

import argparse
import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
from pathlib import Path

import reign
from bridge import Bridge, OtherProcess


def run(tmp, lab, library, packaged):
    key, package = reign.bundle(tmp, packaged)
    control, first, second, directory = reign.ports(4)
    origin = f"http://localhost:{control}"
    (tmp / "plugins").mkdir()
    reign.configure_host(tmp, reign.REIGN, control)
    env = {k: v for k, v in lab.process_env.items() if not k.startswith("ROUTE_")}
    env.update(
        REIGN_GITHUB_CATALOG="0",
        REIGN_DATABASE_URL=lab.url(),
        REIGN_BIND=f"127.0.0.1:{control}",
        REIGN_PUBLISHERS=key,
        REIGN_SERVICE_BIND="127.0.0.1:0",
        REIGN_DIRECTORY_BIND=f"127.0.0.1:{directory}",
        REIGN_ROUTE_DIRECTORY=f"route://127.0.0.1:{directory}",
    )
    binary = reign.BIN / "reign"

    def cli(*args, data=None):
        return subprocess.run(
            [binary, *args],
            cwd=tmp,
            env=env,
            check=True,
            capture_output=True,
            input=data,
            text=True,
            timeout=45,
        )

    def serve(port):
        env.update(
            REIGN_ROUTE_BIND=f"127.0.0.1:{port}",
            REIGN_ROUTE_PUBLIC=f"route://127.0.0.1:{port}",
        )
        return reign.running(tmp, binary, env)

    admin = reign.e2e.Browser(origin)
    admin.password = secrets.token_urlsafe(24)
    cli("init", data=admin.password + "\n")
    folder = tmp / "client"
    app = Bridge(library, folder, "Android")
    app.wait("offline")
    app.command("deviceKey")
    public = app.wait("offline")["devicePublic"]

    def version():
        record = json.loads((folder / "trust.json").read_text())
        for port in [first, second]:
            assert f"127.0.0.1:{port}" not in json.dumps(record)
        return record["device"]["binding"]["mark"]["version"]

    with serve(first):
        csrf = admin.login("admin", admin.password)
        reign.install(admin, csrf, package)
        issued = cli("route-invite", "--device-public", public)
        uri = "route://id/" + json.loads(issued.stdout)["id"]
        pin = next(
            row.split()[-1]
            for row in issued.stderr.splitlines()
            if row.startswith("Pairing SHA-256 ")
        )
        app.command("login", offer=issued.stdout, pin=pin)
        app.authorize(admin, "remote-mobile")
        old = version()

    with serve(second):
        with socket.socket() as check:
            assert check.connect_ex(("127.0.0.1", first)) != 0
        assert cli("route-info").stdout.splitlines()[0] == env["REIGN_ROUTE_PUBLIC"]
        admin.cookies.clear()
        admin.login("admin", admin.password)
        reign.wait_for(admin, lambda page: "运行中" in page)
        # No new login command, file import, or direct address is given to Remote.
        app.command("refreshDevices")
        listing = app.wait(
            "idle", lambda e: e.get("directory") == "ready" and version() > old
        )
        assert listing["issuer"] == uri and not listing["devices"]
        assert version() > old
        app.command("logout")
        assert not app.wait("offline")["message"]
        with OtherProcess(library, folder, "Android") as reopened:
            assert reopened.wait("offline")["savedAddress"] == uri
            reopened.command("login", issuer=uri)
            reopened.authorize(admin, "remote-mobile")
            reopened.command("logout")
            assert not reopened.wait("offline")["message"]
        print(
            "PASS  Remote reconnected via the original permanent ID with the old port down, also after client restart",
            flush=True,
        )


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package-dir", type=Path)
    args = parser.parse_args()
    suffix = "dylib" if sys.platform == "darwin" else "so"
    lib = Path(
        os.environ.get(
            "REMOTE_TEST_LIB", reign.ROOT / f"target/debug/libremote_core.{suffix}"
        )
    )
    with (
        tempfile.TemporaryDirectory(prefix="remote-directory-") as work,
        reign.pg.Lab() as cluster,
    ):
        run(Path(work), cluster, lib, args.package_dir)
