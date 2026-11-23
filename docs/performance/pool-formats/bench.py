"""Compare release builds of Plasmite on the same Python pool workloads."""
from contextlib import ExitStack
import argparse
import ctypes
import json
import multiprocessing as mp
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

import plasmite

JOBS = ("reading", "json-1k", "bytes-64", "bytes-16k", "lite3-64", "lite3-16k")


def json_command(cli, *args):
    return json.loads(subprocess.check_output([cli, "--format", "json", *args]))


def export_lite3(message):
    if hasattr(message, "to_binary"):
        return bytes(message.to_binary())
    return bytes(message.to_lite3()) if hasattr(message, "to_lite3") else bytes(message.raw)


class Lane:
    def __init__(self, name, cli, directory, durability):
        self.legacy = name == "1.3"
        self.text = name == "text"
        self.cli = cli
        self.directory = directory
        self.durability = getattr(plasmite.Durability, durability.upper())

    def create(self, size):
        path = str(Path(self.directory) / "events.plasmite")
        options = ["--text"] if self.text else []
        json_command(self.cli, "pool", "create", "--size", str(size), *options, path)

    def feed(self, pool, payload, lite3):
        if self.legacy:
            if lite3:
                return pool.append_lite3(payload, self.durability)
            return pool.append(payload, durability=self.durability).seq
        binary = "binary" if hasattr(plasmite.Message, "to_binary") else "lite3"
        return pool.feed(payload, durability=self.durability, format=binary if lite3 else None).seq

    def follow(self, pool, lite3):
        if not self.legacy:
            return pool.follow()
        follow = pool.open_lite3_stream if lite3 else pool.open_stream
        return follow(since_seq=1, timeout_ms=15_000, error_on_gap=True)

    def next(self, reader, lite3):
        if self.legacy and not lite3:
            msg = plasmite.parse_message(reader.next_json())
        else:
            msg = reader.next() if self.legacy else reader.next(wait=15)
        if msg is None:
            raise RuntimeError("reader timed out")
        if not lite3:
            return msg.seq, msg.data
        return msg.seq, msg.payload if self.legacy else export_lite3(msg)


def payload(job, index, fixture):
    if job.startswith("lite3"):
        return fixture
    root = {"device": "kitchen", "temp_c": 21.5, "n": index}
    if job == "json-1k":
        root["detail"] = "x" * 970
    elif job.startswith("bytes"):
        root["detail"] = fixture
    return root


def peak_rss():
    if sys.platform != "win32":
        import resource
        units = 1 if sys.platform == "darwin" else 1024
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * units
    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [
            ("size", wintypes.DWORD), ("faults", wintypes.DWORD),
            *[(field, ctypes.c_size_t) for field in (
                "peak", "working", "quota_peak_paged", "quota_paged",
                "quota_peak_nonpaged", "quota_nonpaged", "pagefile", "peak_pagefile",
            )],
        ]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.K32GetProcessMemoryInfo.argtypes = [
        wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD,
    ]
    data = Counters()
    data.size = ctypes.sizeof(data)
    if not kernel.K32GetProcessMemoryInfo(kernel.GetCurrentProcess(), ctypes.byref(data), data.size):
        raise ctypes.WinError(ctypes.get_last_error())
    return data.peak


def expect(result, index, value):
    seq, actual = result
    if seq != index or actual != value:
        raise ValueError(f"message {index}: wrong sequence ({seq}) or contents")


def stream_reader(settings, job, fixture, expected_lite3, timestamps, ready, out):
    try:
        lane = Lane(*settings)
        lite3 = job.startswith("lite3")
        with plasmite.Client(lane.directory) as client, client.open_pool("events") as pool:
            with lane.follow(pool, lite3) as reader:
                ready.set()
                latencies = []
                for index in range(1, len(timestamps) + 1):
                    item = lane.next(reader, lite3)
                    received = time.perf_counter_ns()
                    expect(item, index, expected_lite3 if lite3 else payload(job, index, fixture))
                    latencies.append(received - timestamps[index - 1])
                out.put((latencies, peak_rss(), None))
    except Exception as error:
        ready.set()
        out.put(([], 0, repr(error)))


def live(settings, lane, job, fixture, expected_lite3, count, rate):
    ctx = mp.get_context("spawn")
    timestamps = ctx.Array("Q", count, lock=False)
    out = ctx.Queue()
    events = [ctx.Event() for _ in range(rate[0])]
    processes = [ctx.Process(target=stream_reader,
                             args=(settings, job, fixture, expected_lite3, timestamps, ev, out))
                 for ev in events]
    lite3 = job.startswith("lite3")
    values = [payload(job, index, fixture) for index in range(1, count + 1)]
    try:
        for proc in processes:
            proc.start()
        for ev in events:
            if not ev.wait(20):
                raise TimeoutError("reader did not open")
        with plasmite.Client(lane.directory) as client, client.open_pool("events") as pool:
            interval = 1_000_000_000 // rate[1]
            start = time.perf_counter_ns()
            for index, value in enumerate(values):
                until = start + index * interval - time.perf_counter_ns()
                if until > 0:
                    time.sleep(until / 1e9)
                timestamps[index] = time.perf_counter_ns()
                if lane.feed(pool, value, lite3) != index + 1:
                    raise ValueError("write sequence did not match")
        results = [out.get(timeout=30) for proc in processes]
        for _, _, error in results:
            if error:
                raise RuntimeError(error)
        latest = sorted(max(delays) for delays in zip(*(x[0] for x in results), strict=True))
        return {"p95_ms": latest[(95 * count + 99) // 100 - 1] / 1e6,
                "deliveries": len(latest) * len(events), "peak_writer_bytes": peak_rss(),
                "peak_reader_bytes": max(x[1] for x in results)}
    finally:
        for proc in processes:
            if proc.pid is not None:
                proc.join(1)
                if proc.is_alive():
                    proc.terminate()
                    proc.join(5)
        out.close()


def retained(lane, size, job, fixture):
    lite3 = job.startswith("lite3")
    value = payload(job, 1, fixture)
    path = str(Path(lane.directory) / "events.plasmite")
    with plasmite.Client(lane.directory) as client, client.open_pool("events") as pool:
        # Use constant-size records, and measure a saturated ring.
        for index in range(1, size // 64 + 1):
            lane.feed(pool, value, lite3)
            if index % 128 == 0:
                info = json_command(lane.cli, "pool", "info", path)
                low, high = info["bounds"]["oldest"], info["bounds"]["newest"]
                if low > 1:
                    return {"retained": high - low + 1, "oldest": low, "newest": high}
    raise RuntimeError("pool did not wrap")


def lite3_expectation(settings, source, binary):
    with TemporaryDirectory() as directory:
        name, cli, _, durability = settings
        lane = Lane(name, cli, directory, durability)
        lane.create(1024 * 1024)
        with plasmite.Client(directory) as client, client.open_pool("events") as pool:
            lane.feed(pool, source, True)
            with lane.follow(pool, True) if lane.legacy else pool.fetch() as reader:
                seq, exported = lane.next(reader, True)
        assert seq == 1 and exported
        if lane.legacy:
            assert exported == source, "legacy Lite3 changed the bytes"
        else:
            from plasmite._views import from_lite3
            checked = plasmite.Message(from_lite3(exported))
            assert checked.data == {"detail": binary}, "Lite3 output lost native bytes"
        return exported


def run(args):
    with TemporaryDirectory(prefix="plasmite-pool-bench-") as directory:
        lite3 = args.job.startswith("lite3")
        binary = random.Random(382519).randbytes(16 * 1024 if "16k" in args.job else 64)
        fixture = (args.fixtures / (args.job + ".lite3")).read_bytes() if lite3 else binary
        settings = (args.lane, args.cli, directory, args.durability)
        lane = Lane(*settings)
        expected_lite3 = lite3_expectation(settings, fixture, binary) if lite3 else None
        lane.create(args.size)
        if args.mode == "retention":
            return retained(lane, args.size, args.job, fixture)
        if args.mode == "live":
            return live(settings, lane, args.job, fixture, expected_lite3,
                        args.count, (args.readers, 250))
        values = [payload(args.job, i, fixture) for i in range(1, args.count + 1)]
        with ExitStack() as stack:
            client = stack.enter_context(plasmite.Client(directory))
            pool = stack.enter_context(client.open_pool("events"))
            reader = None
            if args.mode == "handoff":
                read_pool = stack.enter_context(client.open_pool("events"))
                reader = stack.enter_context(lane.follow(read_pool, lite3))
            start = time.perf_counter_ns()
            for index, value in enumerate(values, 1):
                if lane.feed(pool, value, lite3) != index:
                    raise ValueError("write sequence did not match")
                if reader is not None:
                    expect(lane.next(reader, lite3), index, expected_lite3 if lite3 else value)
            elapsed = time.perf_counter_ns() - start
        return {"messages_per_second": args.count * 1e9 / elapsed, "elapsed_ns": elapsed,
                "peak_combined_bytes": peak_rss()}


def seed(args):
    args.fixtures.mkdir(exist_ok=True)
    with TemporaryDirectory() as directory:
        lane = Lane(args.lane, args.cli, directory, "fast")
        lane.create(1024 * 1024)
        with plasmite.Client(directory) as client, client.open_pool("events") as pool:
            for size in (64, 16 * 1024):
                detail = random.Random(382519).randbytes(size)
                message = pool.feed({"detail": detail})
                name = "lite3-64" if size == 64 else "lite3-16k"
                (args.fixtures / (name + ".lite3")).write_bytes(export_lite3(message))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lane", choices=["1.3", "binary", "text", "compact"], required=True)
    parser.add_argument("--cli", required=True)
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--mode", choices=["seed", "feed", "handoff", "live", "retention"], required=True)
    parser.add_argument("--job", choices=JOBS, default="reading")
    parser.add_argument("--durability", choices=["fast", "flush"], default="fast")
    parser.add_argument("--count", type=int, default=4000)
    parser.add_argument("--readers", type=int, default=1)
    parser.add_argument("--size", type=int, default=8 * 1024 * 1024)
    args = parser.parse_args()
    if args.mode == "seed":
        seed(args)
    elif args.lane == "1.3" and args.job.startswith("bytes"):
        print(json.dumps({"unsupported": "Plasmite 1.3 Python append accepts JSON values; bytes require the Lite3 API"}))
    else:
        print(json.dumps(run(args), sort_keys=True))


if __name__ == "__main__":
    main()
