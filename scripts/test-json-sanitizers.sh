#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "JSON sanitizer tests require Linux so Clang sanitizer runtimes can be linked." >&2
  exit 2
fi

command -v clang >/dev/null || {
  echo "JSON sanitizer tests require clang." >&2
  exit 2
}

echo "JSON sanitizer environment:"
rustc -Vv
clang --version

export CC=clang
export RUSTFLAGS="-C linker=clang -C link-arg=-fsanitize=address,undefined"
export ASAN_OPTIONS="detect_leaks=1:halt_on_error=1"
export UBSAN_OPTIONS="halt_on_error=1:print_stacktrace=1"

# Exercise both debug and optimized C parser builds.
for optimization in 0 2; do
  echo "JSON sanitizers with C optimization -O$optimization:"
  export CFLAGS="-O$optimization -fsanitize=address,undefined -fno-omit-frame-pointer"
  cargo test view:: --lib
  cargo test abi::tests --lib

  echo "Public C ABI sanitizer harness:"
  cargo build --lib
  ./scripts/abi_adversarial.sh
done
