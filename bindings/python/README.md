# Plasmite for Python

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `feed` writes a message, `follow` waits for new ones, and `fetch` reads what the pool holds and stops. Each message carries a sequence number (`seq`), a time, tags and a JSON object as `data`. When a pool fills, new messages replace the oldest. Local pools need no server, and the same calls work with pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model and the CLI.

## Install

```bash
uv add plasmite            # the library, in a uv project
uv tool install plasmite   # the plasmite CLI on its own
```

The package needs Python 3.10 or newer. Wheels for macOS, Linux and Windows on x64 and ARM64 bundle the native library and the `plasmite` CLI. Linux needs glibc 2.35 or newer. On Windows ARM64, use native Python 3.11 or newer. [Distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md) covers other platforms and the C SDK.

## Quick start

Record a temperature reading, watch for it, then read recent history.

```python
from plasmite import Client

with Client("./data") as client, client.open("sensors", create=True) as pool:
    with pool.follow(tags=["kitchen"]) as live:
        pool.feed({"temp_c": 21.4}, tags=["kitchen"])
        print(next(live).data)                     # {'temp_c': 21.4}
    with pool.fetch(last=10) as recent:
        for message in recent:
            print(message.seq, message.tags, message.data)
```

`follow` fixes its position before it returns, so it sees the feed that comes after it. `fetch` stops at the last message present when it opened. The module functions `open`, `create_pool`, `list_pools` and `delete_pool` use the default directory, `~/.plasmite/pools`. `create=True` makes a 1 MiB pool; use `create_pool(ref, size_bytes)` to choose a size. `pool.info()["bounds"]` reports the oldest and newest retained sequence.

The [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) compare opening a pool, resuming, and waiting for a tagged reply across languages.

## Read and resume

Every read starts at a position. `follow` starts at the next new message by default; `fetch` starts at the oldest retained one.

```python
from datetime import timedelta
from plasmite import at

pool.fetch(since="oldest")                    # everything the pool still holds
pool.fetch(since=42)                          # sequence 42 onward, inclusive
pool.fetch(after=42)                          # resume at 43
pool.fetch(since="5m")                        # or since=timedelta(minutes=5)
pool.fetch(since="2026-11-19T09:00:00Z")      # an RFC 3339 time
pool.fetch(since=at(1_795_078_800_000_000_000))  # the same time as Unix nanoseconds
pool.fetch(last=20)                           # the 20 most recent messages
pool.follow(tags=["error"])                   # only messages carrying every listed tag
```

`follow` takes the same arguments. Choose one of `since`, `after` and `last`.

Save the last sequence you handled and pass it as `after` to resume. If the pool overwrote unread messages, opening or advancing the reader raises `RetentionGapError`. `gap.missing` is the first sequence you missed and `gap.next_seq` the oldest one still retained.

```python
from pathlib import Path
from plasmite import RetentionGapError

checkpoint = Path("sensors.last")
last = int(checkpoint.read_text()) if checkpoint.exists() else 0
while True:
    try:
        with pool.follow(after=last) as reader:
            for message in reader:
                print(message.data)
                last = message.seq
                checkpoint.write_text(str(last))
    except RetentionGapError as gap:
        last = gap.next_seq - 1
        print(f"Missed {gap.missing} through {last}. Resuming at {gap.next_seq}.")
```

Use `next(reader)` or `reader.get()` to wait for one message. `reader.get(timeout=2.0)` waits up to two seconds and returns `None` on timeout, leaving the reader open. `timeout=0` polls. A finished reader raises `StopIteration`.

## Message data and forwarding

A local or HTTPS `feed` returns a `Receipt` with the assigned `seq` and `time`. `fetch` and `follow` return `Message` values that own their stored bytes and outlive the pool. Read `seq`, `time`, `tags` and `sender` without decoding `data`. The first access to `data` decodes and caches a Python dict. `message.field("temp_c")` decodes one top-level field, and `message.field("unit", "celsius")` returns a default when the field is absent.

```python
with pool.fetch(last=1) as reader:
    message = next(reader)
print(message.seq, message.field("temp_c"))
archive.feed(message)                         # forward data and tags
archive.feed(message.data, tags=["review"])   # write the object with new tags
archive.feed(b'{"temp_c":21.4}', format="json")  # write encoded JSON
```

Forwarding a `Message` gives it a new sequence and time and keeps its data, tags and declared source. Edits to the cached dict leave the stored bytes intact; feed `message.data` to write the edited object.

`message.time` holds exact Unix nanoseconds, and `message.datetime` gives a UTC datetime at Python's microsecond precision. A timezone-aware datetime also works as `since`. `message.meta` holds the tags, the declared source, and the `sender` a server records for writes made with an access key. `str(message)` and `message.json` give the JSON line.

## Batches

On local and HTTPS pools, `pool.feed_many(values, tags=...)` takes an iterable of dictionaries. Plasmite validates every entry before publishing, commits them together, and returns receipts in input order.

`reader.get_many(max=32, timeout=2)` waits for one message, then returns up to 32 available messages. It returns `None` if the wait expires and `[]` when a fetch reaches its end.

## HTTPS and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL. `list_pools()` still lists the local directory.

```python
import plasmite

with plasmite.open("https://pools.example.net:9743/sensors", create=True) as pool:
    pool.feed({"temp_c": 21.4}, tags=["kitchen"])
```

UDP trades delivery guarantees for low overhead. A send returns `None` once the operating system accepts the datagram. Reads deliver messages in arrival order, including duplicates and late arrivals. To run this example, create `sensors` with `plasmite pool create sensors` and run `plasmite serve --udp-follow` in another terminal.

```python
import plasmite

with plasmite.open("udp://127.0.0.1:9701/sensors", source="sensor-a") as pool:
    pool.feed({"temp_c": 21.4}, tags=["kitchen"])
    with pool.follow(since="oldest") as reader:
        for message in reader:
            print(message.seq, message.data)
```

`source=` labels the messages a handle sends. `pool.feed(payload, format="raw")` sends a byte string that the receiver stores as `message.data["bytes"]`. Read with `reader.events()` or `reader.next_event(wait=...)` to see `UdpSkip` for ranges the server skipped and `UdpProgress` for subscription progress. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery, and the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) cover pool sizes, message sizes and transport capacity.

## Pool descriptions

Give a pool a short description and an example message so readers know what it carries and what to write.

```python
import plasmite

with plasmite.create_pool("kitchen", about="Kitchen readings", example={"temp_c": 21.4}) as pool:
    print(pool.info()["about"])
    pool.set_description(about="Kitchen and pantry readings")
```

`info()` and `list_pools()` include the description fields. `set_description()` replaces both fields and clears any you omit.

## Errors and concurrency

Native failures raise a subclass of `PlasmiteError` for each of the nine error kinds: `UsageError`, `NotFoundError`, `AlreadyExistsError`, `BusyError`, `PermissionDeniedError`, `CorruptError`, `IoError`, `RetentionGapError` and `InternalError`. Each carries `kind` and, when known, `path`, `seq` and `offset`. `UsageError` is also a `ValueError`, and `NotFoundError` is also a `LookupError`. A value of the wrong Python type raises `TypeError`.

Each `Client` and pool serializes its own native calls, and separate handles run concurrently. A second concurrent read on the same reader raises `BusyError`. To stop a reader from another thread, call its `close()`, or pass a `threading.Event` as `cancel` when you open it and set the event.

## Async Python

Use `plasmite.aio` in an asyncio application. `aio.open` takes a local reference, HTTPS URL or UDP URL, and the async API uses the same messages and read options as the synchronous API.

```python
import asyncio
from plasmite import aio


async def main():
    async with aio.open("handoffs", create=True) as pool:
        async with pool.follow(tags=["handoff"]) as reader:
            await pool.feed({"status": "ready"}, tags=["handoff"])
            print((await anext(reader)).data)
        async with pool.fetch(last=10, tags=["handoff"]) as reader:
            async for message in reader:
                print(message.data)


asyncio.run(main())
```

Enter the reader's async context, or await `pool.follow()` or `pool.fetch()`, to fix the read position before your next operation. Use `await anext(reader)`, `async for`, or `await reader.get(timeout=2.0)` for a bounded wait. Cancelling a wait leaves the reader open and keeps any message it already pulled for your next call. Exit the context or call `await reader.aclose()` to close the reader. `feed_many` and `get_many` work the same way with `await`. A cancelled feed may already have written its message.

[Python feed and read benchmarks](https://github.com/sandover/plasmite/blob/main/docs/performance/plain-loops.md) compare the synchronous and asyncio APIs.

## Building from source

From the repo root, build and stage the native library and run the binding tests:

```bash
just bindings-python-test
```

A source install without a bundled library uses the operating system's library search path. The [build guide](https://github.com/sandover/plasmite/blob/main/docs/building.md) covers building wheels against a specific SDK.

## License

MIT
