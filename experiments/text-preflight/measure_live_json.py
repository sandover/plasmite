"""Measure live JSON feed to a Python field read with independent pool handles."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import statistics
import subprocess
import tempfile
import threading
import time

import plasmite
from plasmite import _views


def run(seeder, codec, readers, count, rate):
    with tempfile.TemporaryDirectory(prefix="plasmite-json-live-") as directory:
        path = Path(directory) / "sensors.plasmite"
        subprocess.run([seeder, "create-pool", codec, path], check=True, timeout=10)
        ready = threading.Barrier(readers + 1, timeout=5)
        sent = [0] * count
        payload = b'{"temp_c":21.5,"text":"' + b"x" * 16384 + b'"}'

        def follow():
            with plasmite.Client(directory) as client, client.open_pool("sensors") as pool:
                with pool.follow() as reader:
                    ready.wait()
                    timings = []
                    for seq in range(1, count + 1):
                        message = reader.next(wait=5)
                        assert message is not None, f"reader timed out at {seq}"
                        assert message.seq == seq and message.field("temp_c") == 21.5
                        timings.append(time.monotonic_ns() - sent[seq - 1])
                    return timings

        with ThreadPoolExecutor(max_workers=readers) as threads:
            followers = [threads.submit(follow) for _ in range(readers)]
            with plasmite.Client(directory) as client, client.open_pool("sensors") as writer:
                ready.wait()
                start = time.monotonic_ns()
                interval = int(1e9 / rate) if rate else 0
                for index in range(count):
                    remaining = (start + index * interval - time.monotonic_ns()) / 1e9
                    if remaining > 0:
                        time.sleep(remaining)
                    sent[index] = time.monotonic_ns()
                    written = writer.feed(payload, tags=["sensor"], format="json")
                    assert written.seq == index + 1
                finished = time.monotonic_ns()
            completions = [follower.result(timeout=15) for follower in followers]
            end = max(finished, max(timings[-1] for timings in completions) + sent[-1])

        worst = sorted(max(values) for values in zip(*completions, strict=True))
        return {
            "pool": codec,
            "readers": readers,
            "deliveries": readers * count,
            "rate_limit": rate,
            "publish_to_field_p95_ms": worst[(95 * count + 99) // 100 - 1] / 1e6,
            "messages_per_second": 1e9 * count / (end - start),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("seeder", type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--text-codec", choices=["text", "plaintext"], default="text")
    args = parser.parse_args()
    runs = []
    for repeat in range(args.repeats):
        codecs = ("lite3", args.text_codec) if repeat % 2 == 0 else (args.text_codec, "lite3")
        for codec in codecs:
            for readers, count, rate in [(1, 600, 250), (4, 600, 250), (1, 4000, 0)]:
                runs.append(run(args.seeder.resolve(), codec, readers, count, rate))
    result = {"revision": args.revision, "backend": _views.backend.__name__, "runs": runs}
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    for pool in ("lite3", args.text_codec):
        for readers, rate in [(1, 250), (4, 250), (1, 0)]:
            rows = [r for r in runs if (r["pool"], r["readers"], r["rate_limit"]) == (pool, readers, rate)]
            print(pool, readers, rate,
                  round(statistics.median(row["publish_to_field_p95_ms"] for row in rows), 3),
                  round(statistics.median(row["messages_per_second"] for row in rows)))


if __name__ == "__main__":
    main()
