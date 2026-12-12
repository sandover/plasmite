#!/usr/bin/env bash
# Purpose: Validate human-authored distribution target lists against the manifest.
# Role: Prevent support-tier prose from drifting from release automation.

set -euo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$root_dir/release/targets.json"
document="$root_dir/docs/record/distribution.md"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

jq -r '
  .targets[]
  | select([.channels[]] | any(. == "official"))
  | .rust_target
' "$manifest" | sort -u >"$tmp_dir/manifest-official"

awk '
  /^Official platforms:/ { capture=1; next }
  /^Not currently targeted:/ { capture=0 }
  capture { print }
' "$document" |
  grep -o '`[^`]*`' |
  tr -d '`' |
  grep -E '^[A-Za-z0-9_]+-[A-Za-z0-9_]+-[A-Za-z0-9_-]+$' |
  sort -u >"$tmp_dir/docs-official"

jq -r '
  .targets[]
  | select(.channels.github_sdk != null)
  | "\(.sdk_platform) \(.channels.github_sdk)"
' "$manifest" | sort >"$tmp_dir/manifest-sdk"

awk -F'|' '
  $2 ~ /^ GitHub release archive / {
    if (!match($3, /plasmite_<version>_[a-z0-9_]+\.tar\.gz/)) exit 1
    platform = substr($3, RSTART, RLENGTH)
    sub(/^plasmite_<version>_/, "", platform)
    sub(/\.tar\.gz$/, "", platform)
    gsub(/[ `]/, "", $6)
    print platform, $6
  }
' "$document" | sort >"$tmp_dir/docs-sdk"

"$root_dir/scripts/release_channel_targets.sh" cargo_binstall preview rust_target |
  sort -u >"$tmp_dir/manifest-binstall"
grep '^| cargo-binstall.*`preview`' "$document" |
  grep -o '`[^`]*`' |
  tr -d '`' |
  grep -E '^[A-Za-z0-9_]+-[A-Za-z0-9_]+-[A-Za-z0-9_-]+$' |
  sort -u >"$tmp_dir/docs-binstall"

if ! diff -u "$tmp_dir/manifest-official" "$tmp_dir/docs-official"; then
  echo "error: official platform list contradicts release/targets.json" >&2
  exit 1
fi
if ! diff -u "$tmp_dir/manifest-sdk" "$tmp_dir/docs-sdk"; then
  echo "error: GitHub SDK archive names or tiers contradict release/targets.json" >&2
  exit 1
fi
if ! diff -u "$tmp_dir/manifest-binstall" "$tmp_dir/docs-binstall"; then
  echo "error: cargo-binstall preview list contradicts release/targets.json" >&2
  exit 1
fi

# The npm file list determines which native directories reach users.
jq -r '.targets[] | select(.channels.npm != null) | "native/\(.node_platform)/**"' "$manifest" |
  sort >"$tmp_dir/manifest-node"
jq -r '.files[] | select(startswith("native/"))' "$root_dir/bindings/node/package.json" |
  sort >"$tmp_dir/package-node"
diff -u "$tmp_dir/manifest-node" "$tmp_dir/package-node"

echo "distribution targets ok"
