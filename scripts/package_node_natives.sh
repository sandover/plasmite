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

if [[ ! -d "$sdk_dir" ]]; then
  echo "error: sdk_dir does not exist: $sdk_dir" >&2
  exit 1
fi

if [[ ! -f "$addon_path" ]]; then
  echo "error: addon_path does not exist: $addon_path" >&2
  exit 1
fi

if [[ "$platform" == darwin-* ]]; then
  lib_name="libplasmite.2.dylib"
  cargo_lib_name="libplasmite.dylib"
  cli_name="plasmite"
elif [[ "$platform" == win32-* ]]; then
  lib_name="plasmite2.dll"
  cargo_lib_name="plasmite.dll"
  cli_name="plasmite.exe"
else
  lib_name="libplasmite.so.2"
  cargo_lib_name="libplasmite.so"
  cli_name="plasmite"
fi

lib_candidates=(
  "$sdk_dir/lib/$lib_name"
  "$sdk_dir/$lib_name"
  "$sdk_dir/lib/$cargo_lib_name"
  "$sdk_dir/$cargo_lib_name"
)
cli_candidates=(
  "$sdk_dir/bin/plasmite.exe"
  "$sdk_dir/bin/plasmite"
  "$sdk_dir/plasmite.exe"
  "$sdk_dir/plasmite"
)

find_first_existing() {
  local candidate
  for candidate in "$@"; do
    if [[ -f "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

lib_source="$(find_first_existing "${lib_candidates[@]}")" || {
  echo "error: $lib_name not found under sdk_dir=$sdk_dir" >&2
  exit 1
}

cli_source="$(find_first_existing "${cli_candidates[@]}")" || {
  echo "error: plasmite CLI not found under sdk_dir=$sdk_dir" >&2
  exit 1
}

dest_dir="$NODE_DIR/native/$platform"
rm -rf "$dest_dir"
mkdir -p "$dest_dir"
cp "$addon_path" "$dest_dir/index.node"
cp "$lib_source" "$dest_dir/$lib_name"
cp "$cli_source" "$dest_dir/$cli_name"
chmod +x "$dest_dir/$cli_name"

# Remove local symbols from the npm copies. Leave the SDK artifacts available
# for profiling. Stripping a Mach-O file invalidates its ad hoc signature.
case "$(uname -s):$(uname -m):$platform" in
  Darwin:*:darwin-*)
    for artifact in "$dest_dir/index.node" "$dest_dir/$lib_name" "$dest_dir/$cli_name"; do
      strip -x "$artifact"
      codesign --force --sign - "$artifact"
    done
    ;;
  Linux:aarch64:linux-arm64|Linux:x86_64:linux-x64)
    strip --strip-unneeded "$dest_dir/index.node" "$dest_dir/$lib_name" "$dest_dir/$cli_name"
    ;;
esac

echo "ok: packaged node native artifacts into $dest_dir"
