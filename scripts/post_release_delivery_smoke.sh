#!/usr/bin/env bash
# Purpose: Validate released package delivery and minimal runtime behavior across channels.
# Key inputs: --version, --channels, --max-wait-minutes.
# Role: Deterministic post-release smoke runner for local use and workflow dispatch.
# Invariants: Required registry channels (npm, pypi, crates) must pass or exit non-zero.
# Notes: Homebrew installation is checked separately on macOS by post-release-smoke.yml.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

usage() {
  cat <<'USAGE'
Usage: post_release_delivery_smoke.sh --version <X.Y.Z> [options]

Validate post-release install + minimal runtime behavior across delivery channels.

Options:
  --version <X.Y.Z>            Required release version (without leading v)
  --channels <csv>             Channels to check (default: manifest registry channels + crates)
  --max-wait-minutes <n>       Retry budget for propagation checks (default: 20)
  --list-channels              Print the derived default channels without installing
  -h, --help                   Show this help

Channels:
  npm       npm + pnpm install/runtime check (pnpm best-effort when unavailable)
  pypi      uv install/runtime check with Python 3.11 as the test interpreter
  crates    cargo install/runtime check (builds from source; slower)

PyPI checks need a published wheel for this host, or an installed system SDK.
Homebrew is checked separately by the workflow's macOS job.

Environment:
  PLASMITE_KEEP_SCRATCH=1      Preserve scratch workdirs/logs under .scratch/
USAGE
}

VERSION=""
CHANNELS=""
MAX_WAIT_MINUTES=20
LIST_CHANNELS=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --channels)
      CHANNELS="${2:-}"
      shift 2
      ;;
    --max-wait-minutes)
      MAX_WAIT_MINUTES="${2:-}"
      shift 2
      ;;
    --list-channels)
      LIST_CHANNELS=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "$CHANNELS" ]]; then
  manifest_channels="$(
    jq -r '
      [.targets[].channels
       | to_entries[]
       | select(.value == "official")
       | .key
       | select(. == "npm" or . == "pypi")]
      | unique
      | join(",")
    ' "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/release/targets.json"
  )"
  CHANNELS="${manifest_channels},crates"
fi

if [[ "$LIST_CHANNELS" == true ]]; then
  printf '%s\n' "$CHANNELS"
  exit 0
fi

if [[ -z "$VERSION" ]]; then
  echo "error: --version is required" >&2
  usage >&2
  exit 2
fi
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
  echo "error: --version must look like X.Y.Z (got '$VERSION')" >&2
  exit 2
fi
if ! [[ "$MAX_WAIT_MINUTES" =~ ^[0-9]+$ ]]; then
  echo "error: --max-wait-minutes must be an integer" >&2
  exit 2
fi

scratch_root=".scratch/post-release-smoke-$(date +%Y%m%d-%H%M%S)-$$"
mkdir -p "$scratch_root"

cleanup() {
  if [[ "${PLASMITE_KEEP_SCRATCH:-0}" == "1" ]]; then
    echo "scratch preserved at: $scratch_root"
    return
  fi
  rm -rf "$scratch_root"
}
trap cleanup EXIT

deadline_epoch="$(( $(date +%s) + MAX_WAIT_MINUTES * 60 ))"

is_required_channel() {
  case "$1" in
    npm|pypi|crates)
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

# Retry calls these checks conditionally, which disables Bash's errexit within
# them. Each setup, install, and runtime step must therefore propagate failure.
check_npm_channel() {
  if ! command -v npm >/dev/null 2>&1; then
    echo "[npm] npm is required" >&2
    return 1
  fi

  local npm_dir="$scratch_root/npm"
  rm -rf "$npm_dir" || return 1
  mkdir -p "$npm_dir" || return 1
  (
    cd "$npm_dir" || exit 1
    npm init -y >/dev/null 2>&1 || exit 1
    npm install --silent --no-audit --no-fund "plasmite@$VERSION" >/dev/null || exit 1
    actual="$(./node_modules/.bin/plasmite --version)" || exit 1
    [[ "$actual" == "plasmite $VERSION" ]] || exit 1
  ) || return 1

  if [[ "${VERSION%%.*}" -ge 2 ]]; then
    python "$script_dir/package_runner_smoke.py" npx "plasmite@$VERSION" "$VERSION" || return 1
  fi

  local -a pnpm_cmd=()
  if command -v pnpm >/dev/null 2>&1; then
    pnpm_cmd=(pnpm)
  elif command -v corepack >/dev/null 2>&1; then
    pnpm_cmd=(corepack pnpm)
  else
    echo "[npm] warning: pnpm/corepack unavailable; skipping pnpm leg"
    return 0
  fi

  local pnpm_dir="$scratch_root/pnpm"
  rm -rf "$pnpm_dir" || return 1
  mkdir -p "$pnpm_dir" || return 1
  (
    cd "$pnpm_dir" || exit 1
    npm init -y >/dev/null 2>&1 || exit 1
    "${pnpm_cmd[@]}" add "plasmite@$VERSION" >/dev/null || exit 1
    actual="$(./node_modules/.bin/plasmite --version)" || exit 1
    [[ "$actual" == "plasmite $VERSION" ]] || exit 1
  ) || return 1
}

check_pypi_channel() {
  if ! command -v uv >/dev/null 2>&1; then
    echo "[pypi] uv is required" >&2
    return 1
  fi
  local uv_cache_dir="$scratch_root/uv-cache"
  mkdir -p "$uv_cache_dir" || return 1
  local actual python_platform python_request=3.11
  if [[ "${OS:-}" == Windows_NT ]]; then
    python_platform="$(python -c 'import sysconfig; print(sysconfig.get_platform())' | tr -d '\r')" || return 1
    if [[ "$python_platform" == win-arm64 ]]; then
      python_request="$(python -c 'import sys; print(sys.executable)' | tr -d '\r')" || return 1
    fi
  fi
  actual="$(UV_CACHE_DIR="$uv_cache_dir" uv tool run --python "$python_request" --from "plasmite==$VERSION" plasmite --version)" || return 1
  [[ "$actual" == "plasmite $VERSION" ]] || return 1
  if [[ "${VERSION%%.*}" -ge 2 ]]; then
    python "$script_dir/package_runner_smoke.py" uvx "plasmite==$VERSION" "$VERSION" || return 1
  fi
}

check_crates_channel() {
  if ! command -v cargo >/dev/null 2>&1; then
    echo "[crates] cargo is required" >&2
    return 1
  fi
  local cargo_home="$scratch_root/cargo-home"
  local cargo_root="$scratch_root/cargo-root"
  mkdir -p "$cargo_home" "$cargo_root" || return 1
  CARGO_HOME="$cargo_home" cargo install plasmite --version "$VERSION" --locked --force --root "$cargo_root" >/dev/null || return 1
  local actual
  actual="$("$cargo_root/bin/plasmite" --version)" || return 1
  [[ "$actual" == "plasmite $VERSION" ]] || return 1
  if [[ "${VERSION%%.*}" -ge 2 ]]; then
    python "$script_dir/packaged_serve_smoke.py" --cli "$cargo_root/bin/plasmite" \
      --scratch "$scratch_root/crates-lifecycle" || return 1
  fi
}

run_channel_with_retry() {
  local channel="$1"
  local fn_name="$2"
  local attempt=1
  local delay=10

  while true; do
    echo "[$channel] attempt $attempt"
    local status=0
    if "$fn_name"; then
      status=0
    else
      status=$?
    fi

    if [[ $status -eq 0 ]]; then
      echo "[$channel] OK"
      return 0
    fi
    if [[ $status -eq 3 ]]; then
      echo "[$channel] SKIP"
      return 3
    fi

    local now
    now="$(date +%s)"
    if [[ $now -ge $deadline_epoch ]]; then
      echo "[$channel] FAIL (retry budget exhausted)" >&2
      return 1
    fi

    local remaining="$(( deadline_epoch - now ))"
    local sleep_for="$delay"
    if [[ $sleep_for -gt $remaining ]]; then
      sleep_for="$remaining"
    fi
    if [[ $sleep_for -le 0 ]]; then
      echo "[$channel] FAIL (no time remaining)" >&2
      return 1
    fi

    echo "[$channel] retrying in ${sleep_for}s"
    sleep "$sleep_for"
    attempt="$((attempt + 1))"
    if [[ $delay -lt 60 ]]; then
      delay="$((delay * 2))"
    fi
  done
}

validate_channel_name() {
  case "$1" in
    npm|pypi|crates)
      ;;
    *)
      echo "error: unknown channel '$1'" >&2
      exit 2
      ;;
  esac
}

IFS=',' read -r -a selected_channels <<< "$CHANNELS"
if [[ ${#selected_channels[@]} -eq 0 ]]; then
  echo "error: no channels selected" >&2
  exit 2
fi

summary_file="$scratch_root/summary.txt"
: > "$summary_file"
required_failures=0

for raw_channel in "${selected_channels[@]}"; do
  channel="$(echo "$raw_channel" | xargs)"
  if [[ -z "$channel" ]]; then
    continue
  fi
  validate_channel_name "$channel"

  fn="check_${channel}_channel"
  status=0
  if run_channel_with_retry "$channel" "$fn"; then
    status=0
  else
    status=$?
  fi

  if [[ $status -eq 0 ]]; then
    echo "$channel: PASS" >> "$summary_file"
    continue
  fi
  if [[ $status -eq 3 ]]; then
    echo "$channel: SKIP" >> "$summary_file"
    continue
  fi

  if is_required_channel "$channel"; then
    echo "$channel: FAIL (required)" >> "$summary_file"
    required_failures="$((required_failures + 1))"
  else
    echo "$channel: FAIL (advisory)" >> "$summary_file"
  fi
done

echo
echo "Post-release delivery smoke summary"
cat "$summary_file"

if [[ $required_failures -gt 0 ]]; then
  echo "error: $required_failures required channel(s) failed" >&2
  exit 1
fi

echo "All required channels passed."
