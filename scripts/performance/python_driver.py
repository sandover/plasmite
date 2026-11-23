"""A local live-load participant using Python's public Plasmite API."""

from contextlib import ExitStack
import json
from pathlib import Path
from queue import Full, Queue
import sys
from threading import Thread
import time

import plasmite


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


def opener(stack, path):
    if hasattr(plasmite, "open_pool"):
        return stack.enter_context(plasmite.open_pool(str(path)))
    client = stack.enter_context(plasmite.Client(str(path.parent)))
    return stack.enter_context(client.open_pool(str(path)))


def bind_feed(pool, flush):
    if hasattr(pool, "feed"):
        if not flush:
            return lambda value: pool.feed(value).seq
        return lambda value: pool.feed(value, durability=plasmite.Durability.FLUSH).seq
    durability = plasmite.Durability.FLUSH if flush else plasmite.Durability.FAST
    return lambda value: pool.append(value, durability=durability).seq


def read_one(stack, pool):
    if hasattr(pool, "follow"):
        reader = stack.enter_context(pool.follow())
        return lambda: next(reader)
    stream = stack.enter_context(pool.open_stream(since_seq=1, error_on_gap=True))
    return lambda: plasmite.parse_message(next(stream))


def write_results(pool, clock, ready, args):
    writer, writers, rate, seconds = map(int, args[:4])
    feed = bind_feed(pool, args[4] == "flush")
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
        sequence = feed({"device": "roof", "id": identifier, "reading": 21})
        written.append((identifier, sequence, began, clock.now()))
    scheduler.join()
    return {"scheduled": scheduled, "written": written}


def read_results(stack, pool, clock, ready):
    pull = read_one(stack, pool)
    ready.touch()
    verified = []
    while True:
        try:
            message = pull()
        except StopIteration:
            return {"verified": verified, "error": "reader ended before sentinel"}
        except plasmite.PlasmiteError as error:
            return {"verified": verified, "error": str(error)}
        data = message.data
        if isinstance(data, dict) and len(data) == 1 and data.get("end") is True:
            return {"verified": verified, "error": ""}
        identifier = data["id"]
        if type(identifier) is not int or data != {"device": "roof", "id": identifier, "reading": 21}:
            raise ValueError(f"invalid benchmark payload: {data!r}")
        verified.append((identifier, message.seq, clock.now()))


def main():
    if sys.argv[1:] == ["--version"]:
        backend = "ctypes"
        if hasattr(plasmite, "open_pool"):
            from plasmite._views import VIEW_BACKEND
            backend = VIEW_BACKEND
        print(f"Python {sys.version.split()[0]} ({backend})")
        return
    role, path, *args = sys.argv[1:]
    clock = Clock()
    with ExitStack() as stack:
        pool = opener(stack, Path(path))
        if role == "finish":
            bind_feed(pool, False)({"end": True})
            return
        ready, output = map(Path, args[:2])
        if role == "write":
            result = write_results(pool, clock, ready, args[2:])
        elif role == "read":
            result = read_results(stack, pool, clock, ready)
        else:
            raise ValueError(f"unknown role {role}")
    output.write_text(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
