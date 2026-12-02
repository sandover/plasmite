# plasmite

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `feed` writes a message, `follow` waits for new ones, and `fetch` reads what the pool holds and stops. Each message carries a sequence number, a time, tags and a JSON object as its data. When a pool fills, new messages replace the oldest. Local pools need no server, and the same calls work with pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model.

This crate holds the Rust library and the `plasmite` CLI. Python, Node, Go and C libraries share the same model.

## Install

```bash
cargo add plasmite serde_json   # the library, plus serde_json for the examples
cargo install plasmite          # the plasmite CLI and its short alias, pls
```

## Quick start

Open a reader, write a message, and read it back.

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

`follow` fixes its position before it returns, so `recv` sees the feed that comes after it. A reader can outlive the pool handle that opened it. `Pool::open("events")` opens an existing pool in the default directory, `~/.plasmite/pools`, and a path such as `./events.plasmite` chooses the file directly. `create(true)` makes a missing pool at 1 MiB. Use `Client::new().with_pool_dir(path)` for another directory, and `client.create_pool(name, PoolOptions::new(size_bytes))` to choose a size.

The [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) compare opening a pool, resuming, and waiting for a tagged reply across languages.

## Read and resume

Every read starts at a position. `follow` starts at the next new message by default; `fetch` starts at the oldest retained one and stops at the last message present when it opened. `pool.reader()` sets the position and tags for either.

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

Save the last sequence you handled and reopen with `pool.reader().after(saved).follow()` to resume. If the pool overwrote unread messages, the read fails with `ErrorKind::RetentionGap`; the error's `missing()` gives the first sequence you missed and `next_seq()` the oldest one still retained.

`recv()` waits for one message. `recv_timeout(Duration::from_secs(2))` waits up to two seconds and returns `None` on timeout, leaving the reader open. Drop or close the reader when you finish.

## Feed and forward

`feed` takes any value that implements `serde::Serialize`, and a local or HTTPS feed returns `Some(Receipt)` with the committed sequence and time. A writer keeps tags and durability across repeated writes.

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

`feed_json` writes a JSON object you already encoded. `forward(&message)` keeps the data, tags and declared source, and the destination assigns a new sequence and time.

A message keeps its own storage after the pool closes or overwrites it. `message.seq()`, `message.time()` and `message.tags()` read the envelope without decoding the data. `time()` returns a nanosecond-precision `SystemTime`. `message.data::<T>()` decodes the data into a Rust type, and `message.json()` returns the full envelope. `source()` returns the writer's declared label, and `sender()` the access key name a server records for writes made with a key.

## Batches

`pool.feed_many(&values)` or `writer.feed_many(&values)` commits a local or HTTPS batch together. Plasmite validates every entry before publishing and returns the receipts in input order.

`reader.recv_many(&mut buffer, max)` waits for one message, then appends up to `max` available messages to the buffer. With a positive `max`, a return of zero means the read has ended.

## HTTPS and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL, such as `https://pools.example.net:9743/events`.

For an existing UDP pool, open a reference such as `udp://127.0.0.1:9701/events`. UDP can't create or inspect pools. A send returns `None` because UDP can't confirm a commit. Use `recv_event()` to see skip and progress notices alongside messages. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery, and the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) cover pool sizes, message sizes and transport capacity.

## Pool descriptions

`PoolOptions::new(size_bytes).with_description(description)` gives a new pool a `PoolDescription` with `about` text and an `example` message, so readers know what it carries and what to write. `pool.info()` returns it with the pool's bounds, and `pool.set_description` replaces it.

## CLI

`cargo install plasmite` installs the `plasmite` CLI and its short alias, `pls`:

```bash
plasmite pool create builds                              # once
plasmite follow builds                                   # terminal 1: waits
plasmite feed builds '{"step": "test", "status": "ok"}'  # terminal 2
```

The [README](https://github.com/sandover/plasmite#readme) covers the CLI, sharing pools across machines, and other install channels. The [cookbook](https://github.com/sandover/plasmite/blob/main/docs/cookbook.md) has task-by-task recipes.

## License

MIT
