"""Package a verified Remote Windows archive. Run the lifecycle check on a disposable VM."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ARCHIVE = "Remote-Online-windows-x86_64.zip"
SETUP = "Remote-Online-windows-x86_64-Setup.exe"


def require(ok, why):
    if not ok:
        raise RuntimeError(why)


def sha(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def run(*args, **kwargs):
    subprocess.run(args, check=True, timeout=240, **kwargs)


def download(folder, version):
    repo = "R-Open-Source/Remote"
    tag = "v" + version
    meta = json.loads(
        subprocess.check_output(["gh", "api", f"repos/{repo}/releases/tags/{tag}"])
    )
    require(
        meta["prerelease"] and not meta["draft"] and meta["tag_name"] == tag,
        "Only published previews are eligible for repackaging",
    )
    (asset,) = [
        f for f in meta["assets"] if f["name"] == ARCHIVE and f["state"] == "uploaded"
    ]
    run("gh", "release", "download", tag, "-R", repo, "-p", ARCHIVE, "-D", folder)
    require(
        asset["digest"] == "sha256:" + sha(folder / ARCHIVE), "Release digest mismatch"
    )
    print("Verified original ZIP", asset["digest"])


def unpack(source, payload, version):
    with zipfile.ZipFile(source) as archive:
        names = archive.namelist()
        require(len({n.casefold() for n in names}) == len(names), "Duplicate path")
        require(
            sum(e.file_size for e in archive.infolist()) <= 512 * 1024**2,
            "Oversize payload",
        )
        for name in names:
            require(
                re.fullmatch(r"[A-Za-z0-9._/-]+", name)
                and all(
                    part and part not in (".", "..") and not part.endswith(".")
                    for part in name.split("/")
                ),
                "Unexpected Windows archive path",
            )
        for required in (
            "Remote.exe",
            "Remote.dll",
            "remote_core.dll",
            "WebView2Loader.dll",
        ):
            require(archive.getinfo(required).file_size > 0, "Missing executable")
        deps = json.loads(archive.read("Remote.deps.json"))
        require(f"Remote/{version}" in deps["libraries"], "Wrong application version")
        archive.extractall(payload)
    for name in ("LICENSE", "ROUTE-EXCEPTION"):
        shutil.copyfile(ROOT / name, payload / "licenses" / (name + ".txt"))
    shutil.copyfile(HERE / "inno/LICENSE.txt", payload / "licenses/Inno-Setup.txt")


def compiler():
    if path := shutil.which("ISCC.exe"):
        return Path(path)
    for key in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
        if key in os.environ:
            for folder in (Path(os.environ[key]), Path(os.environ[key]) / "Programs"):
                exe = folder / "Inno Setup 6/ISCC.exe"
                if exe.is_file():
                    return exe
    raise RuntimeError("Inno Setup 6.5+ is required")


def check_install(setup, payload, version, work):
    import winreg

    from installer_ui import check_wizard

    require(
        os.getenv("GITHUB_ACTIONS") == "true"
        and os.getenv("RUNNER_ENVIRONMENT") == "github-hosted",
        "Only install in a disposable hosted Windows runner",
    )
    programs = Path(os.environ["LOCALAPPDATA"]) / "Programs"
    app = programs / "ROpenSource/Remote"
    legacy = programs / "Remote"
    menu = (
        Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs/Remote.lnk"
    )
    prefix = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\R-Open-Source."
    key = prefix + "Remote_is1"

    def registration():
        try:
            with winreg.OpenKey(
                winreg.HKEY_CURRENT_USER,
                key,
                0,
                winreg.KEY_READ | winreg.KEY_WOW64_64KEY,
            ) as reg:
                return (
                    winreg.QueryValueEx(reg, "DisplayVersion")[0],
                    Path(winreg.QueryValueEx(reg, "InstallLocation")[0]),
                )
        except FileNotFoundError:
            return None

    require(
        not any(p.exists() for p in (app, legacy, menu)) and registration() is None,
        "Expected clean runner",
    )
    flags = ["/VERYSILENT", "/NORESTART", "/SUPPRESSMSGBOXES"]

    def install(dest, language="zh_CN", extra=(), smoke=False):
        run(setup, "/SP-", "/LANG=" + language, *flags, *extra)
        require(
            registration() == (version, dest) and menu.is_file(),
            f"Expected {dest}, got {registration()}",
        )
        for path in (app, legacy, dest / "Remote", dest / "ROpenSource/Remote"):
            if path != dest:
                require(not (path / "Remote.exe").exists(), "Duplicate installation")
        for file in payload.rglob("*"):
            if file.is_file():
                require(
                    sha(file) == sha(dest / file.relative_to(payload)),
                    "Installed file mismatch",
                )
        if smoke:
            profile = work / language
            run(
                dest / "Remote.exe",
                "--smoke-test",
                cwd=dest,
                env=dict(os.environ, WEBVIEW2_USER_DATA_FOLDER=str(profile)),
            )
            # WebView2 may briefly retain or rename files after WinForms exits.
            deadline = time.monotonic() + 30
            while profile.exists():
                time.sleep(0.25)
                if not profile.exists():
                    break
                try:
                    shutil.rmtree(profile)
                except OSError:
                    if time.monotonic() >= deadline:
                        raise
            print(
                "PASS installed",
                language,
                version,
                "including WebView2 and native bridge",
            )

    def uninstall(dest):
        marker = dest / "unrelated-user-file.txt"
        require(marker.read_text() == "keep", "Upgrade removed unrelated user data")
        # Inno's temporary uninstaller can outlive the original process.
        # Wait for its files to disappear before reusing the same directory.
        (uninstaller,) = dest.glob("unins[0-9][0-9][0-9].exe")
        run(uninstaller, *flags)
        for _ in range(120):
            if (
                not menu.exists()
                and not (dest / "Remote.exe").exists()
                and not uninstaller.exists()
                and not uninstaller.with_suffix(".dat").exists()
                and registration() is None
            ):
                break
            time.sleep(0.25)
        else:
            raise RuntimeError("Uninstall failed")
        require(marker.read_text() == "keep", "Uninstall removed unrelated user data")
        marker.unlink()
        print("PASS uninstalled Remote, preserved unrelated data")

    install(app, smoke=True)
    (app / "unrelated-user-file.txt").write_text("keep")
    install(app, "en", smoke=True)
    uninstall(app)

    # The selected parent exists. Only the Remote child should receive files.
    parent = work / "Software"
    suite = parent / "ROpenSource"
    custom = suite / "Remote"
    sibling = suite / "Rime"
    sibling.mkdir(parents=True)
    check_wizard(setup, version, parent)
    for selected in (parent, suite, sibling, custom):
        install(custom, extra=("/DIR=" + str(selected),))
        (custom / "unrelated-user-file.txt").write_text("keep")
        require(
            all(not (p / "Remote.exe").exists() for p in (parent, suite, sibling)),
            "Installed into a parent or sibling folder",
        )
        uninstall(custom)
        print("PASS custom directory", selected.name, "resolves to ROpenSource/Remote")

    # This is the last signed-off preview at the pre-ROpenSource location.
    # Verify the exact public artifact before running it on the disposable VM.
    prev = work / "previous-setup.exe"
    run(
        "curl.exe",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "-fsSL",
        "--retry",
        "3",
        "-o",
        prev,
        "https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-Windows-x64-Setup.exe",
    )
    require(
        sha(prev) == "e4b0b2eb0038b16828d34520045446a9abaad3321aa51d4141e1d1b32c1aaf72",
        "Unexpected pre.2 installer",
    )
    for dest in (legacy, work / "Custom install"):
        run(prev, "/SP-", *flags, *([] if dest == legacy else ["/DIR=" + str(dest)]))
        require(registration() == ("0.3.0-pre.2", dest), "Old version not installed")
        (dest / "unrelated-user-file.txt").write_text("keep")
        install(dest)
        uninstall(dest)
        print("PASS upgraded pre.2 at original location", dest.name)

    for product in ("Rime", "Rift"):
        # Exercise the actual registry layout without installing or launching
        # the sibling. Only this newly created fixture may be removed.
        sibling_key = prefix + product + "_is1"
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, sibling_key):
                raise RuntimeError("Runner already has a sibling installation")
        except FileNotFoundError:
            pass
        shared = work / ("Existing " + product) / "ROpenSource"
        binary = shared / product / (product.lower() + ".exe")
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"test sibling")
        dest = shared / "Remote"
        with winreg.CreateKeyEx(
            winreg.HKEY_CURRENT_USER,
            sibling_key,
            0,
            winreg.KEY_WRITE | winreg.KEY_WOW64_64KEY,
        ) as sibling:
            winreg.SetValueEx(
                sibling,
                "InstallLocation",
                0,
                winreg.REG_SZ,
                str(binary.parent) + os.sep,
            )
        try:
            install(dest)
            (dest / "unrelated-user-file.txt").write_text("keep")
            install(dest, "en")
            uninstall(dest)
            require(binary.read_bytes() == b"test sibling", "Sibling was modified")
            print("PASS reused", product, "ROpenSource directory")
        finally:
            winreg.DeleteKeyEx(
                winreg.HKEY_CURRENT_USER, sibling_key, winreg.KEY_WOW64_64KEY, 0
            )


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--test", action="store_true")
    args.add_argument("--download", action="store_true")
    args.add_argument("--directory", type=Path, default=ROOT / "dist")
    options = args.parse_args()
    version = re.search(
        r'^version = "([0-9.]+-pre\.[0-9]+)"',
        (ROOT / "Cargo.toml").read_text(),
        re.MULTILINE,
    )[1]
    folder = options.directory.resolve()
    folder.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=folder) as path:
        stage = Path(path)
        payload = stage / "app"
        if options.download:
            download(stage, version)
            os.environ.pop("GH_TOKEN", None)
        unpack((stage if options.download else folder) / ARCHIVE, payload, version)
        run(
            compiler(),
            "/Q",
            HERE / "remote.iss",
            cwd=HERE,
            env=dict(
                os.environ,
                REMOTE_SETUP_VERSION=version,
                REMOTE_SETUP_PAYLOAD=str(payload),
                REMOTE_SETUP_OUTPUT=str(stage),
                REMOTE_SETUP_FILE_VERSION=version.replace("-pre.", "."),
            ),
        )
        if options.test:
            check_install(stage / SETUP, payload, version, stage)
        (stage / SETUP).replace(folder / SETUP)
    print(sha(folder / SETUP), SETUP)


if __name__ == "__main__":
    main()
