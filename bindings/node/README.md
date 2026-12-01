# Plasmite for Node.js

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many processes can write and read at once. `feed` writes a message, `follow` waits for new ones, and `fetch` reads what the pool holds and stops. Each message carries a sequence number (`seq`), a time, tags and a JSON object as `data`. When a pool fills, the oldest messages make room for new ones. This package opens local pools, pools on a shared HTTPS server and UDP endpoints. The [project README](https://github.com/sandover/plasmite#readme) explains the model and the CLI.

## Install

```bash
npm install plasmite
```

The package needs Node.js 24 or newer. It includes native binaries and the `plasmite` CLI (`npx plasmite`) for macOS, Linux and Windows on x64 and ARM64. Linux needs glibc 2.35 or newer. The HTTP `RemoteClient` runs without those binaries. TypeScript declarations ship with the package. See [distribution](https://github.com/sandover/plasmite/blob/main/docs/record/distribution.md).

See the [API examples](https://github.com/sandover/plasmite/blob/main/docs/api-examples.md) to compare opening a pool, resuming, and waiting for a tagged reply across languages.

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

`follow` fixes its position before its promise resolves, so it sees the feed that comes after it. `fetch` stops at the last message present when it opened. `seq` is a safe integer number. `time` is a `bigint` in Unix nanoseconds. `pool.info().bounds` reports the oldest and newest retained sequence. `pool.info().fileSize` gives the pool size in bytes. The module functions `openPool`, `createPool`, `listPools` and `deletePool` use the default directory, `~/.plasmite/pools`. Use `createPool(ref, { sizeBytes })` to choose a size; `create: true` makes a 1 MiB pool.

Open a pool with `{ source: "sensor-a" }` to label new messages on that handle. Readers see the label in `message.meta.source`. Forwarded messages keep their original source. Source defaults work with local and HTTP pools.

## Reading

Every read starts at a position. `follow` starts at the next new message by default; `fetch` starts at the oldest retained one.

```js
import { at } from "plasmite";

await pool.fetch({ since: "oldest" });               // everything the pool still holds
await pool.fetch({ since: 42 });                     // sequence 42 onward, inclusive
await pool.fetch({ since: "5m" });                   // the last five minutes
await pool.fetch({ since: "2026-11-19T09:00:00Z" }); // an RFC 3339 time
await pool.fetch({ since: at(1795078800000000000n) }); // the same time as Unix nanoseconds
await pool.fetch({ last: 20 });                      // the 20 most recent messages
await pool.follow({ tags: ["error"] });              // only messages carrying every listed tag
```

`follow` takes the same options. Choose one of `since`, `after`, and `last`. Use `pool.follow({ after: seq })` to resume just past a saved sequence. The binding throws when a sequence exceeds `Number.MAX_SAFE_INTEGER`.

Save the last sequence you handled and pass it as `after` to resume. If the pool overwrote unread messages, opening or advancing the reader can throw a `RetentionGap` error.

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

`err.missing` is the first sequence you missed and `err.nextSeq` the oldest one still retained. The example logs the loss and continues at `nextSeq`.

Use `await reader.read()` to get one message. Pass `{ timeoutMs: 2000 }` to bound the wait. A timeout returns `null` and leaves the reader open. `reader.read({ timeoutMs: 0 })` polls. Declare pools and readers with `await using` to close them at scope exit. You can also close them explicitly or pass `signal` from an `AbortController` when you open a reader.

## Batches

Use `await pool.feedMany(values, { tags })` on a local or HTTPS pool. Plasmite validates every object before publishing, commits the batch together, and returns receipts in input order.

`await reader.readMany({ max: 32, timeoutMs: 2000 })` waits for one message, then returns up to 32 available messages. It returns `null` if the wait expires and `[]` when a fetch reaches its end.

## HTTPS pools and UDP

To use a pool on a shared server, connect once with `plasmite access connect https://pools.example.net:9743`, then open the pool by URL. `listPools()` still lists the local directory.

```js
import { openPool } from "plasmite";

await using pool = await openPool("https://pools.example.net:9743/sensors", { create: true });
await pool.feed({ temp_c: 21.4 }, { tags: ["kitchen"] });
```

To supply a bearer token directly, call `openPool(url, { token })`. That path uses Node's certificate checks and sends a token only over HTTPS or to a loopback address. Use `plasmite/advanced` for server-wide administration through the HTTP client.

UDP trades delivery guarantees for low overhead. A send resolves once the operating system accepts the datagram. Reads deliver frames in arrival order, including duplicates and late arrivals. Before running this example, create `sensors` with `plasmite pool create sensors` and run `plasmite serve --udp-follow` in another terminal.

```js
import { openPool } from "plasmite";

await using pool = await openPool("udp://127.0.0.1:9701/sensors");
await pool.feed({ temp_c: 21.4 }, { tags: ["kitchen"] });
for await (const message of await pool.follow({ since: "oldest" })) {
  console.log(message.seq, message.data.temp_c);
}
```

Use `reader.events()` to see `skip` ranges and `progress` alongside received messages. `reader.nextEvent(timeoutMs)` waits in milliseconds and returns `null` when the wait expires. `reader.read({ timeoutMs })` reads messages and reports a retention skip as `RetentionGap`. Call `reader.close()` when you finish. The [UDP spec](https://github.com/sandover/plasmite/blob/main/spec/udp/v2/SPEC.md) defines delivery and limits.

## Errors and concurrency

See the [shared limits](https://github.com/sandover/plasmite/blob/main/spec/v2/SPEC.md#limits) for pool sizes, message sizes and transport capacity.

Plasmite operations throw `PlasmiteError`. Its `kind` holds one of the nine `ErrorKind` values: `Usage`, `NotFound`, `AlreadyExists`, `Busy`, `Permission`, `Corrupt`, `Io`, `RetentionGap` or `Internal`. Errors can carry `path`, `seq` and `offset`, or the gap's `missing` and `nextSeq`. Remote errors can also carry an HTTP `status` and a `hint`. Sequence fields use numbers. Byte offsets use `bigint`.

Feeds and reads return promises. Open one reader per consumer. A second concurrent read on the same reader throws `Busy`.

## Messages

The local, HTTP and UDP readers yield the same immutable `Message`. Local and HTTP `feed` return a receipt with `seq` and `time`. UDP `feed` returns `null` once it sends the datagram.

Read `message.seq`, `message.time` and `message.meta` without decoding the payload. The metadata holds `tags`, the verified `sender` and the declared `source` when present. Use `message.field(name)` to decode one payload field. A missing field returns `undefined`. The message outlives the pool and reader.

```js
await using reader = await pool.fetch({ last: 1 });
const message = await reader.read();
if (message !== null) {
  console.log(message.seq, message.field("temp_c"));
  console.log(String(message));
  await pool.feed(message);
}
```

`message.json`, `String(message)`, and `JSON.stringify(message)` return the same JSON, with exact integer digits and Base64 for marked byte fields. A forward keeps data, tags and source. The next pool assigns a new sequence and time. To change tags, feed `message.data` with the new tags.

`message.data` decodes once and caches an ordinary JavaScript object. Edits to that object leave the original message intact. Plasmite reads large stored integers as `bigint` and accepts `Buffer` or `Uint8Array` values inside objects. In TypeScript, `fetch<Reading>()` specifies the expected payload shape. For encoded-field access, import `field`, `toNative` or `toJson` from `plasmite/advanced`.

## Pool descriptions

Give a pool a short description and an example so readers can choose it and see what to write. Save this as a separate file, such as `describe.mjs`.

```js
import { Client } from "plasmite";

using client = new Client("./data");
await using sensors = client.createPool("upstairs-sensors", {
  about: "Kitchen temperature readings",
  example: { temp_c: 21.4 },
});

console.log(sensors.info().about);
sensors.setDescription({ about: "Upstairs temperature readings", example: { temp_c: 20.1 } });
```

The HTTP client takes the same options. Its `createPool`, `info` and `setDescription` calls return promises. `setDescription` replaces both fields. Omit either field to clear it.

## Building from source

From the repo root, build and stage the native library and run the binding tests.

```bash
just bindings-node-test
```

Inside `bindings/node`, `npm run build` compiles the add-on and `npm run prepare-native` stages its native library. `npm test` runs both, checks that `types.d.ts` matches the runtime exports, and runs the tests in `test/`.

## License

MIT
