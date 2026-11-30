"""A local live-load participant using Python's public Plasmite API."""

from contextlib import ExitStack
import json
import os
from pathlib import Path
import sys

import plasmite

from load_schedule import Clock, fixture_payload, reading, write_results

CLI_WARMUP = reading(9_007_199_254_740_991)


def opener(stack, path):
    open_default = getattr(plasmite, "open", getattr(plasmite, "open_pool", None))
    if open_default is not None:
        return stack.enter_context(open_default(path.as_posix()))
    client = stack.enter_context(plasmite.Client(path.parent.as_posix()))
    return stack.enter_context(client.open_pool(path.as_posix()))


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


def read_results(stack, pool, clock, ready, payload):
    legacy = not hasattr(pool, "follow")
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
        if legacy and data == CLI_WARMUP:
            continue
        if isinstance(data, dict) and len(data) == 1 and data.get("end") is True:
            return {"verified": verified, "error": ""}
        identifier = data["id"]
        if type(identifier) is not int or identifier < 0 or data != payload(identifier):
            raise ValueError("invalid benchmark payload")
        verified.append((identifier, message.seq, clock.now()))


def main():
    if sys.argv[1:] == ["--version"]:
        backend = "ctypes"
        if hasattr(plasmite, "open") or hasattr(plasmite, "open_pool"):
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
        payload = fixture_payload(os.environ.get("PLASMITE_BENCH_FIXTURE", "small-json"))
        if role == "write":
            feed = bind_feed(pool, args[6] == "flush")
            result = write_results(feed, clock, ready, args[2:6], payload)
        elif role == "read":
            result = read_results(stack, pool, clock, ready, payload)
        else:
            raise ValueError(f"unknown role {role}")
    output.write_text(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
