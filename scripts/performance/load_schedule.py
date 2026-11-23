"""Scheduled producer work shared by the Python and CLI load drivers."""

from queue import Full, Queue
import sys
from threading import Thread
import time


class Clock:
    def __init__(self):
        self.monotonic = time.perf_counter_ns()
        self.epoch = time.time_ns()

    def now(self):
        return self.epoch + time.perf_counter_ns() - self.monotonic

    def wait_for(self, due):
        while delay := due - self.now():
            if delay <= 0:
                return
            if delay > 60_000:
                time.sleep((delay - 50_000) / 1e9)


def reading(identifier):
    return {"device": "roof", "id": identifier, "reading": 21}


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
