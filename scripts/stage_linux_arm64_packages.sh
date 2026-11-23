#!/usr/bin/env bash
# Stage separately named Linux ARM64 packages after the wheel and addon builds.

set -euo pipefail
if [[ $# -ne 2 || "$(uname -s)-$(uname -m)" != Linux-aarch64 ]]; then
  echo 'usage on Linux ARM64: stage_linux_arm64_packages.sh <SDK directory> <output directory>' >&2
  exit 2
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
sdk="$(cd "$1" && pwd)"
mkdir -p "$2"
output="$(cd "$2" && pwd)"
[[ -z "$(ls -A "$output")" ]]
version="$("$sdk/bin/plasmite" --version)"
[[ "$version" == 'plasmite '* ]]
version="${version#plasmite }"

wheels=("$root"/bindings/python/dist/plasmite-*-manylinux_2_35_aarch64*.whl)
abi3=("$root"/bindings/python/dist/plasmite-*-cp311-abi3-*manylinux_2_35_aarch64*.whl)
[[ "${#abi3[@]}" -eq 1 && -f "${abi3[0]}" ]]
cp "${wheels[@]}" "$output/"
wheel="$output/$(basename "${abi3[0]}")"
tarball="$(cd "$root/bindings/node" && npm pack --ignore-scripts --silent --pack-destination "$output")"

"$root/scripts/node_pack_smoke.sh" "$output/$tarball"
python3 "$root/scripts/package_runner_smoke.py" uvx "$wheel" "$version"
python3 "$root/scripts/package_runner_smoke.py" npx "$output/$tarball" "$version"
(
  cd "$output"
  sha256sum ./*.whl "./$tarball" > sha256sums.txt
  jq -n --arg source_sha "$(git -C "$root" rev-parse HEAD)" --arg version "$version" \
    --arg target aarch64-unknown-linux-gnu \
    '{source_sha: $source_sha, version: $version, target: $target}' > ci-build.json
)
