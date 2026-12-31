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
ARCHIVE = "Remote-Windows-x64.zip"
SETUP = "Remote-Windows-x64-Setup.exe"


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

    require(
        os.getenv("GITHUB_ACTIONS") == "true"
        and os.getenv("RUNNER_ENVIRONMENT") == "github-hosted",
        "Only install in a disposable hosted Windows runner",
    )
    app = Path(os.environ["LOCALAPPDATA"]) / "Programs/Remote"
    menu = (
        Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs/Remote.lnk"
    )
    key = (
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\R-Open-Source.Remote_is1"
    )

    def registered():
        try:
            with winreg.OpenKey(
                winreg.HKEY_CURRENT_USER,
                key,
                0,
                winreg.KEY_READ | winreg.KEY_WOW64_64KEY,
            ) as reg:
                return winreg.QueryValueEx(reg, "DisplayVersion")[0]
        except FileNotFoundError:
            return None

    require(
        not app.exists() and not menu.exists() and registered() is None,
        "Expected clean runner",
    )
    marker = app / "unrelated-user-file.txt"
    flags = ["/VERYSILENT", "/NORESTART", "/SUPPRESSMSGBOXES"]
    for language in ("zh_CN", "en"):
        run(setup, "/SP-", "/LANG=" + language, *flags)
        require(
            registered() == version and menu.is_file(),
            "Missing registration or shortcut",
        )
        for file in payload.rglob("*"):
            if file.is_file():
                require(
                    sha(file) == sha(app / file.relative_to(payload)),
                    "Installed file mismatch",
                )
        run(
            app / "Remote.exe",
            "--smoke-test",
            cwd=app,
            env=dict(os.environ, WEBVIEW2_USER_DATA_FOLDER=str(work / language)),
        )
        # The browser process closes asynchronously after WinForms exits.
        # Only remove the temporary profile belonging to this smoke launch.
        profile = work / language
        deadline = time.monotonic() + 30
        while profile.exists():
            # WebView2 can also rename or delete Preferences.*.tmp mid-walk.
            time.sleep(0.25)
            if not profile.exists():
                break
            try:
                shutil.rmtree(profile)
            except OSError:
                if time.monotonic() >= deadline:
                    raise
        if language == "zh_CN":
            marker.write_text("keep")
        require(marker.read_text() == "keep", "Reinstall removed user data")
        print(
            "PASS installed", language, version, "including WebView2 and native bridge"
        )
    run(app / "unins000.exe", *flags)
    for _ in range(120):
        if (
            not menu.exists()
            and not (app / "Remote.exe").exists()
            and registered() is None
        ):
            break
        time.sleep(0.25)
    else:
        raise RuntimeError("Uninstall failed")
    require(marker.read_text() == "keep", "Uninstall removed unrelated user data")
    marker.unlink()
    print("PASS uninstalled Remote, preserved unrelated data")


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
