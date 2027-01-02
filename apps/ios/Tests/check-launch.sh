#!/usr/bin/env bash
# A fresh simulator without credentials. Never run this on a physical device.
set -euo pipefail
cd "$(dirname "$0")/../../.."
app=target/ios-iphonesimulator/Build/Products/Release-iphonesimulator/Remote.app
id=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")
temp=$(mktemp -d "${TMPDIR:-/tmp}/remote-launch.XXXXXXXX")
device=""
cleanup() {
    if [[ -n "$device" ]]; then
        xcrun simctl shutdown "$device" 2>/dev/null || true
        xcrun simctl delete "$device"
    fi
    rm -rf "$temp"
}
trap cleanup EXIT
# Use a clean phone on the runtime matching this SDK. Do not install a
# smoke-test build over a developer's existing pairing or test account.
sdk=$(xcrun --sdk iphonesimulator --show-sdk-version)
xcrun simctl list -j | python3 -c '
from pathlib import Path
import json, sys
info = json.load(sys.stdin)
sdk = sys.argv[1].split(".")[:2]
def version(r):
    return tuple(map(int, r["version"].split(".")))
choices = [r for r in info["runtimes"] if r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS-")
           and r["isAvailable"] and version(r) >= (17,)]
runtime = max(choices, key=lambda r: (r["version"].split(".")[:2] == sdk, version(r)))
types = runtime.get("supportedDeviceTypes") or info["devicetypes"]
phone = next(t for t in types if t["name"].startswith("iPhone"))
print(runtime["identifier"])
print(phone["identifier"])
print(runtime.get("runtimeRoot") or Path(runtime["bundlePath"]) / "Contents/Resources/RuntimeRoot")
' "$sdk" >"$temp/selection"
runtime=$(sed -n 1p "$temp/selection")
phone=$(sed -n 2p "$temp/selection")
root=$(sed -n 3p "$temp/selection")
device=$(xcrun simctl create "Remote smoke $$" "$phone" "$runtime")
swiftc -O apps/ios/Tests/CheckLaunch.swift -o "$temp/check-launch"
mkdir -p dist
echo "Booting $phone on $runtime for $id"
xcrun simctl bootstatus "$device" -b >"$temp/boot.log" 2>&1 || { tail -20 "$temp/boot.log"; exit 1; }
xcrun simctl install "$device" "$app"
data=$(xcrun simctl get_app_container "$device" "$id" data)
marker="$data/Library/Caches/remote-ui-check"
# WebKit 293831. iOS 18.4/18.5 simulators can place the Swift overlay
# outside dyld's default search path. Only adjust this simulator launch.
swift="$root/System/Cryptexes/OS/usr/lib/swift"
if [[ "$runtime" =~ \.iOS-18-[45]($|-) && -d "$swift" ]]; then
    export SIMCTL_CHILD_DYLD_FALLBACK_LIBRARY_PATH="$swift"
    echo "Using the simulator runtime's Swift overlay for WebKit"
fi
echo "Launching Remote on $(uname -m)"
pid=$(xcrun simctl launch "$device" "$id" --check-ui | awk '{print $NF}') || pid=""
for attempt in {1..60}; do
    if [[ ! "$pid" =~ ^[0-9]+$ ]] || ! kill -0 "$pid" 2>/dev/null; then
        echo "Remote exited before showing its first screen on poll $attempt" >&2
        break
    fi
    if [[ -f "$marker" ]]; then
        case "$(cat "$marker")" in
            ready)
                xcrun simctl io "$device" screenshot dist/ios-simulator.png
                if "$temp/check-launch" dist/ios-simulator.png; then
                    echo "Native login screen ready on poll $attempt"
                    exit 0
                fi
                ;;
            failed) echo "Reign login DOM or bridge check failed" >&2; break ;;
        esac
    fi
    sleep 2
done
echo "No rendered Reign sign-in view with a working native bridge" >&2
xcrun simctl io "$device" screenshot dist/ios-simulator.png || true
# Keep failure reports narrow. No raw crash dumps, application state or environment.
xcrun simctl spawn "$device" log show --last 12m --style compact \
    --predicate 'eventMessage CONTAINS "RemoteLaunch:" OR ((process == "SpringBoard" OR process == "runningboardd") AND eventMessage CONTAINS "io.github.ayasukaran.remote" AND (eventMessage CONTAINS[c] "termination" OR eventMessage CONTAINS[c] "watchdog" OR eventMessage CONTAINS[c] "exit"))' \
    | tail -25 || true
python3 - <<'PY'
from pathlib import Path
import json

for path in sorted((Path.home() / "Library/Logs/DiagnosticReports").glob("Remote-*.ips"))[-2:]:
    try:
        report = json.loads(path.read_text().split("\n", 1)[1])
        print("failure type", report.get("exception", {}).get("type"))
        reason = report.get("termination", {})
        print("termination", reason.get("namespace"), reason.get("code"), reason.get("indicator"))
        for detail in reason.get("details", []):
            if detail.startswith("Library not loaded:"):
                print("missing library", Path(detail).name[:100])
        for item in report["threads"][report["faultingThread"]]["frames"][:12]:
            print("frame", item.get("symbol", "unknown")[:180])
    except (KeyError, IndexError, ValueError, TypeError):
        print("No readable simulator crash details")
PY
exit 1
