#!/usr/bin/env bash
# Purpose: Exercise fail-closed release target manifest validation.
# Role: Deterministic fixture test for malformed and unsupported target data.

set -euo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$root_dir/release/targets.json"
validator="$root_dir/scripts/validate_release_targets.sh"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

"$validator" "$manifest" >/dev/null

field="$root_dir/scripts/release_target_field.sh"
[[ "$("$field" x86_64-pc-windows-msvc build_sdk)" == false ]]
[[ "$("$field" aarch64-pc-windows-msvc build_sdk)" == true ]]
if "$field" unknown-target build_sdk >/dev/null 2>&1; then
  echo "error: lookup accepted an unknown target" >&2
  exit 1
fi

expect_invalid() {
  local name="$1"
  local filter="$2"
  local fixture="$tmp_dir/$name.json"
  jq "$filter" "$manifest" >"$fixture"
  if "$validator" "$fixture" >/dev/null 2>&1; then
    echo "error: validator accepted invalid fixture: $name" >&2
    exit 1
  fi
}

expect_invalid duplicate-target '.targets += [.targets[0]]'
expect_invalid missing-runner 'del(.targets[0].runner)'
expect_invalid unsupported-homebrew '(.targets[] | select(.rust_target == "x86_64-pc-windows-msvc").channels.homebrew) = "official"'
expect_invalid armv7-npm '(.targets[] | select(.rust_target == "armv7-unknown-linux-gnueabihf").channels.npm) = "preview"'
expect_invalid armv7-preview-packages '(.targets[] | select(.rust_target == "armv7-unknown-linux-gnueabihf").stage_packages) = true'
expect_invalid arm64-invalid-stage '(.targets[] | select(.rust_target == "aarch64-unknown-linux-gnu").stage_packages) = "true"'
expect_invalid arm64-wheel '(.targets[] | select(.rust_target == "aarch64-unknown-linux-gnu").upload_wheel) = false'
expect_invalid newer-arm64-runner '(.targets[] | select(.rust_target == "aarch64-unknown-linux-gnu").runner) = "ubuntu-24.04-arm"'
expect_invalid windows-arm64-wheel '(.targets[] | select(.rust_target == "aarch64-pc-windows-msvc").upload_wheel) = false'
expect_invalid windows-arm64-runner '(.targets[] | select(.rust_target == "aarch64-pc-windows-msvc").runner) = "windows-latest"'
expect_invalid windows-arm64-sdk-missing '(.targets[] | select(.rust_target == "aarch64-pc-windows-msvc")) |= (.build_sdk = false)'
expect_invalid newer-x86-runner '(.targets[] | select(.rust_target == "x86_64-unknown-linux-gnu").runner) = "ubuntu-latest"'

matrix="$("$root_dir/scripts/render_release_matrix.sh" "$manifest")"
[[ "$(jq -r '. | length' <<<"$matrix")" == 7 ]]
for platform in linux_arm64 windows_arm64; do
  native="$(jq -ce --arg platform "$platform" '.[] | select(.sdk_platform == $platform)' <<<"$matrix")"
  [[ "$(jq -r '.sdk and (.stage_packages | not) and .build_node and .build_python and (.upload_sdist | not) and .upload_wheel' <<<"$native")" == true ]]
  jq -e --arg platform "$platform" '
    .targets[] | select(.sdk_platform == $platform) |
    .channels | .github_sdk == "official" and .npm == "official" and .pypi == "official"
      and .homebrew == null and .cargo_binstall == null
  ' "$manifest" >/dev/null
done
armv7="$(jq -c '.[] | select(.target == "armv7-unknown-linux-gnueabihf")' <<<"$matrix")"
[[ "$(jq -r '.sdk and (.stage_packages | not) and (.build_node | not) and (.build_python | not) and (.upload_sdist | not) and (.upload_wheel | not)' <<<"$armv7")" == true ]]
[[ "$(jq -r '.[] | select(.target == "aarch64-unknown-linux-gnu") | .os' <<<"$matrix")" == ubuntu-22.04-arm ]]
[[ "$(jq -r '.[] | select(.target == "armv7-unknown-linux-gnueabihf") | .armv7_cross' <<<"$matrix")" == true ]]
[[ "$(jq -r '.[] | select(.target == "x86_64-unknown-linux-gnu") | .build_python and .upload_sdist and .upload_wheel and .build_node' <<<"$matrix")" == true ]]
[[ "$(jq -r '.[] | select(.target == "x86_64-pc-windows-msvc") | .build_python and .upload_wheel and .build_node' <<<"$matrix")" == true ]]
preview_sdks="$("$root_dir/scripts/release_channel_targets.sh" github_sdk preview sdk_platform | sort)"
[[ "$preview_sdks" == linux_armv7 ]]

"$root_dir/scripts/test_release_workflow_safety.sh"
"$root_dir/scripts/test_homebrew_publication.sh"

echo "release target validator fixtures ok"
