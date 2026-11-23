# Plasmite 2.0 API vocabulary proposal

Open a pool, start following, then feed a message. Opening a reader fixes its
start position, so the reader will see a write between open and the first pull.
The following examples show the proposed API for approval.

## Hello world

CLI, with the listener running in a separate terminal before feeding:

```sh
plasmite follow events --create --one
plasmite feed events '{"hello":"world"}'
```

Rust:

```rust
let client = plasmite::Client::default();
let pool = client.open_pool("events", OpenOptions::new().create(true))?;
let mut writer = client.open_pool("events", OpenOptions::new())?;
let mut reader = pool.follow(Read::default())?;
writer.feed(&serde_json::json!({"hello":"world"}), Feed::default())?;
let message = reader.next_message()?.expect("live read");
println!("{}", String::from_utf8(message.to_json()?)?);
```

Python:

```python
import plasmite

with plasmite.open_pool("events", create=True) as pool:
    with pool.follow() as reader:
        pool.feed({"hello": "world"})
        print(reader.next().data)
```

Async Python:

```python
from plasmite import aio

async with await aio.open_pool("events", create=True) as pool:
    async with pool.follow() as reader:
        await pool.feed({"hello": "world"})
        print((await reader.next()).data)
```

JavaScript:

```js
import { openPool } from "plasmite";
const pool = await openPool("events", { create: true });
try {
  const reader = await pool.follow();
  try {
    await pool.feed({ hello: "world" });
    console.log((await reader.next()).value.data);
  } finally {
    await reader.return();
  }
} finally {
  pool.close();
}
```

Go, in a function that returns an error:

```go
pool, err := client.OpenPool(ctx, "events", plasmite.WithCreate(true))
if err != nil { return err }
defer pool.Close()
reader, err := pool.Follow(ctx)
if err != nil { return err }
defer reader.Close()
if _, err := pool.Feed(ctx, map[string]string{"hello": "world"}); err != nil { return err }
message, err := reader.Next(ctx)
if err != nil { return err }
fmt.Println(message)
```

C, showing status checks and borrowed data lifetime:

```c
plsm_pool_t *pool = NULL;
plsm_reader_t *reader = NULL;
plsm_error_t *error = NULL;
const plsm_message_t *receipt = NULL, *message = NULL;
const char json[] = "{\"hello\":\"world\"}";
plsm_buf_t output = {0};
if (plsm_pool_open(client, "events", &open_with_create, &pool, &error) == 0 &&
    plsm_pool_follow(pool, NULL, &reader, &error) == 0 &&
    plsm_pool_feed(pool, PLSM_INPUT_JSON, json, sizeof json - 1,
                   NULL, &receipt, &error) == 0 &&
    plsm_reader_next(reader, 1000, &message, &error) == PLSM_READ_MESSAGE &&
    plsm_message_to_json(message, &output, &error) == 0) {
    fwrite(output.data, 1, output.len, stdout);
    putchar('\n');
}
plsm_buf_free(&output);
plsm_message_release(message);
plsm_message_release(receipt);
if (reader) plsm_reader_free(reader);
if (pool) plsm_pool_free(pool);
if (error) plsm_error_free(error);
```

## Shared behavior

| Operation | Local file | HTTPS | UDP |
| --- | --- | --- | --- |
| `open_pool(ref)` | Resolve a name relative to the client directory, or open a path. Look up the existing pool. | Resolve the pool on the server and check that it exists. | Prepare the address and pool name. No existence check on open. |
| `open_pool(ref, create=true)` | Create a missing pool with defaults. Open an existing pool as is. | Same behavior, subject to server permissions. | Return `Usage` before sending a datagram. |
| `feed` | Return the committed message, with `seq` and `time`. | Return the committed message. The authenticated access key supplies the sender. | Return after the socket accepts the datagram. There is no commit receipt. |
| `fetch` and `follow` | Return a `Reader`, with the current history and live defaults. | Same selection and reader lifecycle. | Use the same selections and expose gap and progress events where supported. Count delivery in arrival order. |
| Message time | Exact Unix nanoseconds. | Same value as the stored message. | Same value on received stored messages. |

Use the existing local, HTTPS and UDP implementations underneath the shared
entry point. Node and async Python open remote references asynchronously. The
CLI uses the same reference interpretation. Pool administration keeps
`create_pool`, `list_pools`, `info` and `delete_pool` where the transport
supports them.

`fetch` stops at the boundary it saw on open. `follow` starts with new messages
unless a caller asks for history. After handling sequence N, reopen at N+1 and
handle `RetentionGap` explicitly. Permissions and pool replacement semantics
continue to apply. A per-call wait can expire while the reader stays open.
Calling `next` a second time while the first is pending reports `Busy` and
leaves the first call intact. An application stops the reader by exiting its
scope or closing it. Go also honors context cancellation and JavaScript honors
standard iterator cleanup. Error names use the nine kinds in the contract.

Use milliseconds for numeric waits, named `wait_ms` or `waitMs` as the
language's casing dictates. The CLI accepts unit-bearing durations. Rust and
Go accept their native duration or context types. Keep the stored `time`
lossless in every binding. Use an integer in Python, a `bigint` in JavaScript,
and native nanosecond-capable time types in Rust and Go. A coarse native
conversion is an optional convenience. CLI JSON keeps its RFC 3339 spelling.

Pass `tags` and `durability` as feed options. The durability values are
`fast` and `flush`, with idiomatic enum spelling in typed interfaces. Prefer
`With` for Go options that modify an operation. Keep the read options
`since`, `last` and `tags` with their current behavior.

## Encodings

Every 2.0 pool stores its messages as plaintext JSON, one message per line.
The interfaces offer no storage choice: `pool create` and `open_pool` take no
format option, and "plaintext" names the file format in its specification, not
an API term. JSON is the default encoding everywhere. Lite3 is the one binary
encoding, offered at the edges for callers that want it. Plasmite converts
between Lite3 and the stored JSON when a message enters or leaves a pool.

| Choice | Proposed name | Meaning |
| --- | --- | --- |
| One message's encoded payload | `binary` in a language format option, `message.to_binary()` for export | The Lite3 bytes of one message with data and metadata, converted from the stored JSON. |
| CLI and HTTP framing | CLI `binary` for a stream, `binary-raw` for a single payload | `PLS2` frames on the CLI and the existing framing rules over HTTP. The HTTP media types should identify Lite3 precisely on the wire. Which framing each path uses by default depends on the network and pipe format decision; JSON lines may become the default for HTTP reads and pool-to-pool pipes. |

Each place that offers `binary` says once that Plasmite's binary encoding is
Lite3, with a link. Before changing the C ABI or wire names, check one
CLI-to-API forwarding path in each direction and a remote old-format failure.
Update the spec and upgrade guide with the chosen names. `Message` keeps
selective field access and exact export of its stored JSON. Binary export
becomes a conversion, and the view types that read stored Lite3 without copying
leave the public interface with binary storage.
