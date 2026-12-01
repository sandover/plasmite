# Plasmite for Go

Plasmite stores messages in fixed-size pools. The oldest messages make room when the pool fills. `Feed` writes a message, `Follow` waits for new ones, and `Fetch` reads retained history and stops. The same Go package opens local files, HTTPS pools, and UDP references. See the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) for pool sizes, message sizes and transport capacity.

## Install

See the [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) to compare opening a pool, resuming, and waiting for a tagged reply across languages.

```bash
go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0
```

The binding uses cgo and needs Go 1.24 or newer, `pkg-config`, and the Plasmite 2.x SDK. On macOS, `brew install sandover/tap/plasmite` installs the SDK. [Distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md) covers supported platforms and installation channels.

For a private SDK directory, point `PKG_CONFIG_PATH` at its `lib/pkgconfig` directory. Set `LD_LIBRARY_PATH` on Linux or `DYLD_LIBRARY_PATH` on macOS if the system loader needs help finding the library at runtime. Import `bindings/go/v2/api` for pure-Go contracts.

## Quick start

Open the reader before writing. It fixes its start position during `Follow`, so the first call to `Next` sees the message below.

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

`Open` resolves bare pool names in the default pool directory. Use `NewClient(directory)` and `client.Open(ctx, ref)` for another directory. An explicit path, such as `./events.plasmite`, chooses the file directly. Use `client.CreatePool(ref, sizeBytes, options...)` to choose a size or provide a `plasmite.Description`.

## Read and resume

`Follow` starts with new messages. `Fetch` starts at the oldest retained message and finishes at the boundary it saw when it opened. Options apply to both.

| Option | Start or filter |
| --- | --- |
| `plasmite.Since(42)` | Start at sequence 42, inclusive. |
| `plasmite.After(42)` | Resume at sequence 43. |
| `plasmite.SinceTime(instant)` | Start at a `time.Time`. |
| `plasmite.SinceAgo(5 * time.Minute)` | Start five minutes ago. |
| `plasmite.Oldest()` | Start at the oldest retained message. |
| `plasmite.Last(20)` | Start twenty messages from the end. |
| `plasmite.Tags("error")` | Select messages that carry all listed tags. |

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

`All` uses the context passed to `Fetch` or `Follow`. For the next message only, call `reader.Next(ctx)`. A deadline returns `context.DeadlineExceeded` and leaves the reader open. A finished fetch returns `io.EOF`. Close the reader when you finish. A concurrent call to `Next` returns `plasmite.ErrBusy` while the first wait continues. A read can take longer to cancel while it waits for the pool’s file lock.

Save the last sequence you handled and reopen with `plasmite.After(seq)`. Choose one of `Since`, `After`, and `Last` for each read. If the pool overwrote unread messages, `errors.Is(err, plasmite.ErrRetentionGap)` matches. Use `errors.As(err, &plasmiteError)` with a `*plasmite.Error` variable to read `Missing` and `NextSeq`. The [cookbook](https://github.com/sandover/plasmite/blob/main/docs/cookbook.md#go) shows the full resume loop.

## Feed and forward

A local or HTTPS feed returns a `Receipt` with `Seq` and `Time`. UDP feeds return a zero receipt. Use `Message.Decode` to read native byte fields into `[]byte` fields in your Go struct.

`pool.Feed(ctx, value, plasmite.Tags("deploy"), plasmite.Flush)` waits for a flushed write. Omit those options for an ordinary feed. Use `FeedJSON` for an encoded JSON object. Give `Feed` a `Message` to forward its data and tags. The destination assigns its own sequence and time.

`message.Time()` returns a nanosecond-precision `time.Time`. `message.Data()` returns the JSON object. `message.JSON()` returns the full envelope. Use `message.Decode(&value)` to read it into a Go type. A message remains valid after the reader closes or the pool overwrites the record.


Use `plasmite.Source("kitchen-pi")` when opening a local or HTTPS pool to label fresh writes. `message.Source()` returns the declared label. Forwarding keeps it. `message.Sender()` is the access key name a server verified independently.

## Batches

Use `pool.FeedMany(ctx, values, opts...)` on a local or HTTPS pool. Plasmite validates all entries before publishing, commits them together, and returns receipts in input order.

`reader.NextMany(ctx, 32)` waits for one message, then returns up to 32 available messages. It uses the same context deadlines and `io.EOF` as `Next`.

## HTTPS and UDP

Connect to a shared server with `plasmite access connect`, then open a pool URL such as `https://pools.example.net:9743/sensors`. For an existing UDP pool, use `udp://127.0.0.1:9701/sensors`. UDP offers no creation or pool info. A successful UDP send returns a zero receipt because the socket cannot confirm a commit. `Next` yields messages in arrival order. Use `NextEvent` when you also need skip notices and progress. See the [UDP contract](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) for delivery behavior and transport limits.

## Test the development build

```bash
just bindings-go-test
```

With an installed SDK, run `go test ./...` from `bindings/go`.
