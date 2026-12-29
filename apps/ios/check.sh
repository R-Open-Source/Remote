#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/remote-ios.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
plutil -lint Remote.xcodeproj/project.pbxproj App/Info.plist Broadcast/Info.plist Shared/Remote.entitlements
python3 -B Tests/project.py
swiftc -import-objc-header ../../core/remote.h Shared/{BroadcastPipe,FrameEncoder}.swift Tests/Check.swift -o "$tmp/check"
"$tmp/check"
sdk=$(xcrun --show-sdk-path)
if [[ -d "$sdk/System/iOSSupport/System/Library/Frameworks/UIKit.framework" ]]; then
    options=(-sdk "$sdk" -target "$(uname -m)-apple-ios17.0-macabi"
        -Fsystem "$sdk/System/iOSSupport/System/Library/Frameworks" -I "$sdk/System/iOSSupport/usr/include"
        -swift-version 5 -typecheck -import-objc-header ../../core/remote.h)
    swiftc "${options[@]}" Shared/*.swift App/*.swift
    swiftc "${options[@]}" -application-extension Shared/*.swift Broadcast/*.swift
    echo "Mac Catalyst type checks passed"
else
    swiftc -parse Shared/*.swift App/*.swift
    swiftc -parse Shared/*.swift Broadcast/*.swift
    echo "UIKit headers unavailable. Syntax checked only."
fi
if [[ -n "${REMOTE_MAC_LIB:-}" ]]; then
    swiftc -import-objc-header ../../core/remote.h Shared/Bridge.swift Tests/BridgeSmoke.swift \
        "$REMOTE_MAC_LIB" -framework AppKit -framework Security -framework SystemConfiguration \
        -framework ScreenCaptureKit -framework CoreVideo -framework CoreMedia \
        -framework CoreImage -framework ImageIO -o "$tmp/bridge"
    "$tmp/bridge"
fi
