# Source from a release build. Keep host source directories out of diagnostics
# embedded in binaries. The unit separator preserves spaces in Cargo arguments.
remote_build_paths() {
    local sep=$'\x1f' opts="" dir
    if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
        opts="$CARGO_ENCODED_RUSTFLAGS$sep"
    elif [[ -n "${RUSTFLAGS:-}" ]]; then
        opts="${RUSTFLAGS// /$sep}$sep"
    fi
    for dir in "$HOME" "${CARGO_HOME:-$HOME/.cargo}" "${TMPDIR:-/tmp}" "$PWD"; do
        if [[ -n "$dir" && "$dir" != "/" ]]; then
            opts+="--remap-path-prefix=${dir%/}=/build$sep"
        fi
    done
    export CARGO_ENCODED_RUSTFLAGS="${opts}--remap-path-scope=all"
}
remote_build_paths
unset -f remote_build_paths
