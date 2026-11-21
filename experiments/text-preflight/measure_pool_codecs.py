"""Alternate paired Rust release runs of the storage-boundary trial."""
import argparse
import json
from pathlib import Path
import platform
import statistics
import subprocess

LANES = ("publish", "telemetry", "replay", "selected", "forward")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    records = []
    for repeat in range(7):
        lanes = LANES if repeat % 2 == 0 else LANES[::-1]
        codecs = ("lite3", "text") if repeat % 2 == 0 else ("text", "lite3")
        for lane in lanes:
            for codec in codecs:
                result = subprocess.check_output([str(args.binary.resolve()), lane, codec], text=True)
                records.append(dict(json.loads(result), repeat=repeat + 1))
    args.output.write_text(json.dumps({
        "source": args.revision,
        "system": platform.platform(),
        "runs": records,
    }, indent=2) + "\n")
    for lane in LANES:
        for codec in ("lite3", "text"):
            rates = [row["messages_per_second"] for row in records
                     if row["lane"] == lane and row["codec"] == codec]
            print(lane, codec, *(round(rate) for rate in (min(rates), statistics.median(rates), max(rates))))


if __name__ == "__main__":
    main()
