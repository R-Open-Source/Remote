#!/usr/bin/env python3
"""Check release assets against this checkout and a trusted Reign public key."""

import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import plistlib
import re
import struct
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
APPLE_VERSION = VERSION.split("-", 1)[0]
PLATFORMS = ("macos-arm64", "linux-amd64", "linux-arm64")
UI = {n: (ROOT / "ui" / n).read_bytes() for n in ("index.html", "app.js", "styles.css", "icon.png")}
ICONSET = "Remote-icons.zip"
INSTALLERS = {"Remote-Online-windows-x86_64-Setup.exe", "Remote-Online-macos-aarch64.pkg", "Remote-Online-ios-aarch64-unsigned.ipa"}
ICONS = (
    "assets/remote-icon.png", "ui/icon.png", "ui/icon.icns", "apps/windows/Remote.ico",
    "apps/ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon.png",
    "apps/ios/App/Assets.xcassets/AppIcon.appiconset/Contents.json",
    "apps/android/app/src/main/res/drawable/ic_remote.xml",
    "apps/android/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml",
    "apps/android/app/src/main/res/drawable/ic_launcher_background.xml",
    "apps/android/app/src/main/res/drawable-nodpi/ic_launcher_foreground.png",
    *(f"apps/android/app/src/main/res/mipmap-{d}/ic_launcher.png"
      for d in ("mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi")),
    "scripts/icons.swift",
)


def check(condition, why):
    if not condition:
        raise ValueError(why)


def verify_signature(raw, public):
    check(raw[:8] == b"REIGNPK1" and len(public) == 32, "Invalid package or public key")
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / "key.der").write_bytes(bytes.fromhex("302a300506032b6570032100") + public)
        (folder / "body").write_bytes(raw[:-64])
        (folder / "sig").write_bytes(raw[-64:])
        subprocess.run(
            [os.environ.get("OPENSSL", "openssl"), "pkeyutl", "-verify", "-rawin",
             "-pubin", "-keyform", "DER", "-inkey", "key.der", "-in", "body",
             "-sigfile", "sig"],
            cwd=folder, check=True, stdout=subprocess.DEVNULL,
        )


def check_apple(binary):
    check(binary[:8] == bytes.fromhex("cffaedfe0c000001"), "Expected arm64 Mach-O")


def check_pe(binary):
    pos = struct.unpack_from("<I", binary, 60)[0]
    check(binary[:2] == b"MZ" and binary[pos:pos + 6] == b"PE\0\0d\x86", "Expected x64 PE")


def check_installers(folder):
    # The Inno bootstrap may be x86 even when the actual application is
    # x64. CI compares every installed file with the portable x64 ZIP.
    setup = (folder / "Remote-Online-windows-x86_64-Setup.exe").read_bytes()
    check(len(setup) > 10 * 1024**2 and setup.startswith(b"MZ"), "Missing Windows installer")
    offset = struct.unpack_from("<I", setup, 60)[0]
    check(setup[offset:offset + 4] == b"PE\0\0" and b"Inno Setup" in setup, "Invalid Setup executable")
    check((folder / "Remote-Online-macos-aarch64.pkg").read_bytes().startswith(b"xar!"), "Invalid macOS Installer")
    subprocess.run([sys.executable, "-B", ROOT / "scripts/apple-installers.py", folder, "--verify",
                    "--target", "both" if sys.platform == "darwin" else "ios"], check=True)


def inspect_files(archive):
    names = archive.namelist()
    check(len(names) == len(set(names)), "Duplicate file in archive")
    for name in names:
        check(not name.startswith("/") and "\\" not in name and ":" not in name and
              ".." not in Path(name).parts, name)
        check(Path(name).name.lower() != "trust.json" and not name.lower().endswith(
              (".key", ".pk8", ".p12", ".jks", ".portal", ".keystore", ".route-mark", ".route-pairing.json")), name)
        if not name.endswith("/"):
            data = archive.read(name)
            home = str(Path.home())
            for pattern in (home, "BEGIN PRIVATE KEY", "github_pat_"):
                if len(pattern) > 4:
                    check(pattern.encode() not in data and pattern.encode("utf-16le") not in data,
                          f"Local path or credential material in {name}")


def check_icons(path, create):
    if create:
        # Use an explicit list, fixed metadata and no local paths or timestamps.
        with zipfile.ZipFile(path, "x") as icons:
            for name in ICONS:
                entry = zipfile.ZipInfo(name)
                entry.external_attr = (0o100755 if name.endswith(".swift") else 0o100644) << 16
                icons.writestr(entry, (ROOT / name).read_bytes(), zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(path) as icons:
        inspect_files(icons)
        check(set(icons.namelist()) == set(ICONS), "Unexpected icon pack contents")
        for name in ICONS:
            check(icons.read(name) == (ROOT / name).read_bytes(), f"Outdated icon resource {name}")


def check_service(path, platform, public):
    raw = path.read_bytes()
    verify_signature(raw, public)
    with zipfile.ZipFile(io.BytesIO(raw[8:-64])) as package:
        inspect_files(package)
        check(set(package.namelist()) == {"platform", "bin/server", "service.toml", "clients.toml"},
              "Invalid service payload")
        check(package.read("platform") == platform.encode(), "Wrong server platform")
        for manifest in ("service.toml", "clients.toml"):
            check(package.read(manifest) == (ROOT / "server" / manifest).read_bytes(), manifest)
        binary = package.read("bin/server")
        if platform.startswith("macos"):
            check_apple(binary)
        else:
            expected = {"linux-arm64": 183, "linux-amd64": 62}[platform]
            check(binary[:6] == b"\x7fELF\x02\x01" and
                  struct.unpack_from("<H", binary, 18)[0] == expected, "Wrong ELF architecture")
            stride, count = struct.unpack_from("<HH", binary, 54)
            offset = struct.unpack_from("<Q", binary, 32)[0]
            for index in range(count):
                kind, _, start, _, _, size = struct.unpack_from("<IIQQQQ", binary, offset + stride * index)
                check(kind != 3, "Server requires interpreter")
                if kind == 2:
                    check(not any(k == 1 for k, _ in struct.iter_unpack("<QQ", binary[start:start + size])),
                          "Server requires shared libraries")


def check_app(path, kind):
    with zipfile.ZipFile(path) as z:
        inspect_files(z)
        if kind == "windows":
            exe = z.read("Remote.exe")
            check_pe(exe)
            ico = (ROOT / "apps/windows/Remote.ico").read_bytes()
            for i in range(struct.unpack_from("<H", ico, 4)[0]):
                size, offset = struct.unpack_from("<II", ico, 6 + 16 * i + 8)
                check(ico[offset:offset + size] in exe, f"Missing Windows icon {i}")
            check_pe(z.read("remote_core.dll"))
            check_pe(z.read("WebView2Loader.dll"))
            check(f"Remote/{VERSION}" in json.loads(z.read("Remote.deps.json"))["libraries"],
                  "Windows version mismatch")
            for notice in ("WebView2-LICENSE", "WebView2-NOTICE", "Desktop-LICENSE",
                           "Runtime-LICENSE", "Runtime-NOTICES"):
                check(z.getinfo(f"licenses/{notice}.txt").file_size, notice)
            managed = z.read("Remote.dll")
            for name, contents in UI.items():
                check(contents in managed, f"Outdated Windows asset {name}")
            return
        if kind == "android":
            native = z.read("lib/arm64-v8a/libremote_core.so")
            check(native.startswith(b"\x7fELF") and native[18:20] == b"\xb7\0", "Expected Android ARM64")
            check(any(b"Ldev/ran/remote/ScanActivity;" in z.read(name) for name in z.namelist()
                      if re.fullmatch(r"classes\d*\.dex", name)), "Missing Android QR scanner")
            z.getinfo("lib/arm64-v8a/libjnidispatch.so")
            z.getinfo("res/mipmap-anydpi-v26/ic_launcher.xml")
            z.getinfo("res/drawable/ic_launcher_background.xml")
            # The debug APK keeps the original PNG bytes. Android's resource
            # compiler adds a v4 qualifier to density-specific directories.
            for name in ICONS:
                if name.startswith("apps/android/") and name.endswith(".png"):
                    resource = Path(name).relative_to("apps/android/app/src/main")
                    packed = f"{resource.parent.as_posix()}-v4/{resource.name}"
                    check(z.read(packed) == (ROOT / name).read_bytes(), f"Outdated {packed}")
            assets = "assets/"
        else:
            root = "Remote.app/" + ("Contents/" if kind == "macos" else "")
            info = plistlib.loads(z.read(root + "Info.plist"))
            check(info["CFBundleShortVersionString"] == APPLE_VERSION, "Apple version mismatch")
            build = plistlib.loads((ROOT / "apps/macos/Info.plist").read_bytes())["CFBundleVersion"]
            check(info["CFBundleVersion"] == build, "Apple build number mismatch")
            if kind == "macos":
                check(z.read(root + "Resources/Remote.icns") == (ROOT / "ui/icon.icns").read_bytes(),
                      "Outdated macOS icon")
            exe = root + ("MacOS/" if kind == "macos" else "") + "Remote"
            check_apple(z.read(exe))
            check(z.getinfo(exe).external_attr >> 16 & 0o111, "Lost executable bit")
            if kind == "ios":
                check(info.get("NSCameraUsageDescription"), "Missing QR scanner permission")
                check_apple(z.read(root + "PlugIns/Broadcast.appex/Broadcast"))
                ext = plistlib.loads(z.read(root + "PlugIns/Broadcast.appex/Info.plist"))
                check("NSCameraUsageDescription" not in ext, "Camera permission in broadcast extension")
                check(ext["CFBundleShortVersionString"] == APPLE_VERSION and
                      ext["CFBundleVersion"] == build and
                      ext["CFBundleIdentifier"] == info["CFBundleIdentifier"] + ".broadcast",
                      "Mismatched iOS extension")
            assets = root + ("Resources/ui/" if kind == "macos" else "ui/")
        for name, contents in UI.items():
            check(z.read(assets + name) == contents, f"Outdated {kind} asset {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--trusted-key", required=True, type=Path)
    parser.add_argument("--write-checksums", action="store_true")
    parser.add_argument("--pack-icons", action="store_true", help="Create Remote-icons.zip from this checkout")
    args = parser.parse_args()
    folder = args.directory
    pub = args.trusted_key.read_bytes()
    check(pub == (folder / "publisher.pub").read_bytes(), "Unrecognized Reign publisher")
    apps = {
        "Remote-Online-macos-aarch64.zip": "macos",
        "Remote-Online-windows-x86_64.zip": "windows",
        "Remote-Online-android-aarch64.apk": "android",
        "Remote-Online-ios-aarch64-unsigned.zip": "ios",
    }
    services = {f"remote-server-{VERSION}-{p}.reign": p for p in PLATFORMS}
    names = set(apps) | set(services) | INSTALLERS | {
        ICONSET, "publisher.pub", "LICENSE.txt", "ROUTE-EXCEPTION.txt", "BINARY-LICENSE.txt", "THIRD-PARTY-NOTICES.txt",
    }
    check_icons(folder / ICONSET, args.pack_icons)
    check({p.name for p in folder.iterdir()} - {"SHA256SUMS"} == names, "Wrong release file set")
    for name in names | {"SHA256SUMS"}:
        check(not (folder / name).is_symlink(), name)
    for name in ("LICENSE", "ROUTE-EXCEPTION"):
        check((folder / (name + ".txt")).read_bytes() == (ROOT / name).read_bytes(), name)
    for name, kind in apps.items():
        check_app(folder / name, kind)
    check_installers(folder)
    for name, platform in services.items():
        check_service(folder / name, platform, base64.urlsafe_b64decode(pub.strip() + b"="))
    lines = []
    for name in sorted(names):
        file = folder / name
        check(file.is_file() and not file.is_symlink() and file.stat().st_size, name)
        lines.append(hashlib.sha256(file.read_bytes()).hexdigest() + "  " + name + "\n")
    sums = folder / "SHA256SUMS"
    if args.write_checksums:
        sums.write_text("".join(lines), encoding="ascii")
    check(sums.read_text("ascii") == "".join(lines), "Checksum mismatch")
    print(f"Verified Remote {VERSION}, {len(names)} files and SHA256SUMS")


if __name__ == "__main__":
    main()
