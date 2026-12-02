"""Worker for the ordinary synchronous and asyncio Python loops."""

import asyncio
import json
from pathlib import Path
import sys
from time import perf_counter_ns


def verify(message, sequence, expected, tags):
    if message.seq != sequence or message.data != expected or tuple(message.tags) != tuple(tags):
        raise ValueError(f"unexpected message at sequence {sequence}")


def sync(path, items, handoff, legacy, tags):
    import plasmite

    with plasmite.Client(str(path.parent)) as client:
        open_pool = client.open_pool if legacy else client.open
        with open_pool(path.as_posix()) as pool:
            reader = (pool.tail(since_seq=1, max_messages=len(items), timeout_ms=3_000,
                                error_on_gap=True) if legacy else
                      pool.follow() if handoff else pool.fetch())
            try:
                started = perf_counter_ns()
                stages = {}
                if handoff:
                    feed_ns = read_ns = 0
                    for seq, value in enumerate(items, 1):
                        before_feed = perf_counter_ns()
                        receipt = pool.append(value, tags=tags) if legacy else pool.feed(value, tags=tags)
                        before_read = perf_counter_ns()
                        message = next(reader)
                        after_read = perf_counter_ns()
                        feed_ns += before_read - before_feed
                        read_ns += after_read - before_read
                        verify(message, seq, value, tags)
                        if receipt.seq != seq or receipt.time != message.time:
                            raise ValueError(f"unexpected receipt at {seq}")
                    stages = {"feed_ns": feed_ns, "read_ns": read_ns}
                    checked = len(items)
                else:
                    checked = 0
                    for checked, message in enumerate(reader, 1):
                        verify(message, checked, items[checked - 1], tags)
                return {"verified": checked, "elapsed_ns": perf_counter_ns() - started, **stages}
            finally:
                reader.close()


async def asynchronous(path, items, handoff, tags):
    from plasmite import aio

    async with aio.open(str(path)) as pool:
        async with (pool.follow() if handoff else pool.fetch()) as reader:
            started = perf_counter_ns()
            stages = {}
            if handoff:
                feed_ns = read_ns = 0
                for seq, value in enumerate(items, 1):
                    before_feed = perf_counter_ns()
                    receipt = await pool.feed(value, tags=tags)
                    before_read = perf_counter_ns()
                    message = await anext(reader)
                    after_read = perf_counter_ns()
                    feed_ns += before_read - before_feed
                    read_ns += after_read - before_read
                    verify(message, seq, value, tags)
                    if receipt.seq != seq or receipt.time != message.time:
                        raise ValueError(f"unexpected receipt at {seq}")
                stages = {"feed_ns": feed_ns, "read_ns": read_ns}
                checked = len(items)
            else:
                checked = 0
                async for message in reader:
                    checked += 1
                    verify(message, checked, items[checked - 1], tags)
            return {"verified": checked, "elapsed_ns": perf_counter_ns() - started, **stages}


def main():
    version, operation, mode, pool, fixture, *tags = sys.argv[1:]
    items = [json.loads(line) for line in Path(fixture).read_text(encoding="utf-8").splitlines()]
    path = Path(pool)
    legacy = version == "legacy"
    backend = "legacy-ctypes"
    if not legacy:
        from plasmite._views import VIEW_BACKEND
        backend = VIEW_BACKEND
        if backend != "native":
            raise RuntimeError(f"the current plain loop needs the native extension, got {backend}")
    handoff = operation == "handoff"
    if mode == "async":
        result = asyncio.run(asynchronous(path, items, handoff, tags))
    else:
        result = sync(path, items, handoff, legacy, tags)
    if result["verified"] != len(items):
        raise RuntimeError(f"verified {result['verified']} of {len(items)}")
    print(json.dumps({**result, "backend": backend}))


if __name__ == "__main__":
    main()
