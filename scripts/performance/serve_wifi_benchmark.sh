#!/usr/bin/env bash
set -eu
umask 077
plasmite=$1
shift
read -r mac _ pi _ <<<"${SSH_CONNECTION:?}"
python3 - "$mac" "$pi" <<'PY'
import ipaddress
import sys

networks = [ipaddress.ip_network(net) for net in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")]
for address in map(ipaddress.IPv4Address, sys.argv[1:]):
    if not any(address in network for network in networks):
        raise ValueError("use a private IPv4 route between the benchmark peers")
PY
dir=$(mktemp -d)
server=
cleanup() {
    if [ -n "$server" ]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf -- "$dir"
}
trap cleanup EXIT
export HOME="$dir"
export XDG_CONFIG_HOME="$dir/config"
cd "$dir"
mkdir pools
for name in "$@"; do
    "$plasmite" --dir pools pool create --size 16M "$name" >/dev/null
done
"$plasmite" --dir pools serve "https://$pi:9743" --bind 127.0.0.1:0 \
    --remote-bind "$pi:0" "--udp=$pi:0" --udp-follow --ready-file ready >server.log 2>&1 &
server=$!
for _ in {1..100}; do
    if grep -q '^UDP input:' server.log && test -s ready; then break; fi
    if ! kill -0 "$server" 2>/dev/null; then cat server.log >&2; exit 1; fi
    sleep 0.1
done
"$plasmite" --dir pools access invite wifi-benchmark --format json >invite.json
python3 - "$pi" "$plasmite" <<'PY'
import hashlib
import json
from pathlib import Path
import platform
import re
import subprocess
import sys

address, binary = sys.argv[1:]
udp = re.search(r"^UDP input: [^ ]+:([0-9]+) ", Path("server.log").read_text(), re.M)
print(json.dumps({
    "https": f"https://{address}:" + Path("ready").read_text().strip().rsplit(":", 1)[1],
    "udp": f"udp://{address}:" + udp[1],
    "access_key": json.loads(Path("invite.json").read_text())["access_key"],
    "binary_sha256": hashlib.sha256(Path(binary).read_bytes()).hexdigest(),
    "version": subprocess.check_output([binary, "--version"], text=True).strip(),
    "os": platform.platform(),
    "model": Path("/proc/device-tree/model").read_bytes().rstrip(b"\0").decode(),
}), flush=True)
PY
read -r -t 240 _ <&3 || true
