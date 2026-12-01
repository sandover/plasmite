# Plasmite for Python

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `feed` writes a message, `follow` waits for new ones, and `fetch` reads what the pool holds and stops. Each message carries a sequence number (`seq`), a time, tags and a JSON object as `data`. When a pool fills, the oldest messages make room for new ones. This package opens local pools, pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model and the CLI.

## Install

```bash
uv add plasmite            # the library, in a uv project
uv tool install plasmite   # the plasmite CLI on its own
```

The package needs Python 3.10 or newer. Wheels for macOS, Linux and Windows on x64 and ARM64 bundle the native library and the `plasmite` CLI. Linux needs glibc 2.35 or newer. On Windows ARM64, use native Python 3.11 or newer. See [distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md) for installation options and the C SDK.

See the [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) to compare opening a pool, resuming, and waiting for a tagged reply across languages.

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

`follow` fixes its position before it returns, so it sees the feed that comes after it. `fetch` stops at the last message present when it opened. `message.time` holds Unix nanoseconds as an integer, and `pool.info()["bounds"]` reports the oldest and newest retained sequence. The module functions `open`, `create_pool`, `list_pools` and `delete_pool` use the default directory, `~/.plasmite/pools`. Use `create_pool(ref, size_bytes)` to choose a size; `create=True` makes a 1 MiB pool.

To describe what a pool carries, pass `about=` and `example=` to `create_pool`.

```python
from plasmite import Client

with Client("./data") as client, client.create_pool(
    "described-sensors", about="Kitchen readings", example={"temp_c": 21.4}
) as pool:
    print(pool.info()["about"])
    pool.set_description(about="Kitchen and pantry readings")
```

`info()` and `list_pools()` include any description fields. `set_description()` replaces both fields and clears any you omit. The example helps readers understand the data they can expect.

## Reading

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

`follow` takes the same arguments. Choose one of `since`, `after`, and `last`.

Save the last sequence you handled and pass it as `after` to resume. If the pool overwrote unread messages, opening or advancing the reader can raise `RetentionGapError`.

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

`gap.missing` is the first sequence you missed and `gap.next_seq` the oldest one still retained. The example logs the loss and continues at `next_seq`.

Use `reader.get()` or `next(reader)` to wait for a message. Call `reader.get(timeout=2.0)` to wait up to two seconds. A timeout returns `None` and leaves the reader open. Pass `timeout=0` to poll. A finished reader raises `StopIteration`.

## Batches

On local and HTTPS pools, `pool.feed_many(values, tags=...)` takes an iterable of dictionaries. Plasmite validates all entries before publishing, commits them together, and returns receipts in input order.

`reader.get_many(max=32, timeout=2)` waits for one message, then returns up to 32 available messages. It returns `None` if the wait expires and `[]` when a fetch reaches its end. Async pools and readers offer the same calls with `await`.

## HTTPS pools and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL. `list_pools()` still lists the local directory.

```python
import plasmite

with plasmite.open("https://pools.example.net:9743/sensors", create=True) as pool:
    pool.feed({"temp_c": 21.4}, tags=["kitchen"])
```

UDP trades delivery guarantees for low overhead. A send returns `None` once the operating system accepts the datagram. Reads deliver messages in arrival order, including duplicates and late arrivals. Before running this example, create `sensors` with `plasmite pool create sensors` and run `plasmite serve --udp-follow` in another terminal.

```python
from plasmite import open

with open("udp://127.0.0.1:9701/sensors") as pool:
    pool.feed({"temp_c": 21.4}, tags=["kitchen"])
    with pool.follow(since="oldest") as reader:
        for message in reader:
            print(message.seq, message.data)
```

Read with `reader.events()` or `reader.next_event(wait=...)` to include `UdpSkip` for ranges the server skipped and `UdpProgress` for subscription progress. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery and limits.

Open a UDP pool with `source="sensor-a"` to label new messages. Use `pool.feed(payload, format="raw")` to send a byte string that the receiver reads as `message.data["bytes"]`.

## Errors and threads

See the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) for pool sizes, message sizes and transport capacity.

Native failures raise a subclass of `PlasmiteError` for each of the nine error kinds: `UsageError`, `NotFoundError`, `AlreadyExistsError`, `BusyError`, `PermissionDeniedError`, `CorruptError`, `IoError`, `RetentionGapError` and `InternalError`. Each carries `kind` and, when known, `path`, `seq` and `offset`. Bad values such as an empty pool name or an invalid read position raise `UsageError`, a subclass of `ValueError`. `NotFoundError` is a subclass of `LookupError`. A value of the wrong Python type can raise `TypeError`.

Each `Client` and pool serializes its own native calls. Separate handles can run concurrently. A second concurrent read on the same reader raises `BusyError`. To stop a reader from another thread, call its `close()` or pass a `threading.Event` as `cancel` when you open it and set the event when you want to stop. Messages are independent Python values and outlive the pool.

## Message data and forwarding

A local or HTTPS `feed` returns a `Receipt` with the assigned sequence and time. `fetch` and `follow` return `Message` values that own their stored bytes. Read `seq`, `time`, `tags` and `sender` without decoding `data`. The first access to `data` decodes and caches a Python dict. The server records `sender` for writes made with an access key. Other writes return `None` for `sender`.

Use `message.field("temp_c")` to decode one top-level field. `message.field("unit", "celsius")` returns the supplied default when the field is absent. Once you have read `data`, `field` reads from that dict.

```python
with pool.fetch(last=1) as reader:
    message = next(reader)
print(message.seq, message.field("temp_c"))
archive.feed(message)                       # forward data and tags
archive.feed(message.data, tags=["review"]) # write the object with new tags
archive.feed(b'{"temp_c":21.4}', format="json")
```

Pass `format="json"` when feeding encoded JSON. Forwarding a `Message` gives it a new sequence and time and keeps its tags. Changes to the cached dict leave the stored bytes intact. Use `feed(message.data, tags=...)` to write the current contents of the dict.

Use `message.meta` for tags, the verified sender and the writer's declared source. `message.time` holds exact Unix nanoseconds, while `message.datetime` gives you a UTC datetime at Python's microsecond precision. Pass a timezone-aware datetime as `since`. Use `str(message)` or `message.json` for the JSON line.

`pool.info()` returns a typed dictionary. `list_pools()` returns a list with the same fields on each entry.

## Async Python

Use `plasmite.aio` in an asyncio application. Pass a local reference, HTTPS URL or UDP URL to `aio.open`. The async API uses the same messages and read options as the synchronous API.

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

Enter an async context or await `pool.follow()` or `pool.fetch()` to fix the read position before your next operation. Use `await anext(reader)` for one message, `async for message in reader` for a loop, or `await reader.get(timeout=2.0)` for a bounded wait. A zero timeout returns only a result that is already available. Cancelling a wait leaves the reader open and keeps any message it has already pulled for your next call. A second concurrent read raises `BusyError`. Exit the reader's context or call `await reader.aclose()` to close it.

Use `await pool.feed(data, tags=["handoff"])` to write. Local and HTTPS feeds return a receipt. UDP feeds return `None` after the operating system accepts the datagram. A cancelled feed may already have written the message.

Use `plasmite.open("udp://127.0.0.1:9701/sensors", source="sensor-west")` to label new UDP messages. With either the synchronous or async pool, `feed(payload, format="raw")` sends bytes into the message's `data.bytes` field.

See [Python feed and read benchmarks](https://github.com/sandover/plasmite/blob/main/docs/performance/plain-loops.md) for synchronous and asyncio results.

## Building from source

From the repo root, build and stage the native library and run the binding tests.

```bash
just bindings-python-test
```

Wheels load their bundled library. An unbundled source install uses the operating system's library search path. From `bindings/python`, run `PLASMITE_SDK_DIR=/path/to/sdk uv build --wheel` to build a wheel that bundles that SDK's library and CLI.
