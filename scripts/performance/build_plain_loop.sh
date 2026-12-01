#!/usr/bin/env bash
# Compile the three Unix workers against one already-built release.
set -euo pipefail
if [[ $# -ne 4 ]]; then
  echo "usage: $0 legacy|candidate RELEASE_SOURCE LIBRARY_DIR WORKER_DIR" >&2
  exit 2
fi
role="$1"
checkout="$(cd "$2" && pwd)"
library="$(cd "$3" && pwd)"
mkdir -p "$4"
output="$(cd "$4" && pwd)"
source_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
vendor="$(cd "$source_dir/../../vendor/yyjson" && pwd)"
deps="$checkout/target/release/deps"
case "$role" in
  legacy)
    rust_flags=(--cfg plain_legacy)
    c_flags=(-DPLAIN_LEGACY)
    go_backend=legacy
    ;;
  candidate)
    rust_flags=()
    c_flags=()
    go_backend=current
    ;;
  *) echo "choose legacy or candidate" >&2; exit 2;;
esac

set -- "$deps"/libserde_json-*.rlib
if [[ $# -ne 1 || ! -f "$1" ]]; then
  echo "build the release first and use a directory with one serde_json rlib" >&2
  exit 2
fi
rustc --edition 2024 -C opt-level=3 "${rust_flags[@]}" -L "dependency=$deps" \
  --extern "plasmite=$deps/libplasmite.rlib" --extern "serde_json=$1" \
  "$source_dir/plain_loop.rs" -o "$output/plain-rust"
cc -O3 "${c_flags[@]}" -I "$checkout/include" -I "$vendor" \
  "$source_dir/plain_loop.c" "$vendor/yyjson.c" -L "$library" -lplasmite -o "$output/plain-c"
(
  cd "$checkout/bindings/go"
  PKG_CONFIG=/usr/bin/true CGO_CFLAGS="-I$checkout/include" CGO_LDFLAGS="-L$library" \
    CGO_LDFLAGS_ALLOW='-l:libplasmite\.so\.2' \
    go build -o "$output/plain-go" \
      "$source_dir/plain_loop_go_common.go" "$source_dir/plain_loop_go_$go_backend.go"
)
