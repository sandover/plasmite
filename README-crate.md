# plasmite

Plasmite makes interprocess communication easy for programs, people, and agents. Programs send and receive JSON messages through a pool: a bounded ring buffer in one file on disk. The pool keeps recent messages after writers exit, and when it fills, new messages overwrite the oldest ones. Local pools need no server or broker.

Three verbs cover almost everything:

- `feed` writes a message.
- `follow` waits for new messages.
- `fetch` reads what the pool holds and stops.

This crate is the Rust library and the `plasmite` CLI. Python, Node, Go and C libraries share the same model.

## Quick start

See the [API examples](https://github.com/sandover/plasmite/blob/main/docs/record/vocabulary.md) to compare opening a pool, resuming, and waiting for a tagged reply across languages.

```rust
use plasmite::OpenOptions;
use serde_json::json;

fn main() -> Result<(), plasmite::Error> {
    let pool = OpenOptions::new().create(true).open("events")?;
    let mut reader = pool.follow()?;
    pool.feed(&json!({"hello": "world"}))?;
    println!("{}", reader.recv()?);
    Ok(())
}
```

Opening the reader fixes its position before your first pull. Feed and
follow can share one pool handle. Each reader keeps the same pool and
can outlive the handle that opened it.

`plasmite::open_pool("events")` opens an existing pool in the default
directory. Use `Client::new().with_pool_dir(path)` for another directory,
or pass a path such as `./events.plasmite` to choose a specific file.
`OpenOptions::new().create(true)` creates a missing pool with the default
size. `client.create_pool(name, PoolOptions::new(size_bytes))` sets a
different size. `pool.info()` shows the bounds and optional description.

## Read and resume

`follow` starts at the next new message. `fetch` reads retained history
and finishes at the boundary it saw when it opened. To select a position
or tags, use the pool's reader options.

```rust
use plasmite::{Error, OpenOptions};

fn recent() -> Result<(), Error> {
    let pool = OpenOptions::new().create(true).open("events")?;
    for message in pool.reader().last(10).tags(["deploy"]).fetch()? {
        println!("{}", message?);
    }
    Ok(())
}
```

Call `recv()` to wait for one message or
`recv_timeout(Duration::from_secs(2))` to bound the wait. A timeout leaves
the reader open. After handling sequence N, save N+1 and reopen using
`pool.reader().since(next).follow()`. If the pool overwrote the checkpoint,
`ErrorKind::RetentionGap` carries the first missing and next available
sequence. Drop or close the reader when you finish.

## Feed and forward

The common case takes any value that implements `serde::Serialize`.
Use a writer to keep options across repeated writes.

```rust
use plasmite::{Durability, Error, OpenOptions};
use serde_json::json;

fn publish() -> Result<(), Error> {
    let pool = OpenOptions::new().create(true).open("events")?;
    let writer = pool.writer().tags(["deploy"]).durability(Durability::Flush);
    writer.feed(&json!({"step": "test", "status": "ok"}))?;
    Ok(())
}
```

Use `feed_json` for a JSON object you already encoded. `feed_binary` takes
one Lite3 payload. `forward(&message)` keeps the data, tags and declared
source. The destination assigns a new sequence and time. A keyed server
write records the destination access key as the sender.

`message.seq()` returns the sequence and `message.time()` returns a
nanosecond-precision `SystemTime`. `message.data::<T>()` decodes into a
Rust type. Use `message.json()` for the JSON envelope or
`message.to_binary()` for the Lite3 payload. A message keeps its own storage
after the pool closes or overwrites it.

## HTTPS and UDP

Open a shared HTTPS pool by URL with the same functions. Run
`plasmite access connect` first if the server needs a key. A local or
HTTPS feed returns the committed message.

For an existing UDP pool, open a reference such as
`udp://127.0.0.1:9701/events`. UDP offers no creation or pool inspection.
A successful send returns `None` because it cannot confirm a commit.
Use `recv_event()` to see skip and progress notices alongside messages.
See the [UDP contract](https://github.com/sandover/plasmite/blob/main/spec/udp/v1/SPEC.md)
for delivery behavior and limits.

## CLI

`cargo install plasmite` installs the `plasmite` CLI and its short alias `pls`:

```bash
plasmite follow builds                                   # terminal 1: waits
plasmite feed builds '{"step": "test", "status": "ok"}'  # terminal 2
```

The [README](https://github.com/sandover/plasmite#readme) covers the CLI, sharing pools across machines, and other install channels. The [Cookbook](https://github.com/sandover/plasmite/blob/main/docs/cookbook.md) has task-by-task recipes.
See the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) for pool sizes, message sizes and transport capacity.

## License

MIT
