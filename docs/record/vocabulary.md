# Plasmite 2.0 API vocabulary proposal

Open a pool, start following, then feed a message. Opening a reader fixes its start position, so the reader sees a message fed between opening it and pulling the first item. The examples below show the proposed 2.0 API in each interface. Judge the proposal mainly by how they read.

Each language gets the same model in its own idiom. Names, units and cleanup follow what that language's standard library already does, so the API feels native: Rust readers behave like channel receivers, Python uses `next()` and context managers, JavaScript uses `await using`, and Go uses `context` and range loops.

## Open, resume and wait

Each example prints the hello message, reads the first message after a saved
sequence, and waits for one message tagged `reply`. A real application saves
its checkpoint after it finishes handling the message. The examples keep it
in memory and reopen the reader.

### CLI

The CLI uses retained messages so you can run the example in one terminal.
To watch for new messages in another terminal, start `plasmite follow` before
feeding, or pass the next sequence explicitly.

```sh
pool=./events.plasmite
plasmite feed "$pool" --create '{"hello":"world"}' >/dev/null
first=$(plasmite follow "$pool" --last 1 --one --timeout 2s)
printf '%s\n' "$first"
next=$(printf '%s\n' "$first" | jq -er '.seq + 1')

plasmite feed "$pool" '{"step":"resumed"}' >/dev/null
second=$(plasmite follow "$pool" --since "$next" --one --timeout 2s)
printf '%s\n' "$second"
next=$(printf '%s\n' "$second" | jq -er '.seq + 1')

empty=$(plasmite follow "$pool" --since "$next" --tag reply --one --timeout 10ms)
test -z "$empty"
plasmite feed "$pool" '{"ignored":true}' >/dev/null
plasmite feed "$pool" --tag reply '{"step":"reply"}' >/dev/null
plasmite follow "$pool" --since "$next" --tag reply --one --timeout 2s
```

### Rust

```rust
use plasmite::OpenOptions;
use std::{collections::BTreeMap, time::Duration};

fn main() -> Result<(), plasmite::Error> {
    let pool = OpenOptions::new().create(true).open("./rust.plasmite")?;
    let mut reader = pool.follow()?;
    pool.feed(&BTreeMap::from([("hello", "world")]))?;
    let first = reader.recv()?;
    println!("{first}");
    drop(reader);

    pool.feed(&BTreeMap::from([("step", "resumed")]))?;
    let mut reader = pool.reader().since(first.seq() + 1).follow()?;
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

with plasmite.open_pool("./python.plasmite", create=True) as pool:
    with pool.follow() as reader:
        pool.feed({"hello": "world"})
        first = next(reader)
        print(first)

    pool.feed({"step": "resumed"})
    with pool.follow(since=first.seq + 1) as reader:
        print(next(reader))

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
    async with aio.open_pool("./async-python.plasmite", create=True) as pool:
        async with await pool.follow() as reader:
            await pool.feed({"hello": "world"})
            first = await anext(reader)
            print(first)

        await pool.feed({"step": "resumed"})
        async with await pool.follow(since=first.seq + 1) as reader:
            print(await anext(reader))

        async with await pool.follow(tags=["reply"]) as reader:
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
    console.log(String(first));
    checkpoint = first.seq;
}

await pool.feed({ step: "resumed" });
{
    await using reader = await pool.follow({ since: checkpoint + 1n });
    console.log(String(await reader.read()));
}

await using reader = await pool.follow({ tags: ["reply"] });
assert.equal(await reader.read({ timeoutMs: 10 }), null);
await pool.feed({ ignored: true });
await pool.feed({ step: "reply" }, { tags: ["reply"] });
const reply = await reader.read({ timeoutMs: 2000 });
if (reply !== null) {
    console.log(String(reply));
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
    pool, err := plasmite.Open(ctx, "./go.plasmite", plasmite.Create())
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
    resumed, err := pool.Follow(ctx, plasmite.Since(first.Seq()+1))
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
command. Use the named reader statuses to tell a message from a timeout.

```c
#include "plasmite.h"
#include <stdio.h>
#include <string.h>

static int feed(pls_pool_t *pool, const char *json, const pls_feed_options_t *opts,
                pls_error_t **error) {
    const pls_message_t *receipt = NULL;
    int result = pls_pool_feed(pool, PLS_FEED_JSON, json, strlen(json), opts, &receipt, error);
    pls_message_release(receipt);
    return result == 0;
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
    pls_client_t *client = NULL;
    pls_pool_t *pool = NULL;
    pls_reader_t *reader = NULL;
    pls_error_t *error = NULL;
    const pls_message_t *empty = NULL;
    uint64_t checkpoint = 0;
    pls_open_options_t create = { sizeof create, 1, NULL };
    const pls_text_t tag = { (const uint8_t *)"reply", 5 };
    const pls_read_options_t tagged = { sizeof tagged, PLS_READ_DEFAULT, 0, &tag, 1 };
    const pls_feed_options_t reply = { sizeof reply, 0, &tag, 1 };

    int ok = pls_client_new(".", &client, &error) == 0 &&
        pls_pool_open(client, "./c.plasmite", &create, &pool, &error) == 0 &&
        pls_pool_follow(pool, NULL, &reader, &error) == 0 &&
        feed(pool, "{\"hello\":\"world\"}", NULL, &error) &&
        print_next(reader, &checkpoint, &error);
    if (ok) {
        pls_reader_free(reader);
        reader = NULL;
        pls_read_options_t resume = { sizeof resume, PLS_READ_SEQUENCE, checkpoint + 1, NULL, 0 };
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
    pls_client_free(client);
    pls_error_free(error);
    return ok ? 0 : 1;
}
```

## Shared behavior

| Operation | Local file | HTTPS | UDP |
| --- | --- | --- | --- |
| `open_pool(ref)` | Resolve a name relative to the pool directory, or open a path. Look up the existing pool. | Resolve the pool on the server and check that it exists. | Prepare the address and pool name. No existence check on open. |
| `open_pool(ref, create=true)` | Create a missing pool with defaults. Open an existing pool as is. | Same behavior, subject to server permissions. | Return `Usage` before sending a datagram. |
| `feed` | Return the committed message, with `seq` and `time`. | Return the committed message. The access key supplies `sender`. | Return after the socket accepts the datagram. There is no commit receipt. |
| `fetch` and `follow` | Return a reader, with the current history and live defaults. | Same selection and reader lifecycle. | Use the same selections and expose gap and progress events where supported. Count delivery in arrival order. |
| Message time | Exact Unix nanoseconds. | Same value as the stored message. | Same value on received stored messages. |

One entry point opens every reference, the same strings the CLI accepts. Each language also opens the default pool directory without creating a client: `plasmite::open_pool`, `plasmite.open_pool`, `openPool` and `plasmite.Open`. An explicit client remains for another directory or shared settings. Node and async Python open remote references asynchronously. Pool administration keeps `create_pool`, `list_pools`, `info` and `delete_pool` where the transport supports them.

`fetch` stops at the boundary it saw on open. `follow` starts with new messages unless a caller asks for history. After handling sequence N, reopen at N+1 and handle `RetentionGap` explicitly. Permissions and pool replacement semantics continue to apply. Calling for the next message while another call on the same reader is pending reports `Busy` and leaves the first call intact. An application stops a reader by leaving its scope or closing it; Go also honors context cancellation, and JavaScript honors iterator cleanup. Error names use the nine kinds in the contract.

## Reading

Every reader offers three ways to take the next message: wait as long as it takes, wait with a deadline, and iterate. A deadline that passes returns "no message" and leaves the reader open.

| Interface | Wait | Wait with a deadline | Iterate |
| --- | --- | --- | --- |
| Rust | `reader.recv()?` | `reader.recv_timeout(Duration::from_secs(2))?` returns `Option<Message>` | `for message in reader { let message = message?; }` |
| Python | `next(reader)` | `reader.get(timeout=2.0)` returns `None` | `for message in reader:` |
| Async Python | `await anext(reader)` | `await reader.get(timeout=2.0)` returns `None` | `async for message in reader:` |
| JavaScript | `await reader.read()` | `await reader.read({ timeoutMs: 2000 })` resolves to `null` | `for await (const message of reader)` |
| Go | `reader.Next(ctx)` | a context with a deadline, which returns `context.DeadlineExceeded` | `for message, err := range reader.All()` |
| C | `pls_reader_next(reader, PLS_WAIT_FOREVER, …)` | `pls_reader_next(reader, 2000, …)` returns `PLS_READ_TIMEOUT` | a loop over `pls_reader_next` |
| CLI | `follow` | `follow --timeout 2s` | `follow` |
| MCP | `plasmite_follow` | `timeout_ms: 2000` | repeat with `next_seq` |

Waits use each language's native unit, and every name that takes a bare number says its unit: `Duration` in Rust, float seconds named `timeout` in Python (as in `queue.Queue.get`), milliseconds named `timeoutMs` in JavaScript and `timeout_ms` in MCP, `context` deadlines in Go, milliseconds in C, and unit-bearing durations such as `2s` on the CLI.

Options that select messages stay `since`, `last` and `tags`. Rust and Go take them through a builder or option functions, so the common case needs no options at all:

```rust
let reader = pool.reader().since(42).tags(["deploy"]).follow()?;   // or .fetch()?
```

```go
reader, err := pool.Follow(ctx, plasmite.Since(42), plasmite.Tags("deploy"))
```

Python and JavaScript take keyword or object options: `pool.follow(since=42, tags=["deploy"])` and `pool.follow({ since: 42n, tags: ["deploy"] })`.

## Resume or wait for a reply

Save sequence `n` after your application finishes handling it. On restart, open
a follow at `n + 1`. If the pool reports `RetentionGap`, use pool info to see
what remains. Advance to the first retained message only if your application
can accept the gap. The examples below use an existing `pool` for `events`.

| Interface | Resume at the next sequence | Wait up to two seconds for one new message tagged `reply` |
| --- | --- | --- |
| CLI | `plasmite follow events --since "$((n + 1))"` | `plasmite follow events --tag reply --one --timeout 2s` |
| Rust | `pool.reader().since(n + 1).follow()?` | `pool.reader().tags(["reply"]).follow()?.recv_timeout(Duration::from_secs(2))?` |
| Python | `pool.follow(since=n + 1)` | `with pool.follow(tags=["reply"]) as reader: message = reader.get(timeout=2)` |
| Async Python | `await pool.follow(since=n + 1)` | `async with await pool.follow(tags=["reply"]) as reader: message = await reader.get(timeout=2)` |
| JavaScript | `await pool.follow({ since: n + 1n })` | `await using reader = await pool.follow({ tags: ["reply"] }); const message = await reader.read({ timeoutMs: 2000 });` |
| Go | `pool.Follow(ctx, plasmite.Since(n + 1))` | Open with `pool.Follow(ctx, plasmite.Tags("reply"))`. Give `reader.Next` a two-second context and check for `context.DeadlineExceeded`. |
| C | Set `start_kind = PLS_READ_SEQUENCE` and `start_value = n + 1` in `pls_read_options_t`, then call `pls_pool_follow`. | Open with one tag span for `reply`. Call `pls_reader_next(reader, 2000, &message, &error)` and check for `PLS_READ_MESSAGE` or `PLS_READ_TIMEOUT`. |

Open the tagged reader before sending the request that can provoke a reply.
The reader fixes its starting sequence during the open, so the reply can
arrive before the first wait. The same start rule applies when resuming
from a checkpoint.

## Writing

`feed` takes the value and nothing else in the common case. Tags, durability and the message source are options:

| Interface | Feed with options |
| --- | --- |
| Rust | `pool.writer().tags(["deploy"]).durability(Durability::Flush).feed(&value)?` |
| Python | `pool.feed(value, tags=["deploy"], durability="flush")` |
| JavaScript | `await pool.feed(value, { tags: ["deploy"], durability: "flush" })` |
| Go | `pool.Feed(ctx, value, plasmite.Tags("deploy"), plasmite.Flush)` |
| CLI | `plasmite feed events --tag deploy --durability flush '{…}'` |

The durability values are `fast` and `flush`, with enum spelling in typed interfaces. A Rust `writer()` keeps its options for repeated feeds, which suits a sensor loop. Rust `feed` takes `&self` and accepts any value that implements `Serialize`; `message.data::<T>()` decodes into a struct. Go accepts any value `encoding/json` can marshal. Go option names carry no `With` prefix: `plasmite.Tags` works for both reads and feeds, and `plasmite.Create()` and `plasmite.Flush` read as plain words.

## Messages

Every message has `seq`, `time`, `meta` and `data`. `meta` holds `tags`, `sender` when a server verified the writer's access key, and `source` when the writer declared one.

- **Time stays lossless.** Use an integer of nanoseconds in Python, a `bigint` in JavaScript, and nanosecond-capable native types in Rust and Go. A coarser native conversion, such as Python's `message.datetime`, is a convenience beside the exact value. CLI JSON keeps its RFC 3339 spelling.
- **Messages print as JSON.** Rust implements `Display`, Go implements `String`, Python's `str(message)` and JavaScript's `String(message)` give the same JSON line the CLI prints.
- **The stored JSON is available as is.** `message.json` (`message.json()` in Rust, `message.JSON()` in Go) returns the message's stored JSON without parsing it, and `feed_json` (`feedJson`, `FeedJSON`, `pls_pool_feed_json`) stores JSON text without building a value first. Applications that use their own JSON library or forward messages use these to skip a parse.
- **Source.** `meta.source` is a short, self-declared name such as `claude:api` or `kitchen-pi`. A process sets it once through the `PLASMITE_SOURCE` environment variable, the CLI's `--source` option, or `source` when opening a pool. The MCP server uses the client's announced name when nothing else sets one. Forwarding keeps a message's source and replaces its sender. Anyone can claim any source; access keys provide trust.

## Encodings

Every 2.0 pool stores its messages as plaintext JSON, one message per line. The interfaces offer no storage choice: `pool create` and `open_pool` take no format option, and "plaintext" names the file format in its specification, not an API term. JSON is the default encoding everywhere. Lite3 is the one binary encoding, offered at the edges for callers that want it. Plasmite converts between Lite3 and the stored JSON when a message enters or leaves a pool.

| Choice | Proposed name | Meaning |
| --- | --- | --- |
| One message's encoded payload | `binary` in a language format option, `message.to_binary()` for export | The Lite3 bytes of one message with data and metadata, converted from the stored JSON. |
| CLI and HTTP framing | CLI `binary` for a stream, `binary-raw` for a single payload | `PLS2` frames on the CLI and the existing framing rules over HTTP. The HTTP media types should identify Lite3 precisely on the wire. Which framing each path uses by default depends on the network and pipe format decision; JSON lines may become the default for HTTP reads and pool-to-pool pipes. |

Each place that offers `binary` says once that Plasmite's binary encoding is Lite3, with a link. Before changing the C ABI or wire names, check one CLI-to-API forwarding path in each direction and a remote old-format failure. Update the spec and upgrade guide with the chosen names. The view types that read stored Lite3 without copying leave the public interface with binary storage.

## Open questions to settle by measurement

- **Feed receipts.** `feed` returns the full committed message, which copies data the caller already holds. Measure whether returning only `seq` and `time` saves enough to justify a second result type; MCP already returns only those two.
- **JSON pass-through.** Measure the gain on retained reads through the existing fetch and follow APIs. Include starts by sequence and timestamp, and a follow that catches up before waiting for live messages.
