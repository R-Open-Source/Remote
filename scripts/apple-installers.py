#!/usr/bin/env python3
"""Make a script-free macOS Installer and an unsigned, re-signable iOS Payload."""

import argparse
import hashlib
import importlib.util
import plistlib
import subprocess
import tempfile
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "verification", ROOT / "scripts/verify-release.py"
)
verify = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verify)
MAC_ZIP = "Remote-Online-macos-aarch64.zip"
IOS_ZIP = "Remote-Online-ios-aarch64-unsigned.zip"
PACKAGE = "Remote-Online-macos-aarch64.pkg"
IPA = "Remote-Online-ios-aarch64-unsigned.ipa"
BUNDLE = "io.github.ayasukaran.remote"
INSTALL_LOCATION = "/Applications/ROpenSource"
LEGACY_APP = "/Applications/Remote.app"


def run(*args):
    subprocess.run(args, check=True, timeout=180)


def validate_mac(package, source, folder, smoke=False):
    folder = folder / "expanded"
    run("pkgutil", "--expand-full", package, folder)
    distribution = ET.parse(folder / "Distribution")
    verify.check(
        distribution.find("options").get("hostArchitectures") == "arm64",
        "Expected Apple Silicon package",
    )
    (manifest,) = folder.glob("*/PackageInfo")
    info = ET.parse(manifest).getroot()
    verify.check(
        info.get("identifier") == BUNDLE
        and info.get("install-location") == INSTALL_LOCATION,
        "Wrong installer destination",
    )
    verify.check(
        not list(folder.glob("*/Scripts")) and info.find("scripts") is None,
        "Unexpected install hook",
    )
    search = distribution.find("search[@id='previous-remote']")
    relocate = distribution.find(".//relocate[@search-id='previous-remote']/bundle")
    verify.check(
        search is not None
        and search.get("search-path") == LEGACY_APP
        and search.find("bundle").get("id") == BUNDLE
        and relocate is not None
        and relocate.get("id") == BUNDLE
        and relocate.get("path") == "Remote.app",
        "Missing legacy installation search",
    )
    payload = manifest.parent / "Payload"
    app = payload / "Remote.app"
    with zipfile.ZipFile(source) as archive:
        names = {
            f.relative_to(payload).as_posix() for f in payload.rglob("*") if f.is_file()
        }
        verify.check(
            names == {f for f in archive.namelist() if not f.endswith("/")},
            "Unexpected package contents",
        )
        for f in names:
            verify.check(
                not (payload / f).is_symlink()
                and (payload / f).read_bytes() == archive.read(f),
                f"Package changed {f}",
            )
    run("codesign", "--verify", "--deep", "--strict", app)
    if smoke:
        run(app / "Contents/MacOS/Remote", "--check-ui")


def mac(source, folder, smoke=False):
    root = folder / "root"
    run("ditto", "-x", "-k", source, root)
    info = plistlib.loads((root / "Remote.app/Contents/Info.plist").read_bytes())
    verify.check(info["CFBundleIdentifier"] == BUNDLE, "Unexpected application ID")
    version = info["CFBundleShortVersionString"] + "." + info["CFBundleVersion"]
    plist = folder / "component.plist"
    component = folder / "Remote.pkg"
    output = folder / PACKAGE
    run("pkgbuild", "--analyze", "--root", root, plist)
    (item,) = plistlib.loads(plist.read_bytes())
    verify.check(
        item["RootRelativeBundlePath"] == "Remote.app", "Unexpected application path"
    )
    item.update(
        BundleIsRelocatable=True,
        BundleHasStrictIdentifier=True,
        BundleIsVersionChecked=True,
        BundleOverwriteAction="upgrade",
    )
    plist.write_bytes(plistlib.dumps([item]))
    run(
        "pkgbuild",
        "--root",
        root,
        "--identifier",
        BUNDLE,
        "--version",
        version,
        "--component-plist",
        plist,
        "--install-location",
        INSTALL_LOCATION,
        "--ownership",
        "recommended",
        component,
    )
    dist = folder / "Distribution"
    dist.write_text(
        f'''<installer-gui-script minSpecVersion="2">
    <title>Remote {verify.VERSION}</title>
    <options customize="never" hostArchitectures="arm64" require-scripts="false"/>
    <domains enable_localSystem="true" enable_currentUserHome="false" enable_anywhere="false"/>
    <volume-check><allowed-os-versions><os-version min="{info["LSMinimumSystemVersion"]}"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="app"/></choices-outline>
    <choice id="app" visible="false"><pkg-ref id="{BUNDLE}"/></choice>
    <search id="previous-remote" type="component" search-path="{LEGACY_APP}">
      <bundle id="{BUNDLE}" path="Remote.app"/>
    </search>
    <pkg-ref id="{BUNDLE}" version="{version}" onConclusion="none">Remote.pkg</pkg-ref>
    <pkg-ref id="{BUNDLE}">
      <relocate search-id="previous-remote"><bundle id="{BUNDLE}" path="Remote.app"/></relocate>
    </pkg-ref>
</installer-gui-script>
''',
        encoding="utf-8",
    )
    run("productbuild", "--distribution", dist, "--package-path", folder, output)
    validate_mac(output, source, folder, smoke=smoke)
    return output


def validate_ipa(ipa, source):
    with zipfile.ZipFile(source) as archive, zipfile.ZipFile(ipa) as package:
        verify.inspect_files(package)
        verify.check(
            set(package.namelist()) == {"Payload/" + n for n in archive.namelist()},
            "Wrong IPA contents",
        )
        for name in archive.namelist():
            dest = "Payload/" + name
            verify.check(
                archive.read(name) == package.read(dest), f"IPA changed {name}"
            )
            verify.check(
                archive.getinfo(name).external_attr
                == package.getinfo(dest).external_attr,
                "Lost bundle permissions",
            )
        for name in ("Remote", "PlugIns/Broadcast.appex/Broadcast"):
            verify.check(
                package.getinfo("Payload/Remote.app/" + name).external_attr >> 16
                & 0o111,
                "Missing executable bit",
            )


def ios(source, folder):
    output = folder / IPA
    with zipfile.ZipFile(source) as archive, zipfile.ZipFile(output, "x") as package:
        for item in archive.infolist():
            verify.check(
                item.filename.startswith("Remote.app/"), "Unexpected iOS bundle"
            )
            new = zipfile.ZipInfo("Payload/" + item.filename, item.date_time)
            new.create_system = 3
            new.external_attr = item.external_attr
            package.writestr(new, archive.read(item), zipfile.ZIP_DEFLATED)
    validate_ipa(output, source)
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--target", choices=("macos", "ios", "both"), default="both")
    parser.add_argument(
        "--bundle", type=Path, help="Archive a freshly built Remote.app"
    )
    parser.add_argument("--check-ui", action="store_true")
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if args.bundle and (
        args.target == "both" or args.verify or args.bundle.name != "Remote.app"
    ):
        parser.error("Pass a single --target with --bundle /path/to/Remote.app")
    output = (args.out or args.directory).resolve()
    output.mkdir(parents=True, exist_ok=True)
    for kind, filename, artifact in (
        ("macos", MAC_ZIP, PACKAGE),
        ("ios", IOS_ZIP, IPA),
    ):
        if args.target not in {kind, "both"}:
            continue
        with tempfile.TemporaryDirectory(dir=output) as temp:
            source = args.directory.resolve() / filename
            if args.bundle:
                source = Path(temp) / filename
                run(
                    "ditto", "-c", "-k", "--keepParent", "--norsrc", args.bundle, source
                )
            verify.check_app(source, kind)
            if not args.verify:
                path = (
                    mac(source, Path(temp), args.check_ui)
                    if kind == "macos"
                    else ios(source, Path(temp))
                )
                if args.bundle:
                    source.replace(output / filename)
                path.replace(output / artifact)
            elif kind == "macos":
                validate_mac(output / artifact, source, Path(temp), args.check_ui)
            else:
                validate_ipa(output / artifact, source)
        print(hashlib.sha256((output / artifact).read_bytes()).hexdigest(), artifact)


if __name__ == "__main__":
    main()
