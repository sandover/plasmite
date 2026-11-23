#!/usr/bin/env bash
# Purpose: Render the GitHub Actions build matrix from release/targets.json.
# Role: Keep workflow target identity derived from the canonical manifest.

set -euo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="${1:-$root_dir/release/targets.json}"

"$root_dir/scripts/validate_release_targets.sh" "$manifest" >/dev/null
jq -c '[
  .targets[] | select(.build_sdk or .upload_sdist or .upload_wheel or .channels.npm != null) | {
    os: .runner,
    target: .rust_target,
    sdk_platform,
    node_platform,
    sdk: .build_sdk,
    upload_sdist,
    upload_wheel,
    stage_packages: (.stage_packages // false),
    build_node: (.channels.npm != null),
    build_python: (.upload_sdist or .upload_wheel),
    armv7_cross: (.rust_target == "armv7-unknown-linux-gnueabihf")
  }
]' "$manifest"
