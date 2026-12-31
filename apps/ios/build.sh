#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/build-paths.sh
case "${1:-device}" in
    device)
        sdk=iphoneos
        triple=aarch64-apple-ios
        arch=arm64
        destination='generic/platform=iOS'
        signing=(CODE_SIGNING_ALLOWED=NO)
        ;;
    simulator)
        sdk=iphonesimulator
        arch=$(uname -m)
        triple=aarch64-apple-ios-sim
        if [[ "$arch" == x86_64 ]]; then triple=x86_64-apple-ios; fi
        destination='generic/platform=iOS Simulator'
        # Sign both simulator executables locally, including their App Group.
        # The device archive still requires the distributor's own identity.
        signing=(CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY=-)
        ;;
    *) echo "Usage: $0 [device|simulator]" >&2; exit 2 ;;
esac

if ! xcrun --sdk "$sdk" --show-sdk-path >/dev/null 2>&1; then
    echo "未找到 $sdk SDK，请将 DEVELOPER_DIR 指向完整 Xcode 的 Contents/Developer。" >&2
    exit 1
fi
if ! rustup target list --installed | grep -qx "$triple"; then
    echo "缺少 Rust 目标，可执行 rustup target add $triple。" >&2
    exit 1
fi
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cargo build --locked --release -p remote-core --lib --target "$triple" --target-dir "$PWD/target"
derived="$PWD/target/ios-$sdk"
xcodebuild -project apps/ios/Remote.xcodeproj -scheme Remote -configuration Release \
    -sdk "$sdk" -destination "$destination" -derivedDataPath "$derived" \
    ARCHS="$arch" "${signing[@]}" build

app="$derived/Build/Products/Release-$sdk/Remote.app"
for item in Remote PlugIns/Broadcast.appex/Broadcast ui/index.html ui/app.js ui/styles.css ui/icon.png; do
    test -s "$app/$item" || { echo "构建缺少 $item" >&2; exit 1; }
done
for executable in "$app/Remote" "$app/PlugIns/Broadcast.appex/Broadcast"; do
    if xcrun otool -L "$executable" | grep 'libremote_core'; then
        echo "Remote 核心必须静态链接" >&2
        exit 1
    fi
    if [[ "$sdk" == iphoneos ]]; then
        xcrun strip -S -x "$executable"
    fi
done
printf '%s 构建位于 %s\n' "$sdk" "$app"
if [[ "$sdk" == iphoneos ]]; then
    python3 -B scripts/apple-installers.py "${REMOTE_DIST:-dist}" --target ios --bundle "$app"
fi
