"""Verify both formats emitted by a real Reign host through the native bridge."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import reign
from bridge import Bridge, OtherProcess


def run(folder, admin, library):
    app = Bridge(library, folder, "Android")
    app.wait("offline")
    command, wait = app.command, app.wait
    record = folder / "trust.json"

    def inspect(link, kind):
        command("link", value=link)
        view = wait("review")
        assert view["linkKind"] == kind
        assert len(view["serverPin"]) == 64 and link not in json.dumps(view)
        assert "permissions" not in view and "route://enc/" not in json.dumps(view)
        return view

    def confirm(link, kind):
        view = inspect(link, kind)
        command("confirmLink", attempt=view["attempt"])
        return view

    def refuse(link, kind):
        old = record.read_bytes() if record.exists() else None
        confirm(link, kind)
        assert wait("offline")["message"]
        assert old == (record.read_bytes() if record.exists() else None)

    def login():
        app.authorize(admin, "remote-mobile")
        command("logout")
        state = wait("offline")
        assert not state["message"]
        return state["savedAddress"]

    decoder = folder.parent / "read-link"
    if sys.platform == "darwin":
        subprocess.run(
            [
                "swiftc",
                reign.ROOT / "apps/ios/App/LinkImage.swift",
                reign.ROOT / "apps/ios/Tests/ReadLink.swift",
                "-o",
                decoder,
            ],
            check=True,
        )

    def issue_link(*args, use_image=False):
        if not use_image or not decoder.exists():
            return admin.cli(*args, "--format", "link").stdout.strip()
        png = folder.parent / "code.png"
        png.write_bytes(admin.cli(*args, "--format", "png", text=False).stdout)
        return subprocess.check_output([decoder, png], text=True, timeout=30)

    address = ("route-info", "--address", admin.route_uri)
    direct = issue_link(*address)
    assert direct == f"{admin.route_uri}#sha256={admin.pin}"
    if decoder.exists():
        assert direct == issue_link(*address, use_image=True)
    for bad in [
        admin.route_uri,
        direct + "#foo",
        direct + "#sha256=" + admin.pin,
        admin.route_uri + "?q=secret#sha256=" + admin.pin,
    ]:
        command("link", value=bad)
        assert wait("offline")["message"]
    view = inspect(direct, "direct")
    assert view["issuer"] == admin.route_uri
    command("stop")
    wait("offline")
    assert not record.exists()
    wrong = admin.route_uri + "#sha256=" + "0" * 64
    refuse(wrong, "direct")
    confirm(direct, "direct")
    assert login() == admin.route_uri
    refuse(wrong, "direct")
    print(
        "PASS  server link preview, cancelled import, invalid fragments and root replacement rejected",
        flush=True,
    )

    def issue(public, use_image=False):
        return issue_link(
            "route-invite",
            "--offline",
            "--device-public",
            public,
            "--address",
            admin.route_uri,
            use_image=use_image,
        )

    with OtherProcess(library, folder.parent / "second-device", "Android") as other:
        other.wait("offline")
        other.command("deviceKey")
        wrong = issue(other.wait("offline")["devicePublic"])
    refuse(wrong, "device")
    command("deviceKey")
    public = wait("offline")["devicePublic"]
    refuse(wrong, "device")
    first = issue(public)
    assert len(first) > 512 and admin.route_uri not in first
    view = confirm(first, "device")
    uri = login()
    assert uri == view["issuer"] and uri.startswith("route://id/")
    second = issue(public, use_image=True)
    confirm(second, "device")
    assert login() == uri
    refuse(first, "device")
    if decoder.exists():
        print("PASS  iOS image decoder accepted both Reign PNG formats", flush=True)
    binding = json.loads(record.read_text())["device"]["binding"]
    assert json.loads(binding["offer"])["format"] == 1
    assert binding["pin"] == view["serverPin"] and binding["mark"]["version"] > 0
    command("login", issuer=uri)
    assert login() == uri
    print(
        "PASS  encrypted QR, wrong device, rollback, durable pairing file and permanent ID",
        flush=True,
    )

    command("forget", confirm=True)
    wait("offline")
    command("deviceKey")
    public = wait("offline")["devicePublic"]
    online = admin.cli("route-invite", "--device-public", public)
    pin = next(
        v.split()[-1]
        for v in online.stderr.splitlines()
        if v.startswith("Pairing SHA-256 ")
    )
    command("login", offer=online.stdout, pin=pin)
    assert login() == uri
    refuse(issue(public), "device")
    command("login", issuer=uri)
    assert login() == uri
    print("PASS  an offline device link cannot replace an online directory", flush=True)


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
    with tempfile.TemporaryDirectory(prefix="remote-links-") as folder:
        tmp = Path(folder)
        pub, pkg = reign.bundle(tmp, args.package_dir)
        with reign.disposable(tmp, pub) as (admin, csrf, lab, _):
            reign.install(admin, csrf, pkg)
            run(tmp / "mobile", admin, lib)
