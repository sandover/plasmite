#!/usr/bin/env bash
# Purpose: Stage Node native artifacts into native/{platform}/ for npm packaging.
# Key outputs: Populated bindings/node/native/<platform> directory.
# Role: Shared local/CI helper for multi-platform Node package assembly.
# Invariants: Copies index.node, libplasmite.{so|dylib}, and plasmite CLI binary.
# Invariants: Fails fast when required source artifacts are missing.
# Notes: Accepts explicit SDK and optional addon path to keep inputs explicit.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NODE_DIR="$ROOT/bindings/node"

usage() {
  cat <<'USAGE'
Usage:
  scripts/package_node_natives.sh <target-triple> <sdk_dir> [addon_path]

Examples:
  scripts/package_node_natives.sh x86_64-unknown-linux-gnu target/release bindings/node/index.node
  scripts/package_node_natives.sh aarch64-apple-darwin target/aarch64-apple-darwin/release
USAGE
}

if [[ "$#" -lt 2 || "$#" -gt 3 ]]; then
  usage
  exit 2
fi

target="$1"
sdk_dir="$2"
addon_path="${3:-$NODE_DIR/index.node}"
platform="$("$ROOT/scripts/release_target_field.sh" "$target" node_platform)"

node "$NODE_DIR/scripts/prepare_native_assets.js" \
  --platform "$platform" --sdk-dir "$sdk_dir" --addon "$addon_path"
dest_dir="$NODE_DIR/native/$platform"

# Remove local symbols from the npm copies. Leave the SDK artifacts available
# for profiling. Stripping a Mach-O file invalidates its ad hoc signature.
case "$(uname -s):$(uname -m):$platform" in
  Darwin:*:darwin-*)
    for artifact in "$dest_dir"/*; do
      strip -x "$artifact"
      codesign --force --sign - "$artifact"
    done
    ;;
  Linux:aarch64:linux-arm64|Linux:x86_64:linux-x64)
    strip --strip-unneeded "$dest_dir"/*
    ;;
esac

echo "ok: packaged node native artifacts into $dest_dir"
