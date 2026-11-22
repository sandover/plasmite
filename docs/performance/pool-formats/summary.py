"""Print Markdown summaries from the saved measurements."""
import argparse
import json
from pathlib import Path
from statistics import median

JOBS = ["reading", "json-1k", "bytes-64", "bytes-16k", "lite3-64", "lite3-16k"]


def table(path):
    records = [json.loads(file.read_text()) for file in sorted(path.glob("*.json"))]
    print("| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for job in JOBS:
        for lane in ["1.3", "binary", "text", "compact"]:
            rows = [row for row in records if row["job"] == job and row["lane"] == lane]
            if not rows:
                continue
            if all("unsupported" in row for row in rows):
                print(f"| {job} | {lane} | n/a | n/a | n/a | n/a | n/a |")
                continue

            def values(mode, key, **match):
                return [row[key] for row in rows if row["mode"] == mode and key in row
                        and all(row[k] == v for k, v in match.items())]

            def cell(rows, scale, fmt):
                return format(median(rows) / scale, fmt) if rows else "—"

            feed = cell(values("feed", "messages_per_second"), 1000, ".1f")
            handoff = cell(values("handoff", "messages_per_second"), 1000, ".1f")
            latency = " / ".join(cell(values("live", "p95_ms", readers=count), 1, ".3f")
                                 for count in (1, 4))
            memory = " / ".join(cell(values("live", f"peak_{kind}_bytes", readers=4), 2**20, ".1f")
                                for kind in ("writer", "reader"))
            history = " / ".join(cell(values("retention", "retained", pool_bytes=size * 2**20),
                                      1, ",.0f") for size in (1, 8))
            print(f"| {job} | {lane} | {feed} | {handoff} | {latency} | {memory} | {history} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path)
    table(parser.parse_args().results)
