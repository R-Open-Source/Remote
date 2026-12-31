#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/build-paths.sh
if [[ "$(uname -m)" != arm64 || "$(uname -s)" != Darwin ]]; then
    echo "请在 Apple Silicon Mac 上原生运行。" >&2
    exit 1
fi
profile=release
flags=(--release)
if [[ ${1:-} == --debug ]]; then
    shift
    profile=debug
    flags=(--profile dev)
fi
if [[ $# -gt 1 || ( $# = 1 && $1 != --check-ui ) ]]; then
    echo "Usage: $0 [--debug] [--check-ui]" >&2
    exit 2
fi
export MACOSX_DEPLOYMENT_TARGET=13.0
unset CARGO_BUILD_TARGET
cargo build --locked -p remote-core --lib "${flags[@]}"
python3 apps/macos/bundle.py "${CARGO_TARGET_DIR:-target}/$profile/libremote_core.a" "$@"
if [[ "$profile" == release ]]; then
    dest="${REMOTE_DIST:-dist}"
    python3 -B scripts/apple-installers.py "$dest" --target macos --bundle "$dest/Remote.app" "$@"
fi
