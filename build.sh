#!/bin/sh
# Builds the helper into bin/. Needs cargo and protoc.
set -eu

plugin_dir=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/quickshare-helper-build}"

for tool in cargo protoc; do
    if ! command -v "$tool" >/dev/null; then
        echo "Missing '$tool'. On Arch: sudo pacman -S rust protobuf" >&2
        exit 1
    fi
done

cargo build --release --locked --manifest-path "$plugin_dir/helper/Cargo.toml"
mkdir -p "$plugin_dir/bin"
install -m 755 "$CARGO_TARGET_DIR/release/quickshare-helper" "$plugin_dir/bin/quickshare-helper"
echo "Built $plugin_dir/bin/quickshare-helper"
