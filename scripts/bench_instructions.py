#!/usr/bin/env python3
"""Report Callgrind instruction counts for checked JSON and local pool operations."""

import argparse
import base64
import json
from math import isfinite
from pathlib import Path
import subprocess
import tempfile

from bench_local_load import fixture_file
from performance.load_schedule import PORTABLE_FIXTURES, reading


ITERATIONS = 100
OPERATIONS = (
    ("encode", "Prepare JSON feed"),
    ("decode", "Export checked JSON data"),
    ("append", "Append a plaintext record"),
    ("replay", "Read a retained plaintext record"),
)


def fixture_value(name):
    if name in ("small-json", "tagged-json"):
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


def print_report(rows, baseline, threshold):
    if not baseline:
        print("**No comparison: showing candidate instruction counts**\n")
        print("| Workload | Operation | Instructions |")
        print("| --- | --- | ---: |")
        for name, label, _, candidate in rows:
            print(f"| {name} | {label} | {candidate:,.0f} |")
        return

    changes = [(name, label, base, candidate, (candidate - base) * 100 / base)
               for name, label, base, candidate in rows]
    if threshold is None:
        print("**Instruction counts compared with the base revision**\n")
    else:
        count = sum(change > threshold for _, _, _, _, change in changes)
        if count:
            print(f"**Possible regression: {count} of {len(changes)} rows exceed the {threshold:g}% threshold**\n")
        else:
            print(f"**No regression flagged at the {threshold:g}% threshold**\n")
    print("| Workload | Operation | Base | Candidate | Change |")
    print("| --- | --- | ---: | ---: | ---: |")
    for name, label, base, candidate, change in changes:
        delta = f"{change:+.2f}%"
        if threshold is not None and change > threshold:
            delta = f"**{delta}**"
        print(f"| {name} | {label} | {base:,.0f} | {candidate:,.0f} | {delta} |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="release bench_instructions executable")
    parser.add_argument("--baseline", type=Path,
                        help="same probe built against the base revision")
    parser.add_argument("--threshold-percent", type=float, metavar="PERCENT",
                        help="flag increases above a measured noise threshold")
    args = parser.parse_args()
    threshold = args.threshold_percent
    if threshold is not None and (args.baseline is None or not isfinite(threshold) or threshold <= 0):
        parser.error("--threshold-percent needs a baseline and a finite positive percentage")
    binary = args.binary.resolve()
    baseline = args.baseline.resolve() if args.baseline else None

    with tempfile.TemporaryDirectory(prefix="plasmite-callgrind-") as temp:
        root = Path(temp)
        rows = []
        for name in ("tagged-json", *PORTABLE_FIXTURES):
            fixture = root / f"{name}.json"
            fixture.write_text(json.dumps(fixture_value(name), separators=(",", ":")), encoding="utf-8")
            for operation, label in OPERATIONS:
                candidate_count = collect(binary, operation, fixture, root / f"{name}-{operation}-candidate.out")
                base_count = (collect(baseline, operation, fixture, root / f"{name}-{operation}-base.out")
                              if baseline else None)
                rows.append((name, label, base_count, candidate_count))
        print_report(rows, baseline, threshold)


if __name__ == "__main__":
    main()
