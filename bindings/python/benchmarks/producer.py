#!/usr/bin/env python3
"""Compare complete Python producer goals, including requested conversion."""

import argparse
import gc
import hashlib
import json
import platform
import sys
import tempfile
import time
import tracemalloc
from pathlib import Path

import plasmite
from plasmite import _views
from bench_binding import library_path


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(operation, verify, count, allocations):
    for _ in range(5):
        verify(operation())
    if allocations:
        gc.collect()
        tracemalloc.start()
    cpu = time.process_time_ns()
    start = time.perf_counter_ns()
    for _ in range(count):
        result = operation()
    elapsed, used_cpu = time.perf_counter_ns() - start, time.process_time_ns() - cpu
    verify(result)
    record = {
        "operations": count,
        "ns_per_op": None if allocations else elapsed / count,
        "cpu_ns_per_op": None if allocations else used_cpu / count,
    }
    if allocations:
        current, peak = tracemalloc.get_traced_memory()
        tracemalloc.stop()
        record.update(
            python_traced_current_bytes=current, python_traced_peak_bytes=peak
        )
    return record


def require(condition):
    if not condition:
        raise RuntimeError("producer benchmark result mismatch")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeats", type=int, default=7)
    parser.add_argument("--scale", type=float, default=1)
    parser.add_argument("--allocations", action="store_true")
    args = parser.parse_args()
    if args.repeats < 1 or args.scale <= 0:
        parser.error("positive scale and repeats required")
    result = {
        "python": sys.version,
        "platform": platform.platform(),
        "backend": _views.VIEW_BACKEND,
        "library_sha256": digest(library_path()),
        "runner_sha256": digest(__file__),
        "binding_sha256": digest(plasmite.__file__),
        "facade_sha256": digest(_views.__file__),
        "backend_sha256": digest(_views.backend.__file__),
        "native_source_sha256": digest(
            Path(__file__).resolve().parents[1] / "native/views.c"
        ),
        "allocation_diagnostic": args.allocations,
        "runs": [],
        "notes": [
            "Fresh append, Fast durability, warm mapped pool; fixture/import/setup excluded.",
            "Identity lanes return a receipt. Other lanes also fetch the committed message.",
            "Compact lanes encode the same object as UTF-8 JSON before each feed.",
            "Use revision 94dd55a for the historical append_view and legacy API comparison.",
            "Tracemalloc excludes native C/Rust allocations; diagnostic timings are null.",
        ],
    }
    for shape, base_count in [
        ("small", 2000),
        ("wide", 300),
        ("long_string", 200),
        ("array", 100),
        ("bytes", 200),
    ]:
        data = {"sensor": "motor-7", "metrics": {"power": 7.5}, "samples": [1, 2, 3]}
        if shape == "wide":
            data.update(
                {f"field_{i}": {"name": "sensor", "value": i} for i in range(200)}
            )
        elif shape == "long_string":
            data["note"] = "x" * 65536
        elif shape == "array":
            data["samples"] = list(range(1000))
        elif shape == "bytes":
            data["blob"] = b"x" * 65536
        with (
            tempfile.TemporaryDirectory() as directory,
            plasmite.Client(directory) as client,
        ):
            with client.create_pool("producer", 8 * 1024 * 1024) as pool:

                def native():
                    return pool.feed(data)

                def compact():
                    encoded = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode()
                    return pool.feed(encoded, format="json")

                def read(receipt):
                    with pool.fetch(since=receipt.seq) as reader:
                        message = next(reader)
                    require((receipt.seq, receipt.time) == (message.seq, message.time))
                    return message

                lanes = {}
                inputs = {"object": native}
                if shape != "bytes":
                    inputs["compact"] = compact
                for name, feed in inputs.items():
                    lanes[name + "_identity"] = (
                        feed, lambda receipt: require(receipt.seq > 0 and receipt.time > 0),
                    )
                    lanes[name + "_selected"] = (
                        lambda feed=feed: read(feed()).field("metrics")["power"],
                        lambda power: require(power == 7.5),
                    )
                    lanes[name + "_native"] = (
                        lambda feed=feed: read(feed()).data, lambda value: require(value == data),
                    )
                    if shape != "bytes":
                        lanes[name + "_json"] = (
                            lambda feed=feed: read(feed()).json,
                            lambda text: require(json.loads(text)["data"] == data),
                        )
                for repeat in range(args.repeats):
                    order = list(lanes)
                    if repeat % 2:
                        order.reverse()
                    for lane in order:
                        operation, verify = lanes[lane]
                        measured = run(
                            operation,
                            verify,
                            max(1, int(base_count * args.scale)),
                            args.allocations,
                        )
                        result["runs"].append(
                            dict(measured, fixture=shape, lane=lane, repeat=repeat + 1)
                        )
                require(read(native()).data == data)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(
        json.dumps(
            {
                "backend": result["backend"],
                "verified_lanes": len(result["runs"]),
                "output": str(args.output),
            }
        )
    )


if __name__ == "__main__":
    main()
