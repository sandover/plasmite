# Plasmite API examples

Each example on this page does the same job in a different interface: the CLI, Rust, Python, Node, Go and C all use the same verbs, read options and message fields, so you can compare them or copy the one you need. CI runs every example as written. [Names across interfaces](record/vocabulary.md) lists the equivalents side by side. For the full API, see the [Rust](../README-crate.md), [Python](../bindings/python/README.md), [Node](../bindings/node/README.md) and [Go](../bindings/go/README.md) guides and the [C header](../include/plasmite.h).

## Open, resume and wait

Each example prints three messages. It feeds `hello` (sequence 1) and reads it. It feeds `resumed` (2) and reads it by resuming after sequence 1. Then it waits for a message tagged `reply`: a 10 ms wait comes back empty, an untagged message (3) passes by, and the tagged reply (4) arrives within the 2-second limit.

A real application saves a checkpoint, the sequence of the last message it finished handling, and resumes with `after` that checkpoint when it restarts. These examples keep the checkpoint in memory. `after N` starts at sequence N+1, while `since N` starts at N itself, which suits MCP readers that save the `next_seq` a read returns.

### CLI

The CLI version reads with `fetch` so it runs in one terminal, then uses `follow --after` to wait for the reply.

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

### Node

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

Every C name starts with `pls_` (`PLS_` for constants), matching the `pls` command. A NULL client opens references against the default pool directory, and a NULL receipt pointer skips the receipt. Use the named reader statuses to tell a message from a timeout.

```c
#include "plasmite.h"
#include <stdio.h>
#include <string.h>

static int feed(pls_pool_t *pool, const char *json, const pls_feed_options_t *opts,
                pls_error_t **error) {
    return pls_pool_feed_json(pool, (const uint8_t *)json, strlen(json), opts, NULL, error) == 0;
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
