#!/usr/bin/env bash
# Purpose: Verify pool-format compatibility across CLI and language bindings.
# Key exports: N/A (script entry point).
# Role: Guardrail smoke test that catches stale artifact/version mismatch early.
# Invariants: Uses only workspace-local temp state under .scratch/.
# Invariants: Checks the plaintext guide in the pool shared across bindings.
# Notes: Default mode checks local debug artifacts; tarball mode checks release SDK layout.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LIB_DIR="$ROOT/target/debug"
mkdir -p "$ROOT/.scratch"
WORKDIR="$(mktemp -d "$ROOT/.scratch/cross-artifact.XXXXXX")"
trap 'rm -rf "$WORKDIR"' EXIT
HAS_RG=0
if command -v rg >/dev/null 2>&1; then
  HAS_RG=1
fi

stream_matches() {
  local pattern="$1"
  if [[ "$HAS_RG" -eq 1 ]]; then
    rg -q "$pattern"
  else
    grep -Eq "$pattern"
  fi
}

require_file() {
  local path="$1"
  if [[ ! -f "$path" ]]; then
    echo "required file missing: $path"
    exit 1
  fi
}

smoke_release_tarball() {
  local tarball="$1"
  local target="${2:-}"
  local extract_dir="$WORKDIR/release-sdk"
  mkdir -p "$extract_dir"
  tar -C "$extract_dir" -xzf "$tarball"

  require_file "$extract_dir/bin/plasmite"
  require_file "$extract_dir/bin/pls"
  require_file "$extract_dir/include/plasmite.h"
  require_file "$extract_dir/lib/pkgconfig/plasmite.pc"

  local shared_lib=""
  if [[ -f "$extract_dir/lib/libplasmite.2.dylib" ]]; then
    shared_lib="$extract_dir/lib/libplasmite.2.dylib"
    local dylib_id
    dylib_id="$(otool -D "$shared_lib" | sed -n '2p' | xargs)"
    if [[ "$dylib_id" != "@rpath/libplasmite.2.dylib" ]]; then
      echo "unexpected dylib install_name: $dylib_id"
      exit 1
    fi
  elif [[ -f "$extract_dir/lib/libplasmite.so.2" ]]; then
    shared_lib="$extract_dir/lib/libplasmite.so.2"
    if command -v readelf >/dev/null 2>&1; then
      if ! readelf -d "$shared_lib" | stream_matches 'SONAME.*\[libplasmite\.so\.2\]'; then
        echo "missing or unstable SONAME on $shared_lib"
        exit 1
      fi
    fi
  else
    echo "release SDK missing shared library"
    exit 1
  fi

  local pkg_config_flags=""
  if command -v pkg-config >/dev/null 2>&1; then
    PKG_CONFIG_PATH="$extract_dir/lib/pkgconfig" pkg-config --modversion plasmite >/dev/null
    pkg_config_flags="$(PKG_CONFIG_PATH="$extract_dir/lib/pkgconfig" pkg-config --cflags --libs plasmite)"
  else
    # Keep local smoke usable on minimal environments that lack pkg-config.
    if [[ "$HAS_RG" -eq 1 ]]; then
      rg -q '^Name: plasmite$' "$extract_dir/lib/pkgconfig/plasmite.pc"
      rg -q '^Libs: .* -l(plasmite\.2|:libplasmite\.so\.2)$' "$extract_dir/lib/pkgconfig/plasmite.pc"
      rg -q '^Cflags: (-I|.* -I)' "$extract_dir/lib/pkgconfig/plasmite.pc"
    else
      grep -Eq '^Name: plasmite$' "$extract_dir/lib/pkgconfig/plasmite.pc"
      grep -Eq '^Libs: .* -l(plasmite\.2|:libplasmite\.so\.2)$' "$extract_dir/lib/pkgconfig/plasmite.pc"
      grep -Eq '^Cflags: (-I|.* -I)' "$extract_dir/lib/pkgconfig/plasmite.pc"
    fi
  fi
  if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
    local machine library_machine
    machine="$(readelf -h "$extract_dir/bin/plasmite" | sed -n 's/.*Machine:[[:space:]]*//p')"
    library_machine="$(readelf -h "$extract_dir/lib/libplasmite.so.2" | sed -n 's/.*Machine:[[:space:]]*//p')"
    [[ "$machine" == ARM && "$library_machine" == ARM ]] || {
      echo "expected ARMv7 CLI and library, got: $machine and $library_machine" >&2
      exit 1
    }
    for artifact in "$extract_dir/bin/plasmite" "$extract_dir/bin/pls" "$shared_lib"; do
      readelf -h "$artifact" | stream_matches 'Class:.*ELF32'
      readelf -h "$artifact" | stream_matches 'Flags:.*hard-float ABI'
    done
    readelf -l "$extract_dir/bin/plasmite" | stream_matches 'interpreter: /lib/ld-linux-armhf.so.3'
    qemu-arm -L /usr/arm-linux-gnueabihf -E "LD_LIBRARY_PATH=$extract_dir/lib" "$extract_dir/bin/plasmite" --version >/dev/null
    qemu-arm -L /usr/arm-linux-gnueabihf -E "LD_LIBRARY_PATH=$extract_dir/lib" "$extract_dir/bin/pls" --help >/dev/null
  else
    if [[ "$target" == "aarch64-unknown-linux-gnu" ]]; then
      for artifact in "$extract_dir/bin/plasmite" "$extract_dir/bin/pls" "$shared_lib"; do
        readelf -h "$artifact" | stream_matches 'Class:.*ELF64'
        readelf -h "$artifact" | stream_matches 'Machine:.*AArch64'
      done
    fi
    "$extract_dir/bin/plasmite" --version >/dev/null
    "$extract_dir/bin/pls" --help >/dev/null
  fi

  if [[ "$shared_lib" == *.dylib ]]; then
    cat > "$WORKDIR/sdk-smoke.c" <<'C'
#include "plasmite.h"

int main(void) {
    return pls_abi_major() == PLS_ABI_MAJOR ? 0 : 1;
}
C
    if [[ -n "$pkg_config_flags" ]]; then
      python3 - "$WORKDIR/sdk-smoke.c" "$WORKDIR/sdk-smoke" "$pkg_config_flags" <<'PYTHON'
import shlex
import subprocess
import sys

source, output, flags = sys.argv[1:]
subprocess.run(["cc", source, *shlex.split(flags), "-o", output], check=True)
PYTHON
    else
      grep -Fq -- '-Wl,-rpath,${libdir}' "$extract_dir/lib/pkgconfig/plasmite.pc"
      cc -I"$extract_dir/include" -L"$extract_dir/lib" "-Wl,-rpath,$extract_dir/lib" \
        -lplasmite.2 "$WORKDIR/sdk-smoke.c" -o "$WORKDIR/sdk-smoke"
    fi
    env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "$WORKDIR/sdk-smoke"
  fi

  if [[ "$target" == "armv7-unknown-linux-gnueabihf" || "$target" == "aarch64-unknown-linux-gnu" ]]; then
    local compiler
    compiler=cc
    if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
      compiler=arm-linux-gnueabihf-gcc
    fi
    cat > "$WORKDIR/sdk-smoke.c" <<'C'
#include "plasmite.h"

int main(int argc, char **argv) {
    pls_client_t *client = 0;
    pls_error_t *error = 0;
    if (argc != 2 || pls_client_new(argv[1], &client, &error) != 0) {
        pls_error_free(error);
        return 1;
    }
    pls_client_free(client);
    return 0;
}
C
    local compiler_flags=()
    if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
      compiler_flags=(-march=armv7-a -mfpu=vfpv3-d16 -mfloat-abi=hard)
    fi
    "$compiler" "${compiler_flags[@]}" -I "$extract_dir/include" "$WORKDIR/sdk-smoke.c" \
      -L "$extract_dir/lib" -l:libplasmite.so.2 -o "$WORKDIR/sdk-smoke"
    if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
      qemu-arm -L /usr/arm-linux-gnueabihf -E "LD_LIBRARY_PATH=$extract_dir/lib" "$WORKDIR/sdk-smoke" "$WORKDIR"
    else
      LD_LIBRARY_PATH="$extract_dir/lib" "$WORKDIR/sdk-smoke" "$WORKDIR"
    fi
  fi
  local -a lifecycle_options=()
  if [[ "$target" == "armv7-unknown-linux-gnueabihf" ]]; then
    lifecycle_options=(--armv7-sysroot /usr/arm-linux-gnueabihf)
  fi
  python3 "$ROOT/scripts/packaged_serve_smoke.py" \
    --cli "$extract_dir/bin/plasmite" --scratch "$WORKDIR/serve-smoke" "${lifecycle_options[@]}"
  echo "[smoke] release tarball SDK layout ok: $tarball"
}

if [[ $# -gt 0 ]]; then
  smoke_release_tarball "$1" "${2:-}"
  exit 0
fi

sdk_dir="$WORKDIR/sdk"
source "$ROOT/scripts/normalize_sdk_layout.sh"
plasmite_normalize_sdk_dir "$LIB_DIR" "$sdk_dir" "development SDK" >/dev/null
if [[ "${RUNNER_OS:-}" == "macOS" || "$(uname -s)" == "Darwin" ]]; then
  export DYLD_LIBRARY_PATH="$sdk_dir/lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
else
  export LD_LIBRARY_PATH="$sdk_dir/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
export LIBRARY_PATH="$sdk_dir/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
export PLASMITE_LIB_DIR="$sdk_dir/lib"
export PLASMITE_BIN="$LIB_DIR/plasmite"
export GOCACHE="${GOCACHE:-$ROOT/.scratch/go-build}"
mkdir -p "$GOCACHE"

echo "[smoke] Go -> Node, CLI -> open Node stream, Node -> Python -> CLI"
POOL_DIR="$WORKDIR/pools"
(
  cd "$ROOT/bindings/go"
  PKG_CONFIG=/usr/bin/true \
    CGO_CFLAGS="-I$ROOT/include" \
    CGO_LDFLAGS="-L$sdk_dir/lib" \
    go run ./cmd/cookbook-smoke-fixture "$POOL_DIR" >/dev/null
)
head -n 1 "$POOL_DIR/cookbook-smoke.plasmite" | stream_matches '"format":"plasmite-text-2"'

(
  cd "$ROOT"
  node - "$POOL_DIR" <<'JS'
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { Client } = require("./bindings/node");
const poolDir = process.argv[2];
(async () => {
  const client = new Client(poolDir);
  const pool = await client.openPool("cookbook-smoke");
  try {
    const history = await pool.fetch({ since: 1n });
    const { value: seed } = await history.next();
    await history.return();
    assert.deepEqual(seed.data, { task: "resize", id: 1 });
    assert.deepEqual(seed.meta.tags, ["cookbook"]);
    const stream = await pool.follow();
    try {
      execFileSync(process.env.PLASMITE_BIN, [
        "--dir", poolDir, "feed", "cookbook-smoke", '{"writer":"cli"}', "--tag", "external",
      ], { timeout: 10000 });
      const message = await stream.read({ timeoutMs: 5000 });
      assert.equal(message.seq, 2);
      assert.deepEqual(message.data, { writer: "cli" });
      assert.deepEqual(message.meta.tags, ["external"]);
    } finally {
      await stream.return();
    }
    assert.equal((await pool.feed({ writer: "node" }, { tags: ["handoff"] })).seq, 3);
  } finally {
    pool.close();
    client.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
JS
)

PYTHONPATH="$ROOT/bindings/python" python3 - "$POOL_DIR" <<'PYTHON'
import json
import os
import subprocess
import sys
from plasmite import Client

pool_dir = sys.argv[1]
with Client(pool_dir) as client, client.open("cookbook-smoke") as pool:
    with pool.fetch(since=3) as reader:
        message = next(reader)
    assert message.data == {"writer": "node"}
    assert message.tags == ["handoff"]
    assert pool.feed({"writer": "python"}, ["handoff"]).seq == 4

out = subprocess.check_output(
    [os.environ["PLASMITE_BIN"], "--dir", pool_dir, "fetch", "cookbook-smoke", "4", "--format", "json"],
    timeout=10,
)
message = json.loads(out)
assert message["seq"] == 4
assert message["data"] == {"writer": "python"}
assert message["meta"]["tags"] == ["handoff"]
PYTHON

echo "[smoke] complete"
