#!/usr/bin/env python3
"""Report Callgrind instruction counts for Plasmite's JSON and Lite3 codecs."""

import argparse
import base64
import json
from pathlib import Path
import subprocess
import tempfile

from bench_local_load import fixture_file
from performance.load_schedule import PORTABLE_FIXTURES, reading


ITERATIONS = 100


def fixture_value(name):
    if name == "small-json":
        return reading(0)
    _, source = fixture_file(name)
    if name == "agent-diff":
        return {"id": 0, "path": "service/checks.py", "diff": source.decode("utf-8")}
    return {"id": 0, "encoding": "base64", "bytes": base64.b64encode(source).decode("ascii")}


def collect(binary, operation, fixture, profile):
    subprocess.run([
        "valgrind", "--tool=callgrind", "--collect-atstart=no",
        "--toggle-collect=plasmite_counted_operation", f"--callgrind-out-file={profile}",
        binary, operation, fixture, str(ITERATIONS),
    ], check=True)
    lines = profile.read_text(encoding="utf-8").splitlines()
    if "events: Ir" not in lines:
        raise ValueError("Callgrind did not report the instruction event")
    totals = [int(line.split()[1]) for line in lines if line.startswith("totals: ")]
    if len(totals) != 1 or totals[0] <= 0:
        raise ValueError("Callgrind did not count the selected function")
    return totals[0] / ITERATIONS


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="release bench_instructions executable")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="plasmite-callgrind-") as temp:
        root = Path(temp)
        print("| Portable workload | JSON → Lite3 | Lite3 → JSON |")
        print("| --- | ---: | ---: |")
        for name in PORTABLE_FIXTURES:
            fixture = root / f"{name}.json"
            fixture.write_text(json.dumps(fixture_value(name), separators=(",", ":")), encoding="utf-8")
            encoded, decoded = (
                collect(args.binary.resolve(), operation, fixture, root / f"{name}-{operation}.out")
                for operation in ("encode", "decode")
            )
            print(f"| {name} | {encoded:,.0f} | {decoded:,.0f} |", flush=True)


if __name__ == "__main__":
    main()
