"""Build and verify a local arm64 bundle in a disposable staging directory."""
import ctypes
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile


def run(*args):
    subprocess.run(args, check=True)


def validate(bundle):
    if bundle.is_symlink() or not bundle.is_dir():
        sys.exit("拒绝替换未知应用或符号链接")
    with (bundle / "Contents/Info.plist").open("rb") as f:
        info = plistlib.load(f)
    if (info["CFBundleIdentifier"], info["CFBundleExecutable"]) != ("io.github.ayasukaran.remote", "Remote"):
        sys.exit("已有程序与本项目不匹配")
    run("codesign", "--verify", "--deep", "--strict", bundle)
    archs = subprocess.check_output(
        ["xcrun", "lipo", bundle / "Contents/MacOS/Remote", "-archs"], text=True
    )
    if archs.split() != ["arm64"]:
        sys.exit("应用程序架构与预期的 arm64 不符")
    return int(info["CFBundleVersion"])


def build(bundle, library, check_ui):
    executable = bundle / "Contents/MacOS/Remote"
    executable.parent.mkdir(parents=True)
    resources = bundle / "Contents/Resources"
    (resources / "ui").mkdir(parents=True)
    for asset in ("index.html", "styles.css", "app.js", "icon.png"):
        shutil.copyfile(Path("ui") / asset, resources / "ui" / asset)
    plist = bundle / "Contents/Info.plist"
    shutil.copyfile("apps/macos/Info.plist", plist)
    if Path("ui/icon.icns").is_file():
        shutil.copyfile("ui/icon.icns", resources / "Remote.icns")
        run("plutil", "-insert", "CFBundleIconFile", "-string", "Remote.icns", plist)

    frameworks = "Foundation AppKit WebKit Security SystemConfiguration CoreFoundation ScreenCaptureKit CoreGraphics CoreVideo CoreMedia CoreImage ImageIO"
    run("xcrun", "swiftc", "-parse-as-library", "-O",
        "-file-prefix-map", str(Path.cwd()) + "=/build", "-target", "arm64-apple-macosx13.0",
        "-import-objc-header", "core/remote.h", "apps/macos/Remote.swift", library,
        *(arg for name in frameworks.split() for arg in ("-framework", name)),
        "-o", executable)
    # Static native archives can leave absolute object paths in Mach-O debug
    # symbols even with Rust and Swift path remapping. Strip before signing.
    run("xcrun", "strip", "-S", "-x", executable)
    if os.fsencode(Path.home()) in executable.read_bytes():
        sys.exit("应用仍包含本机用户目录，未替换已有版本")
    run("codesign", "--force", "--sign", "-", bundle)
    version = validate(bundle)
    if check_ui:
        subprocess.run([executable, "--check-ui"], check=True, timeout=25)
    return version


def publish(staged, output, version):
    if output.exists() or output.is_symlink():
        if validate(output) > version:
            sys.exit("已有更新版本，未替换")
        if subprocess.run(["lsof", "-t", output / "Contents/MacOS/Remote"],
                          stdout=subprocess.DEVNULL).returncode != 1:
            sys.exit("请先退出正在运行的 Remote")
        # Both paths are under dist/. RENAME_SWAP keeps the previous bundle intact
        # until a verified replacement can be published in one filesystem operation.
        swap = ctypes.CDLL(None, use_errno=True).renamex_np
        swap.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
        if swap(os.fsencode(staged), os.fsencode(output), 0x2) != 0:
            err = ctypes.get_errno()
            raise OSError(err, os.strerror(err))
    else:
        staged.rename(output)


if __name__ == "__main__":
    destination = Path(os.environ.get("REMOTE_DIST", "dist")).absolute() / "Remote.app"
    destination.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".Remote-", dir=destination.parent) as temp:
        staged = Path(temp) / "Remote.app"
        version = build(staged, sys.argv[1], "--check-ui" in sys.argv[2:])
        publish(staged, destination, version)
    print(destination)
