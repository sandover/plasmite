# Plasmite for Go

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `Feed` writes a message, `Follow` waits for new ones, and `Fetch` reads what the pool holds and stops. Each message carries a sequence number, a time, tags and a JSON object as its data. When a pool fills, new messages replace the oldest. Local pools need no server, and the same calls work with pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model and the CLI.

## Install

```bash
go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0
```

The binding uses cgo and needs Go 1.24 or newer, `pkg-config`, and the Plasmite 2.x SDK. `brew install sandover/tap/plasmite` installs the SDK on macOS and x86_64 Linux, and the GitHub release archives carry it for other platforms. [Distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md) covers supported platforms.

For an SDK in a private directory, point `PKG_CONFIG_PATH` at its `lib/pkgconfig` directory, and set `LD_LIBRARY_PATH` on Linux or `DYLD_LIBRARY_PATH` on macOS if the loader can't find the library at runtime. The `bindings/go/v2/api` package holds the shared types and builds without cgo.

## Quick start

Open a reader, write a message, and read it back.

```go
package main

import (
	"context"
	"fmt"
	"log"

	"github.com/sandover/plasmite/bindings/go/v2"
)

func main() {
	if err := run(context.Background()); err != nil {
		log.Fatal(err)
	}
}

func run(ctx context.Context) error {
	pool, err := plasmite.Open(ctx, "events", plasmite.Create)
	if err != nil {
		return err
	}
	defer pool.Close()
	reader, err := pool.Follow(ctx)
	if err != nil {
		return err
	}
	defer reader.Close()
	if _, err := pool.Feed(ctx, map[string]string{"hello": "world"}); err != nil {
		return err
	}
	message, err := reader.Next(ctx)
	if err != nil {
		return err
	}
	fmt.Println(message)
	return nil
}
```

`Follow` fixes its position before it returns, so `Next` sees the feed that comes after it. `Open` resolves bare pool names in the default directory, `~/.plasmite/pools`, and an explicit path such as `./events.plasmite` chooses the file directly. Use `NewClient(directory)` and `client.Open(ctx, ref)` for another directory, and `client.CreatePool(ref, sizeBytes)` to choose a size.

The [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) compare opening a pool, resuming, and waiting for a tagged reply across languages.

## Read and resume

Every read starts at a position. `Follow` starts at the next new message by default; `Fetch` starts at the oldest retained one and stops at the last message present when it opened. Both take the same options.

| Option | Start or filter |
| --- | --- |
| `plasmite.Oldest()` | Start at the oldest retained message. |
| `plasmite.Since(42)` | Start at sequence 42, inclusive. |
| `plasmite.After(42)` | Resume at sequence 43. |
| `plasmite.SinceAgo(5 * time.Minute)` | Start five minutes ago. |
| `plasmite.SinceTime(instant)` | Start at a `time.Time`. |
| `plasmite.Last(20)` | Start twenty messages from the end. |
| `plasmite.Tags("error")` | Select messages that carry every listed tag. |

```go
reader, err := pool.Fetch(ctx, plasmite.Last(20), plasmite.Tags("error"))
if err != nil {
	return err
}
defer reader.Close()
for message, err := range reader.All() {
	if err != nil {
		return err
	}
	fmt.Println(message)
}
```

Choose one of `Since`, `After` and `Last` for each read. Save the last sequence you handled and reopen with `plasmite.After(seq)` to resume. If the pool overwrote unread messages, `errors.Is(err, plasmite.ErrRetentionGap)` matches, and `errors.As` into a `*plasmite.Error` gives `Missing`, the first sequence you missed, and `NextSeq`, the oldest one still retained. The [cookbook](https://github.com/sandover/plasmite/blob/main/docs/cookbook.md#go) shows the full resume loop.

`All` uses the context passed to `Fetch` or `Follow`. `reader.Next(ctx)` waits for one message. A context deadline returns `context.DeadlineExceeded` and leaves the reader open. A finished fetch returns `io.EOF`.

## Feed and forward

A local or HTTPS feed returns a `Receipt` with `Seq` and `Time`. `pool.Feed(ctx, value, plasmite.Tags("deploy"), plasmite.Flush)` adds tags and waits for the storage flush. `FeedJSON` writes an encoded JSON object.

Messages stay valid after the reader closes or the pool overwrites the record. `message.Seq()`, `message.Time()` and `message.Tags()` read the envelope without decoding the data. `message.Time()` has nanosecond precision. `message.Data()` returns the JSON object, `message.Decode(&value)` decodes it into a Go type, including native byte fields into `[]byte`, and `message.JSON()` returns the full envelope.

Give `Feed` a `Message` to forward its data, tags and declared source. The destination assigns its own sequence and time. Open a pool with `plasmite.Source("kitchen-pi")` to label the messages that handle writes. `message.Source()` returns that label, and `message.Sender()` returns the access key name a server records for writes made with a key.

## Batches

Use `pool.FeedMany(ctx, values, opts...)` on a local or HTTPS pool. Plasmite validates every entry before publishing, commits them together, and returns receipts in input order.

`reader.NextMany(ctx, 32)` waits for one message, then returns up to 32 available messages. It follows the same context deadlines and `io.EOF` as `Next`.

## HTTPS and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL, such as `https://pools.example.net:9743/sensors`.

For an existing UDP pool, open `udp://127.0.0.1:9701/sensors`. The same `plasmite.Source` option applies to new UDP feeds. UDP can't create or inspect pools. A send returns a zero receipt because the socket can't confirm a commit. `Next` yields messages in arrival order, including duplicates and late arrivals. Use `NextEvent` to also see skip notices and progress. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery, and the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) cover pool sizes, message sizes and transport capacity.

## Pool descriptions

Pass `plasmite.Description(plasmite.PoolDescription{About: "Kitchen readings", Example: example})` to `CreatePool` to tell readers what a pool carries and what to write. `pool.Info()` returns the description, and `pool.SetDescription` replaces it.

## Errors and concurrency

Plasmite errors are `*plasmite.Error` values with a `Kind`. Match them with `errors.Is` and the sentinels `ErrUsage`, `ErrNotFound`, `ErrAlreadyExists`, `ErrBusy`, `ErrPermission`, `ErrCorrupt`, `ErrIO`, `ErrRetentionGap` and `ErrInternal`.

Open one reader per goroutine. A concurrent call to `Next` on the same reader returns `ErrBusy` while the first wait continues. A read can take longer to cancel while it waits for the pool's file lock.

## Building from source

From the repo root, build the native library and run the binding tests:

```bash
just bindings-go-test
```

With an installed SDK, run `go test ./...` from `bindings/go`.

## License

MIT
