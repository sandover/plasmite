#!/usr/bin/env bash
# Purpose: Build and smoke-test Python wheel artifacts with bundled native assets.
# Exports: N/A (script entry point).
# Role: CI/local guardrail for Python packaging install-time behavior.
# Invariants: Uses a clean virtual environment for wheel install checks.
# Invariants: Verifies import + bundled CLI execution and secure server restart from the wheel.
# Invariants: Requires uv for deterministic Python environment/package operations.

set -euo pipefail

sdk_dir=
manylinux_platform=
while [[ $# -gt 0 ]]; do
  case "$1" in
    --sdk-dir)
      sdk_dir="${2:?--sdk-dir requires a directory}"
      ;;
    --manylinux-platform)
      manylinux_platform="${2:?--manylinux-platform requires a tag}"
      ;;
    *)
      echo "usage: $0 [--sdk-dir DIR] [--manylinux-platform TAG]" >&2
      exit 2
      ;;
  esac
  shift 2
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$ROOT/scripts/normalize_sdk_layout.sh"
mkdir -p "$ROOT/.scratch"
WORKDIR="$(mktemp -d "$ROOT/.scratch/python-wheel-smoke.XXXXXX")"
cleanup_workdir() {
  local exit_status=$?
  if [[ "$exit_status" -eq 0 ]]; then
    rm -rf "$WORKDIR"
  fi
}
trap cleanup_workdir EXIT
export UV_CACHE_DIR="${UV_CACHE_DIR:-$WORKDIR/uv-cache}"
HAS_RG=0
if command -v rg >/dev/null 2>&1; then
  HAS_RG=1
fi

if ! command -v uv >/dev/null 2>&1; then
  echo "error: uv is required for python_wheel_smoke.sh." >&2
  echo "hint: install uv and rerun (brew install uv)." >&2
  exit 2
fi
WHEEL_SMOKE_PYTHON="$(command -v python || command -v python3 || true)"
if [[ -z "$WHEEL_SMOKE_PYTHON" ]]; then
  echo "error: Python 3 is required for python_wheel_smoke.sh." >&2
  exit 2
fi

build_env="$WORKDIR/build-env"
install_env="$WORKDIR/install-env"
release_dir="$ROOT/target/release"

activate_venv() {
  local venv_dir="$1"
  local activate_sh="$venv_dir/bin/activate"
  if [[ ! -f "$activate_sh" ]]; then
    activate_sh="$venv_dir/Scripts/activate"
  fi
  if [[ ! -f "$activate_sh" ]]; then
    echo "error: virtualenv activation script not found under '$venv_dir'." >&2
    exit 1
  fi
  # shellcheck disable=SC1090
  source "$activate_sh"
}

resolve_sdk_dir() {
  if [[ -n "$sdk_dir" ]]; then
    plasmite_normalize_sdk_dir "$sdk_dir" "$WORKDIR/sdk-from-arg" "Python smoke SDK"
    return 0
  fi

  if [[ ! -d "$release_dir" ]]; then
    echo "error: release directory not found: $release_dir" >&2
    echo "hint: run 'cargo build --release' before python wheel smoke." >&2
    exit 1
  fi

  local normalized_release_sdk
  if ! normalized_release_sdk="$(plasmite_normalize_sdk_dir "$release_dir" "$WORKDIR/sdk" "Python smoke release SDK")"; then
    echo "hint: build release artifacts that produce libplasmite before python wheel smoke." >&2
    exit 1
  fi

  echo "$normalized_release_sdk"
}

SDK_DIR="$(resolve_sdk_dir)"
SDK_DIR="$(cd "$SDK_DIR" && pwd)"
if command -v cygpath >/dev/null 2>&1; then
  sdk_option="--global-option=--sdk-dir=$(cygpath -m "$SDK_DIR")"
else
  sdk_option="--global-option=--sdk-dir=$SDK_DIR"
fi

wheel_has_member() {
  local wheel="$1"
  local pattern="$2"
  local members
  members="$("$WHEEL_SMOKE_PYTHON" -m zipfile -l "$wheel")"
  if [[ "$HAS_RG" -eq 1 ]]; then
    rg -q "$pattern" <<<"$members"
  else
    grep -Eq "$pattern" <<<"$members"
  fi
}

# Build every wheel from the published source archive, outside the checkout.
# CPython 3.11+ shares abi3; 3.10 needs its own buffer-protocol extension.
# The explicit ctypes wheel also serves PyPy and free-threaded Python.
mkdir -p "$WORKDIR/sdist" "$ROOT/bindings/python/dist"
rm -f "$ROOT"/bindings/python/dist/*.whl "$ROOT"/bindings/python/dist/*.tar.gz
variants=(abi3 cp310 fallback)
abi3_python=3.11
if [[ "$("$WHEEL_SMOKE_PYTHON" -c 'import sysconfig; print(sysconfig.get_platform())' | tr -d '\r')" == win-arm64 ]]; then
  # Use the native interpreter selected by the runner for these two wheels.
  abi3_python="$("$WHEEL_SMOKE_PYTHON" -c 'import sys; print(sys.executable)' | tr -d '\r')"
  variants=(abi3 fallback)
fi
uv build --sdist --python "$abi3_python" --config-setting="$sdk_option" \
  --out-dir "$WORKDIR/sdist" "$ROOT/bindings/python"
sdist_file="$(ls -1 "$WORKDIR"/sdist/*.tar.gz)"
cp "$sdist_file" "$ROOT/bindings/python/dist/"

for variant in "${variants[@]}"; do
  build_options=(--wheel)
  case "$variant" in
    abi3) build_python="$abi3_python"; expected_backend=native ;;
    cp310) build_python=3.10; expected_backend=native ;;
    fallback)
      build_python="$abi3_python"
      expected_backend=python
      build_options+=(--config-setting=--global-option=--without-native-views)
      ;;
  esac
  wheel_dir="$WORKDIR/wheels-$variant"
  uv build --python "$build_python" --config-setting="$sdk_option" \
    "${build_options[@]}" --out-dir "$wheel_dir" "$sdist_file"
  wheel_file="$(ls -1 "$wheel_dir"/*.whl)"
  if [[ -n "$manylinux_platform" ]]; then
    uv venv "$build_env" --python 3.11 --cache-dir "$UV_CACHE_DIR" --allow-existing
    activate_venv "$build_env"
    uv pip install --cache-dir "$UV_CACHE_DIR" 'auditwheel==6.8.2' 'patchelf==0.19.1.0'
    auditwheel repair --plat "$manylinux_platform" --only-plat \
      --wheel-dir "$WORKDIR/repaired-$variant" "$wheel_file"
    deactivate
    wheel_file="$(ls -1 "$WORKDIR/repaired-$variant"/*.whl)"
  fi
  cp "$wheel_file" "$ROOT/bindings/python/dist/"
  wheel_has_member "$wheel_file" 'plasmite/_native/(plasmite2\.dll|libplasmite\.(2\.dylib|so\.2))'
  wheel_has_member "$wheel_file" 'plasmite/_native/plasmite(\.exe)?'
  uv run --no-project --python "$build_python" --with packaging \
    python "$ROOT/scripts/verify_python_wheel_platform.py" "$wheel_file" "$SDK_DIR"
  uv venv "$install_env-$variant" --python "$build_python" --cache-dir "$UV_CACHE_DIR"
  activate_venv "$install_env-$variant"
  uv pip install --cache-dir "$UV_CACHE_DIR" "$wheel_file"
  unset PLASMITE_LIB_DIR DYLD_LIBRARY_PATH LD_LIBRARY_PATH
  EXPECTED_VIEW_BACKEND="$expected_backend" python - <<'PY'
import gc
import os
from tempfile import TemporaryDirectory
from plasmite import Client, Message, Receipt
from plasmite._views import VIEW_BACKEND

assert VIEW_BACKEND == os.environ["EXPECTED_VIEW_BACKEND"], VIEW_BACKEND
with TemporaryDirectory() as directory, Client(directory) as client:
    with client.open("wheel-smoke", create=True) as pool:
        sent = pool.feed({"wheel": True, "values": [1, 2, 3]}, ["package"])
        with pool.fetch(since=sent.seq) as reader:
            received = next(reader)
        assert type(sent) is Receipt and type(received) is Message
        assert (sent.seq, sent.time) == (received.seq, received.time)
        assert received.data["wheel"] and received.tags == ["package"]
        assert received.data is received.data
        child, envelope = received.data["values"], received.json
        copied = pool.feed(received)
        with pool.fetch(since=copied.seq) as reader:
            assert next(reader).data == received.data
        native = pool.feed({"integer": (1 << 63) - 1, "bytes": b"copy"}, ["nul\0tag"])
        with pool.fetch(since=native.seq) as reader:
            produced = next(reader)
        assert produced.data == {"integer": (1 << 63) - 1, "bytes": b"copy"}
        assert produced.tags == ["nul\0tag"]
        with pool.fetch(since=produced.seq) as stream:
            forwarded = pool.feed(produced)
            assert [item.seq for item in stream] == [produced.seq]
        with pool.fetch(after=produced.seq) as reader:
            message = next(reader)
            assert message.seq == forwarded.seq and message.time == forwarded.time
            assert message.data == produced.data and message.tags == produced.tags
        del received
    gc.collect()
    assert list(child) == [1, 2, 3] and len(envelope) > 0
print("python-wheel-native-roundtrip-and-view-ok")
PY
  plasmite --version >/dev/null
  pls --version >/dev/null
  if [[ "$variant" == abi3 ]]; then
    BUNDLED_CLI="$(python -c 'from plasmite._cli import _bundled_cli_path; print(_bundled_cli_path())' | tr -d '\r')"
    python "$ROOT/scripts/packaged_serve_smoke.py" --cli "$BUNDLED_CLI" --scratch "$WORKDIR"
    python "$ROOT/scripts/packaged_serve_smoke.py" --python-module --scratch "$WORKDIR"
    version="$(plasmite --version | tr -d '\r')"
    [[ "$version" == 'plasmite '* ]]
    python "$ROOT/scripts/package_runner_smoke.py" uvx "$wheel_file" "${version#plasmite }"
  fi
  deactivate
done

echo "[smoke] Python wheel install and runtime checks passed for: ${variants[*]}"
