# plasmite

Plasmite makes interprocess communication easy for programs, people, and agents. Programs send and receive JSON messages through a pool, a bounded plaintext file on disk. The pool keeps recent messages after writers exit. When it fills, new messages overwrite the oldest ones. Local pools need no server or broker.

Three verbs cover almost everything:

- `feed` writes a message.
- `follow` waits for new messages.
- `fetch` reads what the pool holds and stops.

This crate is the Rust library and the `plasmite` CLI. Python, Node, Go and C libraries share the same model.

## Quick start

In a Rust project, add the crate and the JSON library used by the example.

```bash
cargo add plasmite serde_json
```

See the [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) to compare opening a pool, resuming, and waiting for a tagged reply across languages.

```rust
use plasmite::Pool;
use serde_json::json;

fn main() -> Result<(), plasmite::Error> {
    let pool = Pool::options().create(true).open("events")?;
    let mut reader = pool.follow()?;
    pool.feed(&json!({"hello": "world"}))?;
    println!("{}", reader.recv()?);
    Ok(())
}
```

Opening the reader fixes its position before your first pull. Feed and follow can share one pool handle. Each reader keeps the same pool and can outlive the handle that opened it.

`plasmite::Pool::open("events")` opens an existing pool in the default directory. Use `Client::new().with_pool_dir(path)` for another directory, or pass a path such as `./events.plasmite` to choose a specific file. `Pool::options().create(true)` creates a missing pool with the default size. `client.create_pool(name, PoolOptions::new(size_bytes))` sets a different size. `pool.info()` shows the bounds and optional description.

## Read and resume

`follow` starts at the next new message. `fetch` reads retained history and finishes at the boundary it saw when it opened. To select a position or tags, use the pool's reader options.

```rust
use plasmite::{Error, Pool};

fn recent() -> Result<(), Error> {
    let pool = Pool::options().create(true).open("events")?;
    for message in pool.reader().last(10).tags(["deploy"]).fetch()? {
        println!("{}", message?);
    }
    Ok(())
}
```

Call `recv()` to wait for one message or `recv_timeout(Duration::from_secs(2))` to bound the wait. A timeout leaves the reader open. Save the last sequence you handled and reopen using `pool.reader().after(saved).follow()`. If the pool overwrote unread messages, `ErrorKind::RetentionGap` carries the first missing and next available sequence. Drop or close the reader when you finish.

Call `reader.recv_many(&mut buffer, max)` to wait for one message and append up to `max` available messages to the buffer. With a positive `max`, a return of zero means the read has ended.

## Feed and forward

The common case takes any value that implements `serde::Serialize`. Use a writer to keep options across repeated writes.

```rust
use plasmite::{Durability, Error, Pool};
use serde_json::json;

fn publish() -> Result<(), Error> {
    let pool = Pool::options().create(true).open("events")?;
    let writer = pool.writer().tags(["deploy"]).durability(Durability::Flush);
    writer.feed(&json!({"step": "test", "status": "ok"}))?;
    Ok(())
}
```

Use `feed_json` for a JSON object you already encoded. `forward(&message)` keeps the data, tags and declared source. The destination assigns a new sequence and time. A keyed server write records the destination access key as the sender.

Call `pool.feed_many(&values)` or `writer.feed_many(&values)` to commit a local or HTTPS batch together. Plasmite validates every entry before publishing and returns the receipts in input order.

`message.seq()` returns the sequence and `message.time()` returns a nanosecond-precision `SystemTime`. `message.data::<T>()` decodes into a Rust type. Use `message.json()` for the JSON envelope. A message keeps its own storage after the pool closes or overwrites it.

## HTTPS and UDP

Open a shared HTTPS pool by URL with the same functions. Run `plasmite access connect` first if the server needs a key. A local or HTTPS feed returns `Some(Receipt)` with the committed sequence and time.

For an existing UDP pool, open a reference such as `udp://127.0.0.1:9701/events`. UDP offers no creation or pool inspection. A successful send returns `None` because it cannot confirm a commit. Use `recv_event()` to see skip and progress notices alongside messages. See the [UDP contract](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) for delivery behavior and limits.

## CLI

`cargo install plasmite` installs the `plasmite` CLI and its short alias `pls`:

```bash
plasmite pool create builds                              # terminal 1: first run
plasmite follow builds                                   # terminal 1: waits
plasmite feed builds '{"step": "test", "status": "ok"}'  # terminal 2
```

The [README](https://github.com/sandover/plasmite#readme) covers the CLI, sharing pools across machines, and other install channels. The [Cookbook](https://github.com/sandover/plasmite/blob/main/docs/cookbook.md) has task-by-task recipes. See the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) for pool sizes, message sizes and transport capacity.

## License

MIT
