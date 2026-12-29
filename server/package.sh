#!/usr/bin/env bash
# Build one Reign service package. Never generate keys or overwrite an old release.
set -eu

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

[ "$#" -ge 1 ] && [ "$#" -le 3 ] ||
    fail "用法: $0 <发布者私钥.pk8> [linux-amd64|linux-arm64|macos-arm64] [输出目录]"
key=$1
[ -f "$key" ] && [ -r "$key" ] || fail "无法读取发布者私钥"

root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
target_dir=${CARGO_TARGET_DIR:-"$root/target"}
out=${3:-"$root/dist"}
pack=${REIGN_PACK:-}
platform=${2:-}
if [ -z "$platform" ] || [ -z "$pack" ]; then
    host=$(rustc -vV | sed -n 's/^host: //p')
fi
if [ -z "$platform" ]; then
    case "$host" in
        x86_64-unknown-linux-*) platform=linux-amd64 ;;
        aarch64-unknown-linux-*) platform=linux-arm64 ;;
        aarch64-apple-darwin) platform=macos-arm64 ;;
        *) fail "请指定 Reign 服务包平台" ;;
    esac
fi
case "$platform" in
    linux-amd64) triple=x86_64-unknown-linux-musl ;;
    linux-arm64) triple=aarch64-unknown-linux-musl ;;
    macos-arm64) triple=aarch64-apple-darwin ;;
    *) fail "不支持的平台 $platform" ;;
esac

release=$(sed -n 's/^release *= *"\([^"]*\)".*/\1/p' "$root/server/service.toml")
case "$release" in ''|*[!0-9A-Za-z.+-]*) fail "服务清单中的版本无效" ;; esac
version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml")
[ "$release" = "$version" ] || fail "服务清单和 remote-server 的版本不一致"
file="$out/remote-server-$release-$platform.reign"
[ ! -e "$file" ] || fail "已存在 ${file}，请指定其他输出目录或更新版本"

binary=${REMOTE_SERVER_BINARY:-}
if [ -n "$binary" ]; then
    [ "$platform" != macos-arm64 ] || fail "预构建签名仅支持 Linux 服务包"
    [ -f "$binary" ] && [ -r "$binary" ] || fail "无法读取预构建服务端"
else
    source "$root/scripts/build-paths.sh"
    cargo build --manifest-path "$root/Cargo.toml" --locked --release --target-dir "$target_dir" \
        --target "$triple" -p remote-server --bin remote-server
    binary="$target_dir/$triple/release/remote-server"
fi

# Scratch has no dynamic loader. A static PIE may have PT_DYNAMIC for
# relocations, so check PT_INTERP and DT_NEEDED, not file(1)'s description.
if [ "$platform" != macos-arm64 ]; then
    python3 - "$platform" "$binary" <<'PY'
import os, struct, sys

platform, binary = sys.argv[1:]
if not 64 <= os.path.getsize(binary) <= 160 * 1024 * 1024:
    sys.exit("服务端长度无效")
with open(binary, "rb") as executable:
    data = executable.read()
kind, machine, _, entry, phoff = struct.unpack_from("<HHIQQ", data, 16)
stride, count = struct.unpack_from("<HH", data, 54)
if (data[:7] != b"\x7fELF\x02\x01\x01" or kind not in (2, 3)
        or machine != {"linux-amd64": 62, "linux-arm64": 183}[platform]
        or stride != 56 or phoff + count * stride > len(data)):
    sys.exit("服务端必须是目标架构的 Linux ELF64 可执行文件")
executable_entry = False
for i in range(count):
    tag, flags, offset, addr, _, size = struct.unpack_from("<IIQQQQ", data, phoff + i * stride)
    if offset + size > len(data):
        sys.exit("服务端 ELF 程序段被截断")
    if tag == 1 and flags & 1 and addr <= entry < addr + size:
        executable_entry = True
    if tag == 3 or (tag == 2 and (size % 16 or any(
        key == 1 for key, _ in struct.iter_unpack("<QQ", data[offset:offset+size])
    ))):
        sys.exit("Linux 服务端须静态链接，不能引用动态加载器或共享库")
if not executable_entry:
    sys.exit("服务端 ELF 缺少有效入口")
PY
fi

if [ -z "$pack" ]; then
    sdk=$(cargo metadata --locked --manifest-path "$root/Cargo.toml" --format-version 1 | python3 -c '
import json, pathlib, sys
sdk, = (p for p in json.load(sys.stdin)["packages"] if p["name"] == "reign-service")
print(pathlib.Path(sdk["manifest_path"]).parents[2])')
    cargo build --manifest-path "$sdk/Cargo.toml" --locked --release \
        --target-dir "$target_dir" --target "$host" -p reign-package --bin reign-pack
    pack="$target_dir/$host/release/reign-pack"
fi
"$pack" check --dir "$root/server"
mkdir -p "$out"
"$pack" pack --key "$key" --dir "$root/server" --binary "$binary" --target "$platform" --out "$file"
