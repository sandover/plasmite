"""Alternate paired Rust release runs of the storage-boundary trial."""
import argparse
import json
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile
import time

LANES = ("publish", "telemetry", "replay", "selected", "forward")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--revision", required=True)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--live", action="store_true", help="Measure 1 and 4 paced live readers")
    modes.add_argument("--json-range", action="store_true", help="Measure JSON replay per record and in batches")
    modes.add_argument("--cli", type=Path, help="Measure end-to-end JSON fetch using this plasmite executable")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    records = []
    if args.live:
        workloads = ("live-1", "live-4")
    elif args.json_range:
        workloads = ("json-one", "json-batch")
    elif args.cli:
        workloads = ("cli-json",)
        for codec in ("lite3", "text"):
            cli_fetch(args.binary.resolve(), args.cli.resolve(), codec)
    else:
        workloads = LANES
    metric = "p95_ms" if args.live else "messages_per_second"
    for repeat in range(5 if args.live else 7):
        lanes = workloads if repeat % 2 == 0 else workloads[::-1]
        codecs = ("lite3", "text") if repeat % 2 == 0 else ("text", "lite3")
        for lane in lanes:
            for codec in codecs:
                if args.cli:
                    result = cli_fetch(args.binary.resolve(), args.cli.resolve(), codec)
                else:
                    result = json.loads(subprocess.check_output(
                        [str(args.binary.resolve()), lane, codec], text=True, timeout=30
                    ))
                records.append(dict(result, repeat=repeat + 1))
    args.output.write_text(json.dumps({
        "source": args.revision,
        "system": platform.platform(),
        "runs": records,
    }, indent=2) + "\n")
    for lane in workloads:
        for codec in ("lite3", "text"):
            rates = [row[metric] for row in records
                     if row["lane"] == lane and row["codec"] == codec]
            print(lane, codec, *(round(rate, 3 if args.live else 0) for rate in (min(rates), statistics.median(rates), max(rates))))


def cli_fetch(seeder, cli, codec):
    with tempfile.TemporaryDirectory(prefix="plasmite-json-fetch-") as directory:
        path = Path(directory) / "events.plasmite"
        subprocess.run([seeder, "seed-json", codec, path], timeout=30, check=True)
        with tempfile.TemporaryFile() as output:
            start = time.perf_counter()
            subprocess.run([cli, "--format", "json", "fetch", path],
                           stdout=output, timeout=30, check=True)
            elapsed = time.perf_counter() - start
            output.seek(0)
            count = 0
            data = {"value": 21, "text": "x" * (16 * 1024)}
            for count, row in enumerate(output, start=1):
                message = json.loads(row)
                assert message["seq"] == count and message["data"] == data
            assert count == 4000
    return dict(lane="cli-json", codec=codec, count=count, seconds=elapsed,
                messages_per_second=count / elapsed)


if __name__ == "__main__":
    main()
