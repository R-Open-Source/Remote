#!/usr/bin/env bash
# Signed debug APK for local arm64 testing. No Android device is modified here.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/build-paths.sh
root="$PWD"
app="$root/apps/android"
case "$(uname -s)" in
    Darwin) host=darwin-x86_64
        : "${ANDROID_HOME:=$HOME/Library/Android/sdk}"
        if [[ -d /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home ]]; then
            JAVA_HOME="${REMOTE_JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}"
        fi ;;
    Linux) host=linux-x86_64
        : "${ANDROID_HOME:=$HOME/Android/Sdk}" ;;
    *) echo "Build on Linux or macOS." >&2; exit 1 ;;
esac
export JAVA_HOME ANDROID_HOME
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/29.0.14206865}"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
tools="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
export AR_aarch64_linux_android="$tools/llvm-ar"
export CC_aarch64_linux_android="$tools/aarch64-linux-android30-clang"
export CXX_aarch64_linux_android="$tools/aarch64-linux-android30-clang++"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CMAKE_TOOLCHAIN_FILE_aarch64_linux_android="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake"
test -x "$CC_aarch64_linux_android" || { echo "Check ANDROID_NDK_HOME." >&2; exit 1; }
offline=""
if [[ "${REMOTE_OFFLINE:-0}" == 1 ]]; then offline=--offline; fi
cargo build --locked $offline --release --lib -p remote-core --target aarch64-linux-android
binary="${CARGO_TARGET_DIR:-target}/aarch64-linux-android/release/libremote_core.so"
jni="$app/app/build/generated/remote/arm64-v8a"
mkdir -p "$jni"
"$tools/llvm-nm" -D --defined-only "$binary" | awk '{print $NF}' > "$jni/../exports.txt"
for symbol in start start_at poll command free frame; do
    grep -qx "remote_$symbol" "$jni/../exports.txt" || { echo "Missing remote_$symbol" >&2; exit 1; }
done
cp "$binary" "$jni/"
for asset in index.html app.js styles.css icon.png; do test -s "ui/$asset"; done

gradle="${GRADLE:-gradle}"
if ! command -v "$gradle" >/dev/null; then
    for gradle in "${GRADLE_USER_HOME:-$HOME/.gradle}"/wrapper/dists/gradle-8.13-bin/*/gradle-8.13/bin/gradle; do
        [[ -x "$gradle" ]] && break
    done
fi
command -v "$gradle" >/dev/null || { echo "Set GRADLE to the Gradle 8.13 executable." >&2; exit 1; }
"$gradle" -p "$app" $offline :app:testDebugUnitTest :app:assembleDebug
apk="$app/app/build/outputs/apk/debug/app-debug.apk"
"$ANDROID_HOME/build-tools/35.0.0/apksigner" verify "$apk"
"$ANDROID_HOME/build-tools/35.0.0/zipalign" -c -P 16 4 "$apk"
unzip -Z1 "$apk" > "$app/app/build/files.txt"
for entry in lib/arm64-v8a/{libremote_core,libjnidispatch}.so; do
    grep -Fxq "$entry" "$app/app/build/files.txt" || { echo "Missing $entry" >&2; exit 1; }
done
for entry in res/mipmap-anydpi-v26/ic_launcher.xml res/drawable/ic_launcher_background.xml res/drawable-nodpi-v4/ic_launcher_foreground.png; do
    grep -Fxq "$entry" "$app/app/build/files.txt" || { echo "Missing $entry" >&2; exit 1; }
done
for asset in index.html app.js styles.css icon.png; do
    unzip -p "$apk" "assets/$asset" | cmp - "ui/$asset"
done
out=${REMOTE_DIST:-"$root/dist"}
mkdir -p "$out"
staged=$(mktemp "$out/.remote-android.XXXXXXXX")
trap 'rm -f "$staged"' EXIT
cp "$apk" "$staged"
chmod 644 "$staged"
cmp "$apk" "$staged"
mv -f "$staged" "$out/Remote-Online-android-aarch64.apk"
echo "$out/Remote-Online-android-aarch64.apk"
