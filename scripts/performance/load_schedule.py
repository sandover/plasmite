"""Scheduled producer work shared by the Python and CLI load drivers."""

import base64
import os
from pathlib import Path
from queue import Full, Queue
import sys
from threading import Thread
import time


class Clock:
    def __init__(self):
        # The CLI runner and workers use the same monotonic clock on one host.
        # Other drivers still exchange timestamps anchored to wall time.
        self.offset = 0
        if os.environ.get("PLASMITE_BENCH_CLOCK") != "monotonic":
            monotonic = time.perf_counter_ns()
            self.offset = time.time_ns() - monotonic

    def now(self):
        return self.offset + time.perf_counter_ns()

    def wait_for(self, due):
        while delay := due - self.now():
            if delay <= 0:
                return
            if delay > 60_000:
                time.sleep((delay - 50_000) / 1e9)


def reading(identifier):
    return {"device": "roof", "id": identifier, "reading": 21}


DIFF = (
    "diff --git a/service/checks.py b/service/checks.py\n"
    "--- a/service/checks.py\n+++ b/service/checks.py\n" +
    "".join(
        f"@@ -{line},2 +{line},2 @@ def check_{line}(record):\n"
        f"-    return record.status == 'ready' and record.code == {line}\n"
        f"+    return record.enabled and record.status == 'ready' and record.code == {line}\n"
        for line in range(40, 3240, 20)
    )
)[:16 * 1024]


BYTE_SIZES = {"small-binary": 256, "image": 256 * 1024,
              "small-native-bytes": 256, "image-native-bytes": 256 * 1024,
              "imu-native-bytes": 16, "image-192k": 192 * 1024, "image-769k": 769 * 1024}
PORTABLE_FIXTURES = ("small-json", "agent-diff", "small-binary", "image")
BINDING_NATIVE_FIXTURES = ("small-native-bytes", "image-native-bytes")
RUST_NATIVE_FIXTURES = ("imu-native-bytes", "image-192k", "image-769k")
NATIVE_FIXTURES = (*BINDING_NATIVE_FIXTURES, *RUST_NATIVE_FIXTURES)


def fixture_payload(name):
    if name == "small-json":
        return reading
    if name == "large-datagram-json":
        blob = "x" * (62 * 1024)
        return lambda identifier: {"id": identifier, "blob": blob}
    if name == "agent-diff":
        diff = Path(os.environ["PLASMITE_BENCH_DIFF"]).read_bytes().decode("utf-8")
        return lambda identifier: {"id": identifier, "path": "service/checks.py", "diff": diff}
    raw = Path(os.environ["PLASMITE_BENCH_BYTES"]).read_bytes()
    if len(raw) != BYTE_SIZES[name]:
        raise ValueError(f"unexpected byte count for {name}: {len(raw)}")
    if name in NATIVE_FIXTURES:
        return lambda identifier: {"id": identifier, "bytes": raw}
    encoded = base64.b64encode(raw).decode("ascii")
    return lambda identifier: {"id": identifier, "encoding": "base64", "bytes": encoded}


def write_results(feed, clock, ready, args, payload=reading):
    writer, writers, rate, seconds = map(int, args[:4])
    ready.touch()
    start = int(sys.stdin.readline())
    queue = Queue(maxsize=1024)
    scheduled = []
    written = []

    def dispatch():
        for identifier in range(writer, rate * seconds, writers):
            due = start + identifier * 1_000_000_000 // rate
            clock.wait_for(due)
            queued = clock.now()
            try:
                queue.put_nowait(identifier)
                admitted = True
            except Full:
                admitted = False
            scheduled.append((identifier, due, queued, admitted))
        queue.put(None)

    scheduler = Thread(target=dispatch, daemon=True)
    scheduler.start()
    while (identifier := queue.get()) is not None:
        began = clock.now()
        sequence = feed(payload(identifier))
        written.append((identifier, sequence, began, clock.now()))
    scheduler.join()
    return {"scheduled": scheduled, "written": written}
