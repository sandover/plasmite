#!/usr/bin/env bash
# Build and check the Windows ARM64 candidates on a native CI runner.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
target=aarch64-pc-windows-msvc
test "$(node -p 'process.platform + "-" + process.arch')" = win32-arm64
test "$(python -c 'import sysconfig; print(sysconfig.get_platform())' | tr -d '\r')" = win-arm64
test "$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')" = "$target"
test "${VSCMD_ARG_TGT_ARCH:-}" = arm64
test "${VSCMD_ARG_HOST_ARCH:-}" = arm64
vc_bin="$(cygpath -u "$VCToolsInstallDir")/bin/Hostarm64/arm64"
test -x "$vc_bin/cl.exe"
export PATH="$vc_bin:$PATH"

echo "::group::ARM64 timing: build CLI and SDK"
bash scripts/build_release_artifacts.sh "$target"
built="$root/target/$target/release"
sdk_dir="$(cygpath -m "$built")"
export PLASMITE_LIB_DIR="$sdk_dir"
export PLASMITE_BIN="$sdk_dir/plasmite.exe"
echo "::endgroup::"
echo "::group::ARM64 timing: Rust smoke tests"
cargo test --release --locked --target "$target" --lib core::notify::windows::tests
cargo test --release --locked --target "$target" --bin plasmite serve_service::windows::tests -- --test-threads=1
cargo test --release --locked --target "$target" --test cli_pipes --test remote_integration -- --test-threads=1
echo "::endgroup::"
echo "::group::ARM64 timing: Python bindings tests"
(
  cd bindings/python
  python - "$sdk_dir" <<'PY'
import os
import sys
import unittest

with os.add_dll_directory(sys.argv[1]):
    unittest.main(module=None, argv=["unittest", "discover", "-s", "tests"])
PY
)
echo "::endgroup::"
echo "::group::ARM64 timing: Python wheel build and smoke"
bash scripts/python_wheel_smoke.sh --sdk-dir "$sdk_dir"
echo "::endgroup::"
echo "::group::ARM64 timing: Node addon build and tests"
(
  cd bindings/node
  npm ci
  npm run build:release -- --target "$target"
  npm run prepare-native -- --sdk-dir "$sdk_dir"
  npm run check:type-surface
  npm run typecheck
  node --test --test-concurrency=1 test/*.test.js
)

echo "::endgroup::"
echo "::group::ARM64 timing: stage SDK and packages"
output="$root/dist/windows-arm64-packages"
mkdir -p "$output" "$root/.scratch"
[[ -z "$(ls -A "$output")" ]]
scratch="$(mktemp -d "$root/.scratch/windows-arm64-sdk.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
sdk="$scratch/sdk"
mkdir -p "$sdk/bin" "$sdk/include" "$sdk/lib"
cp "$built/plasmite.exe" "$built/pls.exe" "$sdk/bin/"
cp "$built/plasmite2.dll" "$built/plasmite2.lib" "$sdk/lib/"
cp include/plasmite.h "$sdk/include/"
cp LICENSE THIRD_PARTY_NOTICES.md "$sdk/"
cp "$sdk/bin/plasmite.exe" "$output/"
tar -C "$sdk" -czf "$output/windows-arm64-sdk.tar.gz" .
cp bindings/python/dist/*-win_arm64.whl "$output/"
tarball="$(cd bindings/node && npm pack --ignore-scripts --silent --pack-destination "$(cygpath -m "$output")" | tr -d '\r')"
bash scripts/node_pack_smoke.sh "$output/$tarball"

echo "::endgroup::"
echo "::group::ARM64 timing: verify native package architecture and C ABI"
# Check the compiled architecture independently of the ARM64 interpreter.
python - "$sdk" "$root/bindings/node/native/win32-arm64" <<'PY'
import struct
import sys
from pathlib import Path

sdk, node = map(Path, sys.argv[1:])
for path in [sdk / "bin" / "plasmite.exe", sdk / "bin" / "pls.exe",
             sdk / "lib" / "plasmite2.dll", node / "index.node",
             node / "plasmite2.dll", node / "plasmite.exe"]:
    binary = path.read_bytes()
    assert binary[:2] == b"MZ", path
    offset = struct.unpack_from("<I", binary, 0x3c)[0]
    assert binary[offset:offset + 4] == b"PE\x00\x00", path
    assert struct.unpack_from("<H", binary, offset + 4)[0] == 0xaa64, path
PY
cat > "$scratch/check.c" <<'C'
#include "plasmite.h"

int main(void) {
    return pls_abi_major() == PLS_ABI_MAJOR ? 0 : 1;
}
C
(
  cd "$scratch"
  MSYS2_ARG_CONV_EXCL="*" cl.exe /nologo /I"$(cygpath -m "$sdk/include")" check.c \
    "$(cygpath -m "$sdk/lib/plasmite2.lib")" /Fe:check.exe
  PATH="$sdk/lib:$PATH" ./check.exe
)
echo "::endgroup::"
echo "::group::ARM64 timing: verify versions and record checksums"
read -r product version < <("$sdk/bin/plasmite.exe" --version | tr -d '\r')
[[ "$product" == plasmite && -n "$version" ]]
wheel=("$output"/plasmite-*-cp311-abi3-win_arm64.whl)
[[ "${#wheel[@]}" -eq 1 && -f "${wheel[0]}" ]]
(
  cd "$output"
  sha256sum plasmite.exe windows-arm64-sdk.tar.gz ./*.whl "./$tarball" > sha256sums.txt
  jq -n --arg source_sha "$(git -C "$root" rev-parse HEAD)" --arg version "$version" \
    --arg target "$target" '{source_sha: $source_sha, version: $version, target: $target}' > ci-build.json
)
echo "::endgroup::"
