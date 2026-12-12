# Plasmite for Node.js

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `feed` writes a message, `follow` waits for new ones, and `fetch` reads what the pool holds and stops. Each message carries a sequence number (`seq`), a time, tags and a JSON object as `data`. When a pool fills, new messages replace the oldest. Local pools need no server, and the same calls work with pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model and the CLI.

## Install

```bash
npm install plasmite
```

The package needs Node.js 24 or newer and ships TypeScript declarations. It includes native binaries and the `plasmite` CLI (`npx plasmite`) for macOS, Linux and Windows on x64 and ARM64. Linux needs glibc 2.35 or newer. The HTTP client also runs without the native binaries. [Distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md) covers other platforms and the C SDK.

## Quick start

Record a temperature reading, watch for it, then read recent history. Save this as `sensors.mjs`:

```js
import { Client } from "plasmite";

const client = new Client("./data");
const pool = await client.openPool("sensors", { create: true });

const live = await pool.follow({ tags: ["kitchen"] });
await pool.feed({ temp_c: 21.4 }, { tags: ["kitchen"] });
console.log((await live.next()).value.data.temp_c);   // 21.4
await live.return();

for await (const message of await pool.fetch({ last: 10 })) {
  console.log(message.seq, [...message.meta.tags], message.data.temp_c);
}
pool.close();
client.close();
```

`follow` fixes its position before its promise resolves, so it sees the feed that comes after it. `fetch` stops at the last message present when it opened. The module functions `openPool`, `createPool`, `listPools` and `deletePool` use the default directory, `~/.plasmite/pools`. `create: true` makes a 1 MiB pool; use `createPool(ref, { sizeBytes })` to choose a size. `pool.info().bounds` reports the oldest and newest retained sequence, and `pool.info().fileSize` the pool size in bytes.

The [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) compare opening a pool, resuming, and waiting for a tagged reply across languages.

## Read and resume

Every read starts at a position. `follow` starts at the next new message by default; `fetch` starts at the oldest retained one.

```js
import { at } from "plasmite";

await pool.fetch({ since: "oldest" });               // everything the pool still holds
await pool.fetch({ since: 42 });                     // sequence 42 onward, inclusive
await pool.fetch({ after: 42 });                     // resume at 43
await pool.fetch({ since: "5m" });                   // the last five minutes
await pool.fetch({ since: "2026-11-19T09:00:00Z" }); // an RFC 3339 time
await pool.fetch({ since: at(1795078800000000000n) }); // the same time as Unix nanoseconds
await pool.fetch({ last: 20 });                      // the 20 most recent messages
await pool.follow({ tags: ["error"] });              // only messages carrying every listed tag
```

`follow` takes the same options. Choose one of `since`, `after` and `last`. Sequences are safe integers; the binding throws if one exceeds `Number.MAX_SAFE_INTEGER`.

Save the last sequence you handled and pass it as `after` to resume. If the pool overwrote unread messages, opening or advancing the reader throws a `RetentionGap` error. `err.missing` is the first sequence you missed and `err.nextSeq` the oldest one still retained.

```js
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { ErrorKind } from "plasmite";

const checkpoint = "sensors.last";
let last = existsSync(checkpoint) ? Number(readFileSync(checkpoint, "utf8")) : 0;
for (;;) {
  try {
    for await (const message of await pool.follow({ after: last })) {
      console.log(message.data.temp_c);
      last = message.seq;
      writeFileSync(checkpoint, String(last));
    }
  } catch (err) {
    if (err.kind !== ErrorKind.RetentionGap) throw err;
    last = err.nextSeq - 1;
    console.log(`Missed ${err.missing} through ${last}. Resuming at ${err.nextSeq}.`);
  }
}
```

Use `await reader.read()` to wait for one message. `reader.read({ timeoutMs: 2000 })` waits up to two seconds and returns `null` on timeout, leaving the reader open. `{ timeoutMs: 0 }` polls. Declare pools and readers with `await using` to close them at scope exit, call `close()`, or pass an `AbortSignal` as `signal` when you open a reader.

## Messages

A local or HTTPS `feed` returns a receipt with the assigned `seq` and `time`. Readers yield immutable `Message` values that outlive the pool and reader. Read `message.seq`, `message.time` and `message.meta` without decoding the payload. `seq` is a number and `time` a `bigint` in Unix nanoseconds. `message.meta` holds `tags`, the declared `source`, and the `sender` a server records for writes made with an access key. `message.field(name)` decodes one payload field and returns `undefined` when it is absent.

```js
await using reader = await pool.fetch({ last: 1 });
const message = await reader.read();
if (message !== null) {
  console.log(message.seq, message.field("temp_c"));
  console.log(String(message));
  await archive.feed(message);   // forward data, tags and source
}
```

Forwarding gives a message a new sequence and time in the destination pool. To change tags, feed `message.data` with the new tags. `message.json`, `String(message)` and `JSON.stringify(message)` return the same JSON, with exact integer digits and Base64 for marked byte fields.

`message.data` decodes once and caches an ordinary JavaScript object. Edits to that object leave the stored message intact. Plasmite reads large stored integers as `bigint` and accepts `Buffer` or `Uint8Array` values inside objects. In TypeScript, `fetch<Reading>()` declares the expected payload shape. For encoded-field access, import `field`, `toNative` or `toJson` from `plasmite/advanced`.

Open a pool with `{ source: "sensor-a" }` to label the messages that handle writes to a local, HTTPS, or UDP pool.

## Batches

Use `await pool.feedMany(values, { tags })` on a local or HTTPS pool. Plasmite validates every object before publishing, commits the batch together, and returns receipts in input order.

`await reader.readMany({ max: 32, timeoutMs: 2000 })` waits for one message, then returns up to 32 available messages. It returns `null` if the wait expires and `[]` when a fetch reaches its end.

## HTTPS and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL. `listPools()` still lists the local directory.

```js
import { openPool } from "plasmite";

await using pool = await openPool("https://pools.example.net:9743/sensors", { create: true });
await pool.feed({ temp_c: 21.4 }, { tags: ["kitchen"] });
```

To supply a bearer token directly, call `openPool(url, { token })`. That path uses Node's certificate checks and sends a token only over HTTPS or to a loopback address. `plasmite/advanced` exports `RemoteClient` for server-wide administration.

UDP trades delivery guarantees for low overhead. A send resolves to `null` once the operating system accepts the datagram. Reads deliver messages in arrival order, including duplicates and late arrivals. To run this example, create `sensors` with `plasmite pool create sensors` and run `plasmite serve --udp-follow` in another terminal.

```js
import { openPool } from "plasmite";

await using pool = await openPool("udp://127.0.0.1:9701/sensors");
await pool.feed({ temp_c: 21.4 }, { tags: ["kitchen"] });
for await (const message of await pool.follow({ since: "oldest" })) {
  console.log(message.seq, message.data.temp_c);
}
```

Use `reader.events()` to see `skip` ranges and `progress` alongside messages. `reader.nextEvent(timeoutMs)` returns `null` when the wait expires. `reader.read({ timeoutMs })` returns messages only and reports a retention skip as `RetentionGap`. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery, and the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) cover pool sizes, message sizes and transport capacity.

## Pool descriptions

Give a pool a short description and an example message so readers know what it carries and what to write.

```js
import { Client } from "plasmite";

using client = new Client("./data");
await using kitchen = client.createPool("kitchen", {
  about: "Kitchen readings",
  example: { temp_c: 21.4 },
});

console.log(kitchen.info().about);
kitchen.setDescription({ about: "Kitchen and pantry readings" });
```

`info()` and `listPools()` include the description fields. `setDescription()` replaces both fields and clears any you omit. On an HTTPS pool, `info` and `setDescription` return promises.

## Errors and concurrency

Plasmite operations throw `PlasmiteError`. Its `kind` holds one of the nine `ErrorKind` values: `Usage`, `NotFound`, `AlreadyExists`, `Busy`, `Permission`, `Corrupt`, `Io`, `RetentionGap` or `Internal`. Errors can carry `path`, `seq` and `offset`, or the gap's `missing` and `nextSeq`. Remote errors can also carry an HTTP `status` and a `hint`. Sequence fields are numbers and byte offsets are `bigint`.

Feeds and reads return promises. Open one reader per consumer: a second concurrent read on the same reader throws `Busy`.

## Building from source

From the repo root, build and stage the native library and run the binding tests:

```bash
just bindings-node-test
```

Inside `bindings/node`, `npm test` builds the add-on and stages the debug library and CLI under `native/<os>-<arch>/`.

To pack a local release build, run `just abi-release` from the repository root, then run `npm pack` in `bindings/node`. The pack step builds the release add-on and copies the library and CLI from `target/release`.

## License

MIT
