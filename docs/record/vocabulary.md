# Plasmite 2.0 API vocabulary proposal

Open a pool, start following, then feed a message. Opening a reader fixes its start position, so the reader sees a message fed between opening it and pulling the first item. The examples below show the proposed 2.0 API in each interface. Judge the proposal mainly by how they read.

Each language gets the same model in its own idiom. Names, units and cleanup follow what that language's standard library already does, so the API feels native: Rust pools open like files and readers behave like channel receivers, Python opens pools like `gzip.open` and uses context managers, JavaScript uses `await using`, and Go uses `context` and range loops.

## Open, resume and wait

Each example prints the hello message, reads the first message after a saved
sequence, and waits for one message tagged `reply`. A real application saves
its checkpoint, the sequence of the last message it finished handling, and
resumes with `after` that checkpoint. The examples keep it in memory and
reopen the reader.

### CLI

The CLI uses retained messages so you can run the example in one terminal.
To watch for new messages in another terminal, start `plasmite follow` before
feeding, or pass a checkpoint with `--after`.

```sh
pool=./events.plasmite
plasmite feed "$pool" --create '{"hello":"world"}' >/dev/null
first=$(plasmite fetch "$pool" --last 1)
printf '%s\n' "$first"
seen=$(printf '%s\n' "$first" | jq -er '.seq')

plasmite feed "$pool" '{"step":"resumed"}' >/dev/null
second=$(plasmite fetch "$pool" --after "$seen")
printf '%s\n' "$second"
seen=$(printf '%s\n' "$second" | jq -er '.seq')

empty=$(plasmite follow "$pool" --after "$seen" --tag reply --one --timeout 10ms)
test -z "$empty"
plasmite feed "$pool" '{"ignored":true}' >/dev/null
plasmite feed "$pool" --tag reply '{"step":"reply"}' >/dev/null
plasmite follow "$pool" --after "$seen" --tag reply --one --timeout 2s
```

### Rust

```rust
use plasmite::Pool;
use std::{collections::BTreeMap, time::Duration};

fn main() -> Result<(), plasmite::Error> {
    let pool = Pool::options().create(true).open("./rust.plasmite")?;
    let mut reader = pool.follow()?;
    pool.feed(&BTreeMap::from([("hello", "world")]))?;
    let first = reader.recv()?;
    println!("{first}");
    drop(reader);

    pool.feed(&BTreeMap::from([("step", "resumed")]))?;
    let mut reader = pool.reader().after(first.seq()).follow()?;
    println!("{}", reader.recv()?);
    drop(reader);

    let mut reader = pool.reader().tags(["reply"]).follow()?;
    assert!(reader.recv_timeout(Duration::from_millis(10))?.is_none());
    pool.feed(&BTreeMap::from([("ignored", true)]))?;
    pool.writer().tags(["reply"]).feed(&BTreeMap::from([("step", "reply")]))?;
    if let Some(reply) = reader.recv_timeout(Duration::from_secs(2))? {
        println!("{reply}");
    }
    Ok(())
}
```

### Python

```python
import plasmite

with plasmite.open("./python.plasmite", create=True) as pool:
    with pool.follow() as reader:
        pool.feed({"hello": "world"})
        first = reader.get()
        print(first)

    pool.feed({"step": "resumed"})
    with pool.follow(after=first.seq) as reader:
        print(reader.get())

    with pool.follow(tags=["reply"]) as reader:
        assert reader.get(timeout=0.01) is None
        pool.feed({"ignored": True})
        pool.feed({"step": "reply"}, tags=["reply"])
        reply = reader.get(timeout=2.0)
        if reply is not None:
            print(reply)
```

### Async Python

```python
import asyncio
from plasmite import aio

async def main():
    async with aio.open("./async-python.plasmite", create=True) as pool:
        async with pool.follow() as reader:
            await pool.feed({"hello": "world"})
            first = await reader.get()
            print(first)

        await pool.feed({"step": "resumed"})
        async with pool.follow(after=first.seq) as reader:
            print(await reader.get())

        async with pool.follow(tags=["reply"]) as reader:
            assert await reader.get(timeout=0.01) is None
            await pool.feed({"ignored": True})
            await pool.feed({"step": "reply"}, tags=["reply"])
            reply = await reader.get(timeout=2.0)
            if reply is not None:
                print(reply)

asyncio.run(main())
```

### JavaScript

Use Node.js 24 or newer.

```js
import assert from "node:assert/strict";
import { openPool } from "plasmite";

await using pool = await openPool("./node.plasmite", { create: true });
let checkpoint;
{
    await using reader = await pool.follow();
    await pool.feed({ hello: "world" });
    const first = await reader.read();
    console.log(JSON.stringify(first));
    checkpoint = first.seq;
}

await pool.feed({ step: "resumed" });
{
    await using reader = await pool.follow({ after: checkpoint });
    console.log(JSON.stringify(await reader.read()));
}

await using reader = await pool.follow({ tags: ["reply"] });
assert.equal(await reader.read({ timeoutMs: 10 }), null);
await pool.feed({ ignored: true });
await pool.feed({ step: "reply" }, { tags: ["reply"] });
const reply = await reader.read({ timeoutMs: 2000 });
if (reply !== null) {
    console.log(JSON.stringify(reply));
}
```

### Go

Use Go 1.24 or newer.

```go
package main

import (
    "context"
    "errors"
    "fmt"
    "log"
    "time"

    "github.com/sandover/plasmite/bindings/go/v2"
)

func main() {
    if err := run(context.Background()); err != nil {
        log.Fatal(err)
    }
}

func run(ctx context.Context) error {
    pool, err := plasmite.Open(ctx, "./go.plasmite", plasmite.Create)
    if err != nil {
        return err
    }
    defer pool.Close()

    firstReader, err := pool.Follow(ctx)
    if err != nil {
        return err
    }
    if _, err := pool.Feed(ctx, map[string]string{"hello": "world"}); err != nil {
        firstReader.Close()
        return err
    }
    first, err := firstReader.Next(ctx)
    firstReader.Close()
    if err != nil {
        return err
    }
    fmt.Println(first)

    if _, err := pool.Feed(ctx, map[string]string{"step": "resumed"}); err != nil {
        return err
    }
    resumed, err := pool.Follow(ctx, plasmite.After(first.Seq()))
    if err != nil {
        return err
    }
    second, err := resumed.Next(ctx)
    resumed.Close()
    if err != nil {
        return err
    }
    fmt.Println(second)

    tagged, err := pool.Follow(ctx, plasmite.Tags("reply"))
    if err != nil {
        return err
    }
    defer tagged.Close()
    idle, stopIdle := context.WithTimeout(ctx, 10*time.Millisecond)
    _, err = tagged.Next(idle)
    stopIdle()
    if !errors.Is(err, context.DeadlineExceeded) {
        return fmt.Errorf("expected reply wait deadline, got %v", err)
    }
    if _, err := pool.Feed(ctx, map[string]bool{"ignored": true}); err != nil {
        return err
    }
    if _, err := pool.Feed(ctx, map[string]string{"step": "reply"}, plasmite.Tags("reply")); err != nil {
        return err
    }
    wait, stopWait := context.WithTimeout(ctx, 2*time.Second)
    defer stopWait()
    reply, err := tagged.Next(wait)
    if err != nil {
        return err
    }
    fmt.Println(reply)
    return nil
}
```

### C

Every C name starts with `pls_` (`PLS_` for constants), matching the `pls`
command. A NULL client opens references against the default pool directory,
and a NULL receipt pointer skips the receipt. Use the named reader statuses to
tell a message from a timeout.

```c
#include "plasmite.h"
#include <stdio.h>
#include <string.h>

static int feed(pls_pool_t *pool, const char *json, const pls_feed_options_t *opts,
                pls_error_t **error) {
    return pls_pool_feed_json(pool, json, strlen(json), opts, NULL, error) == 0;
}

static int print_next(pls_reader_t *reader, uint64_t *seq, pls_error_t **error) {
    const pls_message_t *message = NULL;
    pls_buf_t output = {0};
    int ok = pls_reader_next(reader, 2000, &message, error) == PLS_READ_MESSAGE &&
        pls_message_to_json(message, &output, error) == 0;
    if (ok) {
        if (seq) *seq = pls_message_seq(message);
        fwrite(output.data, 1, output.len, stdout);
        putchar('\n');
    }
    pls_buf_free(&output);
    pls_message_release(message);
    return ok;
}

int main(void) {
    pls_pool_t *pool = NULL;
    pls_reader_t *reader = NULL;
    pls_error_t *error = NULL;
    const pls_message_t *empty = NULL;
    uint64_t checkpoint = 0;
    const pls_open_options_t create = { .struct_size = sizeof create, .create = 1 };
    const pls_text_t tag = { .data = (const uint8_t *)"reply", .len = 5 };
    const pls_read_options_t tagged = { .struct_size = sizeof tagged, .tags = &tag, .tags_len = 1 };
    const pls_feed_options_t reply = { .struct_size = sizeof reply, .tags = &tag, .tags_len = 1 };

    int ok = pls_pool_open(NULL, "./c.plasmite", &create, &pool, &error) == 0 &&
        pls_pool_follow(pool, NULL, &reader, &error) == 0 &&
        feed(pool, "{\"hello\":\"world\"}", NULL, &error) &&
        print_next(reader, &checkpoint, &error);
    if (ok) {
        pls_reader_free(reader);
        reader = NULL;
        const pls_read_options_t resume = {
            .struct_size = sizeof resume, .start_kind = PLS_READ_AFTER, .start_value = checkpoint };
        ok = feed(pool, "{\"step\":\"resumed\"}", NULL, &error) &&
            pls_pool_follow(pool, &resume, &reader, &error) == 0 &&
            print_next(reader, NULL, &error);
    }
    if (ok) {
        pls_reader_free(reader);
        reader = NULL;
        ok = pls_pool_follow(pool, &tagged, &reader, &error) == 0 &&
            pls_reader_next(reader, 10, &empty, &error) == PLS_READ_TIMEOUT &&
            feed(pool, "{\"ignored\":true}", NULL, &error) &&
            feed(pool, "{\"step\":\"reply\"}", &reply, &error) &&
            print_next(reader, NULL, &error);
    }
    if (error) fprintf(stderr, "%s\n", error->message);
    pls_message_release(empty);
    pls_reader_free(reader);
    pls_pool_free(pool);
    pls_error_free(error);
    return ok ? 0 : 1;
}
```

## Shared behavior

| Operation | Local file | HTTPS | UDP |
| --- | --- | --- | --- |
| `open(ref)` | Resolve a name relative to the pool directory, or open a path. Look up the existing pool. | Resolve the pool on the server and check that it exists. | Prepare the address and pool name. No existence check on open. |
| `open(ref, create=true)` | Create a missing pool with defaults. Open an existing pool as is. | Same behavior, subject to server permissions. | Return `Usage` before sending a datagram. |
| `feed` | Return a receipt with the committed `seq` and `time`. | Return the same receipt. The access key supplies `sender`. | Return no receipt, after the socket accepts the datagram. |
| `fetch` and `follow` | Return a reader, with the current history and live defaults. | Same selection and reader lifecycle. | Use the same selections and expose gap and progress events where supported. Count delivery in arrival order. |
| Message time | Exact Unix nanoseconds. | Same value as the stored message. | Same value on received stored messages. |

One verb opens every reference, the same strings the CLI accepts: `Pool::open` in Rust, `plasmite.open` in Python, `openPool` in JavaScript, `plasmite.Open` in Go and `pls_pool_open` in C. Each opens against the default pool directory without creating a client. An explicit client remains for another directory or shared settings. Node and async Python open remote references asynchronously. Pool administration keeps `create_pool`, `list_pools`, `info` and `delete_pool` where the transport supports them.

`fetch` stops at the boundary it saw on open. `follow` starts with new messages unless a caller asks for history. Permissions and pool replacement semantics continue to apply. Calling for the next message while another call on the same reader is pending reports `Busy` and leaves the first call intact. An application stops a reader by leaving its scope or closing it; Go also honors context cancellation, and JavaScript honors iterator cleanup. Error names use the nine kinds in the contract.

## Reading

Every reader offers three ways to take the next message: wait as long as it takes, wait with a deadline, and iterate. A deadline that passes returns "no message" and leaves the reader open.

| Interface | Wait | Wait with a deadline | Iterate |
| --- | --- | --- | --- |
| Rust | `reader.recv()?` | `reader.recv_timeout(Duration::from_secs(2))?` returns `Option<Message>` | `for message in reader { let message = message?; }` |
| Python | `reader.get()` | `reader.get(timeout=2.0)` returns `None` | `for message in reader:` |
| Async Python | `await reader.get()` | `await reader.get(timeout=2.0)` returns `None` | `async for message in reader:` |
| JavaScript | `await reader.read()` | `await reader.read({ timeoutMs: 2000 })` resolves to `null` | `for await (const message of reader)` |
| Go | `reader.Next(ctx)` | a context with a deadline, which returns `context.DeadlineExceeded` | `for message, err := range reader.All()` |
| C | `pls_reader_next(reader, PLS_WAIT_FOREVER, …)` | `pls_reader_next(reader, 2000, …)` returns `PLS_READ_TIMEOUT` | a loop over `pls_reader_next` |
| CLI | `follow` | `follow --timeout 2s` | `follow` |
| MCP | `plasmite_follow` | `timeout_ms: 2000` | repeat with `next_seq` |

Waits use each language's native unit, and every name that takes a bare number says its unit: `Duration` in Rust, float seconds named `timeout` in Python, milliseconds named `timeoutMs` in JavaScript and `timeout_ms` in MCP, `context` deadlines in Go, milliseconds in C, and unit-bearing durations such as `2s` on the CLI. Python's `next(reader)` also works and waits like `reader.get()`.

Three options choose where a read starts, and a read takes at most one:

- `since` starts at a sequence or a time, inclusive.
- `after` starts just past a sequence: pass the last sequence you handled.
- `last` starts with the N most recent messages.

`tags` filters what the reader returns. Rust and Go take these through a builder or option functions, so the common case needs no options at all:

```rust
let reader = pool.reader().after(checkpoint).tags(["deploy"]).follow()?;   // or .fetch()?
```

```go
reader, err := pool.Follow(ctx, plasmite.After(checkpoint), plasmite.Tags("deploy"))
```

Python and JavaScript take keyword or object options: `pool.follow(after=checkpoint, tags=["deploy"])` and `pool.follow({ after: checkpoint, tags: ["deploy"] })`. C sets `start_kind` to `PLS_READ_AFTER`, the CLI takes `--after`, and HTTP takes an `after` query parameter. MCP results already return `next_seq`, which callers pass as `since`.

## Resume or wait for a reply

Save sequence `n` after your application finishes handling it. On restart,
open a follow `after` `n`. If the pool reports `RetentionGap`, use pool info
to see what remains. Advance to the first retained message only if your
application can accept the gap. The examples below use an existing `pool` for
`events`.

| Interface | Resume after the checkpoint | Wait up to two seconds for one new message tagged `reply` |
| --- | --- | --- |
| CLI | `plasmite follow events --after "$n"` | `plasmite follow events --tag reply --one --timeout 2s` |
| Rust | `pool.reader().after(n).follow()?` | `pool.reader().tags(["reply"]).follow()?.recv_timeout(Duration::from_secs(2))?` |
| Python | `pool.follow(after=n)` | `with pool.follow(tags=["reply"]) as reader: message = reader.get(timeout=2)` |
| Async Python | `pool.follow(after=n)` | `async with pool.follow(tags=["reply"]) as reader: message = await reader.get(timeout=2)` |
| JavaScript | `await pool.follow({ after: n })` | `await using reader = await pool.follow({ tags: ["reply"] }); const message = await reader.read({ timeoutMs: 2000 });` |
| Go | `pool.Follow(ctx, plasmite.After(n))` | Open with `pool.Follow(ctx, plasmite.Tags("reply"))`. Give `reader.Next` a two-second context and check for `context.DeadlineExceeded`. |
| C | Set `start_kind = PLS_READ_AFTER` and `start_value = n` in `pls_read_options_t`, then call `pls_pool_follow`. | Open with one tag span for `reply`. Call `pls_reader_next(reader, 2000, &message, &error)` and check for `PLS_READ_MESSAGE` or `PLS_READ_TIMEOUT`. |

Open the tagged reader before sending the request that can provoke a reply.
The reader fixes its starting sequence during the open, so the reply can
arrive before the first wait. The same start rule applies when resuming
from a checkpoint.

An async Python reader opens when its `async with` block starts. Awaiting
`pool.follow(...)` without a block also opens it, for code that manages the
reader's lifetime itself.

## Writing

`feed` takes the value and nothing else in the common case. Tags, durability and the message source are options:

| Interface | Feed with options |
| --- | --- |
| Rust | `pool.writer().tags(["deploy"]).durability(Durability::Flush).feed(&value)?` |
| Python | `pool.feed(value, tags=["deploy"], durability="flush")` |
| JavaScript | `await pool.feed(value, { tags: ["deploy"], durability: "flush" })` |
| Go | `pool.Feed(ctx, value, plasmite.Tags("deploy"), plasmite.Flush)` |
| CLI | `plasmite feed events --tag deploy --durability flush '{…}'` |

`feed` returns a receipt holding the committed `seq` and `time`, the same two fields MCP returns. The caller already holds the data, so the receipt doesn't copy it back. A UDP feed has no commit to report: Rust and Python return `None`, JavaScript returns `null`, Go returns a zero `Receipt`, and C leaves the receipt untouched. The CLI prints the receipt as one JSON line.

The durability values are `fast` and `flush`, with enum spelling in typed interfaces. A Rust `writer()` keeps its options for repeated feeds, which suits a sensor loop. Rust `feed` takes `&self` and accepts any value that implements `Serialize`; `message.data::<T>()` decodes into a struct. Go accepts any value `encoding/json` can marshal. Go option names carry no `With` prefix, and options without arguments are plain values: `plasmite.Tags` works for both reads and feeds, and `plasmite.Create` and `plasmite.Flush` read as plain words.

## Batches

Devices and forwarders often write and read bursts of small messages. The batch forms use the word "many" in every interface:

| Interface | Feed a batch | Read a batch |
| --- | --- | --- |
| Rust | `pool.feed_many(&values)?` returns `Vec<Receipt>` | `reader.recv_many(&mut buffer, max)?`, like Tokio's channel |
| Python | `pool.feed_many(values, tags=["imu"])` returns a list of receipts | `reader.get_many(max=100, timeout=None)` returns a list |
| JavaScript | `await pool.feedMany(values, { tags: ["imu"] })` | `await reader.readMany({ max: 100, timeoutMs })` |
| Go | `pool.FeedMany(ctx, values, plasmite.Tags("imu"))` | `reader.NextMany(ctx, 100)` |
| C | `pls_pool_feed_many_json(…)` | `pls_reader_next_many(…)` |

A batch feed takes the same options as `feed`, commits all of its messages or none of them, and gives each message its own sequence and time. A batch read waits like the single read until at least one message is available, then returns everything already available up to `max`. The CLI batches piped input to `feed` automatically and needs no option.

## Messages

Every message has `seq`, `time`, `meta` and `data`. `meta` holds `tags`, `sender` when a server verified the writer's access key, `source` when the writer declared one, and `types` when `data` holds bytes.

- **Sequences are native integers.** Rust, Go and C use `u64`. Python uses `int`. JavaScript uses `number`, so `JSON.stringify` and arithmetic work without `bigint`; a pool would need 285 years at a million messages a second to pass 2^53, and the binding throws rather than round if one ever does.
- **Time stays lossless.** Use an integer of nanoseconds in Python, a `bigint` in JavaScript, and nanosecond-capable native types in Rust and Go. A coarser native conversion, such as Python's `message.datetime`, is a convenience beside the exact value. CLI JSON keeps its RFC 3339 spelling.
- **Messages print as JSON.** Rust implements `Display`, Go implements `String`, Python's `str(message)` gives the JSON line, and a JavaScript message implements `toJSON`, so `JSON.stringify(message)` and `String(message)` give the same line the CLI prints.
- **The stored JSON is available as is.** `message.json` (`message.json()` in Rust, `message.JSON()` in Go) returns the message's stored JSON without parsing it, and `feed_json` (`feedJson`, `FeedJSON`, `pls_pool_feed_json`) stores JSON text without building a value first. Applications that use their own JSON library or forward messages use these to skip a parse.
- **Source.** `meta.source` is a short, self-declared name such as `claude:api` or `kitchen-pi`. A process sets it once through the `PLASMITE_SOURCE` environment variable, the CLI's `--source` option, or `source` when opening a pool. The MCP server uses the client's announced name when nothing else sets one. Forwarding keeps a message's source and replaces its sender. Anyone can claim any source; access keys provide trust.

## Bytes and encodings

Every 2.0 pool stores its messages as plaintext JSON, one message per line. The interfaces offer no storage choice: `pool create` and `open` take no format option, and "plaintext" names the file format in its specification, not an API term.

**Bytes are ordinary values.** Feed `bytes` in Python, a `Buffer` or `Uint8Array` in JavaScript, `[]byte` in Go or `Vec<u8>` in Rust, and the reader gets the same type back. In the file and in every JSON line, a byte field is a Base64 string, and `meta.types` names the fields that hold bytes, so any JSON reader can recover them and a JSON pipe such as `plasmite follow a | plasmite feed b` keeps them as bytes.

**JSON is the only message encoding.** The CLI, HTTP, UDP, MCP and every library read and write JSON. Plasmite has no binary encoding of its own. Data in another format, such as a Lite3 object, a CBOR document or a packed sensor struct, travels as a byte field: Plasmite carries it unchanged and never interprets it. The application converts at its own edge, for example with `pylite3` for Lite3.

## Open question to settle by measurement

- **JSON pass-through.** Measure the gain on retained reads through the existing fetch and follow APIs. Include starts by sequence and timestamp, and a follow that catches up before waiting for live messages.
