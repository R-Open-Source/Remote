#!/usr/bin/env bash
# A fresh simulator without credentials. Never run this on a physical device.
set -euo pipefail
cd "$(dirname "$0")/../../.."
app=target/ios-iphonesimulator/Build/Products/Release-iphonesimulator/Remote.app
id=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")
temp=$(mktemp -d "${TMPDIR:-/tmp}/remote-launch.XXXXXXXX")
trap 'rm -rf "$temp"' EXIT
device=$(xcrun simctl list devices available -j | python3 -c '
import json,sys
print(next(d["udid"] for k,ds in json.load(sys.stdin)["devices"].items()
           if "iOS" in k for d in ds if d["name"].startswith("iPhone") and d["state"]=="Shutdown"))')
swiftc -O apps/ios/Tests/CheckLaunch.swift -o "$temp/check-launch"
mkdir -p dist
echo "Booting simulator for $id"
xcrun simctl bootstatus "$device" -b >"$temp/boot.log" 2>&1 || { tail -20 "$temp/boot.log"; exit 1; }
trap 'xcrun simctl terminate "$device" "$id" 2>/dev/null || true; xcrun simctl shutdown "$device" || true; rm -rf "$temp"' EXIT
xcrun simctl install "$device" "$app"
data=$(xcrun simctl get_app_container "$device" "$id" data)
marker="$data/Library/Caches/remote-ui-check"
rm -f "$marker"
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
xcrun simctl spawn "$device" log show --last 4m --style compact \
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
        for item in report["threads"][report["faultingThread"]]["frames"][:12]:
            print("frame", item.get("symbol", "unknown")[:180])
    except (KeyError, IndexError, ValueError, TypeError):
        print("No readable simulator crash details")
PY
exit 1
