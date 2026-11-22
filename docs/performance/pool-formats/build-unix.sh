#!/usr/bin/env bash
# Build the source snapshots into separate release binaries and Python packages.
set -euo pipefail
bench_root="$(cd "${1:?usage: build-unix.sh BUILDS [LANE ...]}" && pwd)"
shift
if [ "$#" -eq 0 ]; then
  set -- 1.3 binary text
fi
bench_python="${BENCH_PYTHON:-python3}"
bench_include=${BENCH_INCLUDE:-$("$bench_python" -c "import sysconfig; print(sysconfig.get_path('include'))")}
test -f "$bench_include/Python.h"
arch_include=()
if [ -n "${BENCH_ARCH_INCLUDE:-}" ]; then
  arch_include=(-I"$BENCH_ARCH_INCLUDE")
fi
for lane in "$@"; do
  source_dir="$bench_root/$lane"
  (
    cd "$source_dir"
    cargo build --locked --release --lib --bin plasmite
    if [ "$lane" != 1.3 ]; then
      bash scripts/stage_versioned_library.sh target/release
      case "$(uname -s)" in
        Darwin) linker=(-bundle -undefined dynamic_lookup); libraries=();;
        Linux) linker=(-shared -fPIC); libraries=(-ldl);;
        *) exit 2;;
      esac
      cc -O3 "${linker[@]}" -DPy_LIMITED_API=0x030b0000 -I"$bench_include" "${arch_include[@]}" -Iinclude \
        bindings/python/native/views.c "${libraries[@]}" \
        -o bindings/python/plasmite/_views_native.abi3.so
    fi
  )
done
