/*
Purpose: Exercise the Node binding against native pools and remote servers.
Key Exports: None (node:test suite).
Role: Validate tail timeout, large payloads, and lifecycle errors.
Invariants: Requires libplasmite + index.node to be built.
Notes: Uses temporary directories for isolated pools.
*/

const test = require("node:test");
const assert = require("node:assert/strict");
const childProcess = require("node:child_process");
const dgram = require("node:dgram");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { setTimeout: delay } = require("node:timers/promises");

const {
  Client,
  DEFAULT_POOL_SIZE_BYTES,
  Durability,
  ErrorKind,
  Pool,
  Message,
  PlasmiteError,
  UdpClient,
  UdpFollow,
  UdpPool,
  at,
} = require("../index.js");

const { toNative } = require("../advanced");
const { RemoteClient, RemotePool } = require("../remote");
const { parseMessage } = require("../message");
const { message, control } = require("./http_records");
const { createNativeMessage } = require("../views");

async function feedForTest(pool, value, tags) {
  return pool.feed(value, { tags });
}

async function feedAndRead(pool, ...args) {
  const receipt = await pool.feed(...args);
  await using reader = await pool.fetch({ since: receipt.seq });
  const message = await reader.read();
  assert.equal(message.seq, receipt.seq);
  assert.equal(message.time, receipt.time);
  return message;
}

function makeTempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), "plasmite-node-"));
}

const TEST_POOL_SIZE_BYTES = 1024 * 1024;

async function withClient(run) {
  const temp = makeTempDir();
  const poolDir = path.join(temp, "pools");
  fs.mkdirSync(poolDir, { recursive: true });
  const client = new Client(poolDir);
  try {
    return await run({ client, poolDir, temp });
  } finally {
    client.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
}

async function withPool(poolName, run, sizeBytes = TEST_POOL_SIZE_BYTES) {
  return withClient(async ({ client, poolDir, temp }) => {
    const pool = client.createPool(poolName, sizeBytes);
    try {
      return await run({ client, pool, poolDir, temp });
    } finally {
      pool.close();
    }
  });
}

async function fillPast(pool, seq) {
  for (let i = 0; i < 10000; i += 1) {
    await feedForTest(pool, { padding: "x".repeat(4096), i });
    try {
      parseMessage(pool._getJson(seq));
    } catch (err) {
      if (err instanceof PlasmiteError && err.kind === ErrorKind.RetentionGap) {
        return;
      }
      throw err;
    }
  }
  assert.fail(`sequence ${seq} remained retained after filling the pool`);
}

test("createPool preserves safe sizes wider than 32 bits", () => {
  const size = 2 ** 32 + 65536;
  const native = {
    createPool(name, bytes) {
      assert.equal(name, "events");
      assert.equal(bytes, BigInt(size));
      return {};
    },
  };
  const client = { _inner: native };
  assert.ok(Client.prototype.createPool.call(client, "events", size) instanceof Pool);
  assert.throws(() => Client.prototype.createPool.call(client, "events", 2 ** 53),
    { kind: ErrorKind.Usage });
});

test("local descriptions round-trip, preserve example numbers, and can be cleared", async () => {
  await withClient(async ({ client }) => {
    const example = { file_size: 512, bounds: { oldest: 8, newest: 12 } };
    const pool = client.createPool("catalog", { about: "Catalog changes", example });
    try {
      assert.equal(pool.info().about, "Catalog changes");
      assert.equal(typeof pool.info().fileSize, "bigint");
      assert.equal(Object.hasOwn(pool.info(), "file_size"), false);
      assert.deepEqual(pool.info().example, example);
      assert.deepEqual(client.listPools()[0].example, example);
      pool.setDescription({ about: "Catalog events" });
      const changed = pool.info();
      assert.equal(changed.about, "Catalog events");
      assert.equal(changed.example, undefined);
      pool.setDescription({});
      assert.equal(pool.info().about, undefined);
    } finally { pool.close(); }
  });
});

test("an old pool handle cannot open a reader on its replacement", { skip: process.platform === "win32" }, async () => {
  await withPool("events", async ({ client, pool, poolDir }) => {
    await pool.feed({ name: "original" });
    fs.renameSync(path.join(poolDir, "events.plasmite"), path.join(poolDir, "original.plasmite"));
    const replacement = client.createPool("events", 2 * TEST_POOL_SIZE_BYTES);
    try {
      await replacement.feed({ name: "replacement" });
      for (const open of [pool.follow, pool.fetch]) {
        await assert.rejects(open.call(pool), { kind: ErrorKind.NotFound });
        await assert.rejects(open.call(pool, { since: "1h" }), { kind: ErrorKind.NotFound });
      }
      const reader = await replacement.fetch();
      try {
        assert.deepEqual(toNative((await reader.next()).value.data), { name: "replacement" });
      } finally { reader.close(); }
    } finally { replacement.close(); }
  });
});

test("native output buffers and slices survive handle close and garbage collection", async () => {
  const script = `
(async () => {
    const assert = require('node:assert/strict');
    const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
    const { Client } = require(${JSON.stringify(path.resolve(__dirname, "../index.js"))});
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-owned-'));
    try {
      const client = new Client(dir), pool = client.createPool('owned', 1048576n);
      const message = await pool.feed({text:'x'.repeat(4096)});
      let stored = pool._getJson(message.seq);
      const expected = Buffer.from(stored);
      const slice = stored.subarray(1);
      const json = pool._getJson(message.seq);
      const other = pool._getJson(message.seq);
      other.fill(0);
      assert.deepEqual(stored, expected);
      stored = null;
      pool.close(); client.close();
      for (let i=0;i<8;i++) global.gc();
      assert.deepEqual(slice, expected.subarray(1));
      assert.equal(JSON.parse(json).data.text.length, 4096);
    } finally { fs.rmSync(dir,{recursive:true,force:true}); }

})().catch(error => { console.error(error); process.exitCode = 1; });
`;
  const result = childProcess.spawnSync(process.execPath, ["--expose-gc", "-e", script], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
});

async function withPoolAsync(poolName, run, sizeBytes = TEST_POOL_SIZE_BYTES) {
  const temp = makeTempDir();
  const poolDir = path.join(temp, "pools");
  fs.mkdirSync(poolDir, { recursive: true });
  const client = new Client(poolDir);
  const pool = client.createPool(poolName, sizeBytes);
  try {
    return await run({ client, pool, poolDir, temp });
  } finally {
    pool.close();
    client.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
}

test("append/get supports large payload and tags", async () => {
  await withPool("big", async ({ pool }) => {
    const payload = { blob: "0123456789abcdef".repeat(4096) };
    const tags = ["alpha", "beta", "gamma"];
    const messageBuf = await pool._feedJson(
      Buffer.from(JSON.stringify(payload)),
      { tags, durability: Durability.Fast }
    );
    const message = JSON.parse(messageBuf.toString("utf8"));
    assert.deepEqual(message.data, payload);
    assert.deepEqual(message.meta.tags, tags);

    const fetchedBuf = pool._getJson(BigInt(message.seq));
    const fetched = JSON.parse(fetchedBuf.toString("utf8"));
    assert.deepEqual(fetched.data, payload);
  });
});

test("default pool size constant remains 1 MiB", async () => {
  assert.equal(DEFAULT_POOL_SIZE_BYTES, 1024 * 1024);
});

test("parseMessage accepts plain envelope objects", async () => {
  const message = parseMessage({
    seq: "7",
    time: "2026-02-18T00:00:00Z",
    data: { ok: true },
    meta: { tags: ["alpha"] },
  });
  assert.equal(message.seq, 7);
  assert.equal(message.time, BigInt(Date.parse("2026-02-18T00:00:00Z")) * 1_000_000n);
  assert.equal(JSON.parse(message.raw).time, "2026-02-18T00:00:00.000000000Z");
  assert.deepEqual(message.meta.tags, ["alpha"]);
});

test("explicit JSON feed returns a receipt and the reader returns a message", async () => {
  await withPool("aliases", async ({ pool }) => {
    const receipt = await pool.feed(Buffer.from('{"kind":"alias","ok":true}'), { format: "json", tags: ["alpha"] });
    assert.deepEqual(Object.keys(receipt), ["seq", "time"]);
    assert.equal(receipt.seq, 1);
    assert.equal(typeof receipt.time, "bigint");
    await using reader = await pool.fetch({ after: 0 });
    const fetched = await reader.read();
    assert.ok(fetched instanceof Message);
    assert.equal(fetched.seq, receipt.seq);
    assert.equal(fetched.time, receipt.time);
    assert.equal(fetched.data.kind, "alias");
    assert.equal(fetched.data.ok, true);
    assert.deepEqual(fetched.meta.tags, ["alpha"]);
  });
});

test("openPool with create preserves existing pools", async () => {
  await withClient(async ({ client }) => {
    const first = await client.openPool("work", { create: true });
    const second = await client.openPool("work", { create: true });
    const appended = await feedForTest(first, { kind: "created" }, ["alpha"]);
    const fetched = parseMessage(second._getJson(appended.seq));
    assert.equal(fetched.data.kind, "created");
    first.close();
    second.close();
  });
});

test("local sources label new writes and preserve the source of forwards", async () => {
  await withClient(async ({ client }) => {
    await using labeled = await client.openPool("events", { create: true, source: "sensor 東京" });
    await using unlabeled = await client.openPool("events");
    const original = await feedAndRead(labeled, { value: 1 });
    const noSource = await feedAndRead(unlabeled, { value: 2 });
    assert.equal(original.meta.source, "sensor 東京");
    assert.equal(toNative(original).meta.source, "sensor 東京");
    assert.equal(JSON.parse(original.json).meta.source, "sensor 東京");
    assert.equal(String(original), original.json);
    assert.equal("tags" in original, false);
    assert.equal("sender" in original, false);
    assert.equal((await feedAndRead(unlabeled, original)).meta.source, "sensor 東京");
    assert.equal((await feedAndRead(labeled, noSource)).meta.source, undefined);
    await assert.rejects(client.openPool("events", { source: "\uD800" }), { kind: ErrorKind.Usage });
  });
});

test("an in-flight open retains its client and checks UDP creation before sending", async () => {
  await withClient(async ({ client }) => {
    await assert.rejects(client.openPool("udp://127.0.0.1:1/events", { create: true }), { kind: ErrorKind.Usage });
    await using udp = await client.openPool("udp://127.0.0.1:1/events");
    const opening = client.openPool("work", { create: true });
    client.close();
    await using pool = await opening;
    assert.equal((await feedAndRead(pool, { retained: true })).data.retained, true);
    await assert.rejects(client.openPool("work"), { kind: ErrorKind.Usage });
  });
});

test("concurrent opens keep their own client directory after close", async () => {
  await withClient(async ({ client }) => {
    const names = Array.from({ length: 12 }, (_, i) => `pool-${i}`);
    for (const name of names) client.createPool(name).close();
    const opening = names.map(name => client.openPool(name));
    assert.equal(client.listPools().length, names.length);
    client.close();
    const pools = await Promise.all(opening);
    try {
      for (const pool of pools) assert.equal((await pool.feed({})).seq, 1);
    } finally {
      for (const pool of pools) pool.close();
    }
  });
});

test("default client creates pool dir in fresh HOME", async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "plasmite-node-home-"));
  const expectedPoolDir = path.join(home, ".plasmite", "pools");
  const expectedPoolPath = path.join(expectedPoolDir, "work.plasmite");
  assert.equal(fs.existsSync(expectedPoolDir), false);

  const script = `
(async () => {
    const { Client } = require("./index.js");
    const client = new Client();
    const pool = await client.openPool("work", { create: true });
    await pool._feedJson(Buffer.from(JSON.stringify({ kind: "one" })), { tags: ["alpha"] });
    pool.close();
    client.close();

})().catch(error => { console.error(error); process.exitCode = 1; });
`;
  const output = childProcess.spawnSync(process.execPath, ["-e", script], {
    cwd: path.join(__dirname, ".."),
    env: { ...process.env, HOME: home, ...(process.platform === "win32" ? { USERPROFILE: home } : {}) },
    encoding: "utf8",
  });
  assert.equal(output.status, 0, output.stderr || output.stdout);
  assert.equal(fs.existsSync(expectedPoolPath), true);
  fs.rmSync(home, { recursive: true, force: true });
});

test("follow per-call wait expires and close is safe", async () => {
  await withPoolAsync("live", async ({ pool }) => {
    const reader = await pool.follow();
    assert.deepEqual(await reader.read({ timeoutMs: 10 }), null);
    await reader.return();
    await reader.return();
  });
});

test("a pool and reader leave scope with await using", async () => {
  await withPoolAsync("scope", async ({ pool }) => {
    await using scopedPool = pool;
    let reader;
    {
      await using active = await scopedPool.follow();
      reader = active;
      await scopedPool.feed({ data: "first" });
      assert.equal((await active.read()).data.data, "first");
    }
    assert.deepEqual(await reader.next(), { done: true, value: undefined });
  });
});

test("fetch reads retained and forwarded messages", async () => {
  await withPoolAsync("iter", async ({ pool }) => {
    const first = await pool.feed({ kind: "one" }, { tags: ["iter"] });
    await pool.feed({ kind: "two" }, { tags: ["iter"] });
    await pool.feed({ kind: "three" }, { tags: ["iter"] });

    const seenKinds = [];
    for await (const message of await pool.fetch({ since: first.seq })) seenKinds.push(message.data.kind);
    assert.deepEqual(seenKinds, ["one", "two", "three"]);

    const seed = await pool.fetch({ since: first.seq });
    const { value: frameSeed } = await seed.next();
    await seed.return();
    const liteSeq = (await pool.feed(frameSeed)).seq;
    await pool.feed(frameSeed);
    const frameSeqs = [];
    for await (const frame of await pool.fetch({ since: liteSeq })) frameSeqs.push(frame.seq);
    assert.deepEqual(frameSeqs, [liteSeq, liteSeq + 1]);
  });
});

test("native batch capture preserves bytes and publishes only a complete batch", async () => {
  await withPoolAsync("typed-batch", async ({ pool }) => {
    const bytes = Buffer.from([0, 255]);
    let visits = 0;
    const first = { bytes, n: 9223372036854775807n };
    const rejected = { get n() { visits++; return 9223372036854775808n; } };
    await assert.rejects(pool.feedMany([first, rejected]), { kind: ErrorKind.Usage });
    assert.equal(visits, 1);

    const receipts = await pool.feedMany([
      first,
      { get n() { bytes.fill(1); return -0; } },
    ], { tags: ["batch"] });
    assert.deepEqual(receipts.map(receipt => receipt.seq), [1, 2]);
    await using reader = await pool.fetch({ tags: ["batch"] });
    const messages = [];
    for await (const message of reader) messages.push(message);
    assert.deepEqual(messages.map(({ seq, time }) => ({ seq, time })), receipts);
    assert.deepEqual(messages[0].data, { n: 9223372036854775807n, bytes: Buffer.from([0, 255]) });
    assert.ok(Object.is(messages[1].data.n, -0));
  });
});

test("a time start seeks retained history on a worker", async () => {
  await withPoolAsync("time-start", async ({ pool }) => {
    for (let batch = 0; batch < 16; batch++) {
      await pool.feedMany(Array.from({ length: 1024 }, (_, value) => ({ batch, value })));
    }
    const target = await pool.feed({ target: true });
    const opening = pool._inner.openRead(true, 3, target.time, [], true);
    assert.ok(opening instanceof Promise);
    const stream = await opening;
    stream.close();

    await using reader = await pool.fetch({ since: at(target.time) });
    assert.equal((await reader.next()).value.seq, target.seq);
    assert.equal((await reader.next()).done, true);

    // Overlap an ordinary retained open with worker-backed time seeks on
    // this same handle. A short open may queue, and still returns a reader.
    const timeSeeks = Array.from({ length: 4 }, () => pool.fetch({ since: at(target.time) }));
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(pool.info().bounds.newest, target.seq);
    pool.setDescription({ about: "Updated during retained time seeks" });
    assert.equal(pool.info().about, "Updated during retained time seeks");
    const retained = pool.fetch({ since: target.seq });
    const concurrent = await Promise.all([...timeSeeks, retained]);
    try {
      for (const pendingReader of concurrent) {
        assert.equal((await pendingReader.next()).value.seq, target.seq);
      }
    } finally {
      for (const pendingReader of concurrent) pendingReader.close();
    }

    const controller = new AbortController();
    const openingLive = pool.follow({ since: "1h", signal: controller.signal });
    controller.abort();
    await assert.rejects(openingLive, { name: "AbortError" });
  }, 16 * 1024 * 1024);
});

test("fetch filters retained messages by tags", async () => {
  await withPoolAsync("tail-matching", async ({ pool }) => {
    await feedForTest(pool, { kind: "drop", i: 1 }, ["drop"]);
    await feedForTest(pool, { kind: "keep", i: 2 }, ["keep"]);
    await feedForTest(pool, { kind: "drop", i: 3 }, ["drop"]);
    await feedForTest(pool, { kind: "keep", i: 4 }, ["keep"]);

    const tailed = [];
    for await (const message of await pool.fetch({ tags: ["keep"] })) {
      tailed.push(message.data.i);
    }
    assert.deepEqual(tailed, [2, 4]);


  });
});

test("follow timeout keeps the reader open", async () => {
  await withPoolAsync("tail-empty", async ({ pool }) => {
    const reader = await pool.follow({ tags: ["keep"] });
    try {
      assert.deepEqual(await reader.read({ timeoutMs: 10 }), null);
      const message = await feedForTest(pool, { later: true }, ["keep"]);
      assert.equal((await reader.read({ timeoutMs: 100 })).seq, message.seq);
    } finally { reader.close(); }
  });
});

test("a quiet native tail leaves timers free to append and abort", async () => {
  await withPoolAsync("responsive-tail", async ({ pool }) => {
    const reader = await pool.follow({ since: "oldest" });
    try {
      const [message] = await Promise.all([
        reader.read({ timeoutMs: 1000 }),
        delay(10).then(() => feedForTest(pool, { from: "timer" })),
      ]);
      assert.equal(message.data.from, "timer");
    } finally {
      reader.close();
    }
    const controller = new AbortController();
    const tail = await pool.follow({ since: 2n, signal: controller.signal });
    const next = tail.next();
    const abortTimer = setTimeout(() => controller.abort(), 10);
    let deadline;
    try {
      const result = await Promise.race([next, new Promise((_, reject) => {
        deadline = setTimeout(() => reject(new Error("abort did not end quiet read")), 1000);
      })]);
      assert.equal(result.done, true);
    } finally {
      controller.abort();
      clearTimeout(abortTimer);
      clearTimeout(deadline);
      await tail.return();
    }
  });
});

test("worker waits preserve position and close keeps an active handle alive", async () => {
  await withPoolAsync("worker-waits", async ({ pool }) => {
    const stream = (await pool.follow({ since: 1n }))._stream;
    try {
      assert.equal((await stream.nextJsonWait(0)).status, 0);
      const message = await feedForTest(pool, { value: 7 });
      const read = await stream.nextJsonWait(0);
      assert.equal(read.status, 1);
      assert.equal(read.view.seq, BigInt(message.seq));
      assert.equal((await stream.nextJsonWait(0)).status, 0);
      const raw = pool._inner.openRead(true, 2, 1n, [], false);
      try {
        const result = await raw.nextJsonWait(0);
        assert.equal(result.status, 1);
        const stored = parseMessage(result.message);
        assert.equal(stored.seq, message.seq);
        assert.equal(stored.time, message.time);
        assert.equal((await raw.nextJsonWait(0)).status, 2);
      } finally { raw.close(); }
    } finally { stream.close(); }
    for (const [stream, wait] of [
      [(await pool.follow({ since: 2n }))._stream, (s) => s.nextJsonWait(5000)],
      [pool._inner.openRead(false, 2, 2n, [], false), (s) => s.nextJsonWait(5000)],
    ]) {
      const pending = wait(stream);
      await assert.rejects(async () => wait(stream), /active reader/);
      stream.close();
      assert.equal((await pending).status, 3);
      stream.close();
    }
  });
});

test("a ready small record reads inline around a large record sent to the worker", async () => {
  await withPoolAsync("inline-read", async ({ pool }) => {
    await pool.feed({ value: 1 });
    await pool.feed({ value: "x".repeat(32768) });
    await pool.feed({ value: 3 });
    await using reader = await pool.fetch({ since: 1 });
    const first = reader._stream.nextJsonWait(0);
    assert.equal(first.status, 1);
    assert.equal(first.view.seq, 1n);
    const large = reader._stream.nextJsonWait(0);
    assert.ok(large instanceof Promise);
    assert.equal((await large).view.seq, 2n);
    assert.equal(reader._stream.nextJsonWait(0).view.seq, 3n);
    assert.deepEqual(await reader.next(), { done: true, value: undefined });
  });
});

test("local readers reject a sequence outside the safe number range", async () => {
  await withPoolAsync("last-sequence", async ({ pool }) => {
    await feedForTest(pool, { last: true });
    const last = (1n << 64n) - 1n;
    await assert.rejects(pool.follow({ since: last }), /Number.MAX_SAFE_INTEGER/);
    assert.throws(() => createNativeMessage({ seq: last, time: 1n }), /Number.MAX_SAFE_INTEGER/);
  });
});

test("a retention gap gives the caller the first retained sequence", async () => {
  await withPoolAsync("tail-gap", async ({ pool }) => {
    const first = await feedForTest(pool, { kind: "first" });
    await fillPast(pool, first.seq);
    for (const open of [pool.follow, pool.fetch]) {
      await assert.rejects(open.call(pool, { since: first.seq, tags: ["never"] }), (err) => {
        assert.ok(err instanceof PlasmiteError);
        assert.equal(err.kind, ErrorKind.RetentionGap);
        assert.equal(err.seq, first.seq);
        assert.ok(err.nextSeq > first.seq);
        return true;
      });
    }
  }, 64 * 1024);
});

test("an open stream reports the first unread sequence after overwrite", async () => {
  await withPoolAsync("slow-reader", async ({ pool }) => {
    const seed = await feedForTest(pool, { kind: "seed" });
    const reader = await pool.follow({ since: seed.seq });
    try {
      assert.equal((await reader.next()).value.seq, seed.seq);
      const lost = await feedForTest(pool, { kind: "lost" });
      await fillPast(pool, lost.seq);
      await assert.rejects(reader.next(), { kind: ErrorKind.RetentionGap, seq: lost.seq });
      assert.equal((await reader.next()).done, true);
    } finally { reader.close(); }
  }, 64 * 1024);
});

test("closed pool/client reject operations", async () => {
  await withClient(async ({ client }) => {
    const pool = client.createPool("closed", TEST_POOL_SIZE_BYTES);
    pool.close();
    await assert.rejects(() => pool.feed({}, { durability: Durability.Fast }));
    client.close();
    assert.throws(() => client.createPool("other", TEST_POOL_SIZE_BYTES));
  });
});

test("native errors expose structured metadata", async () => {
  await withClient(async ({ client }) => {
    client.close();

    let captured;
    try {
      client.createPool("other", TEST_POOL_SIZE_BYTES);
    } catch (err) {
      captured = err;
    }

    assert.ok(captured instanceof PlasmiteError);
    assert.equal(captured.kind, ErrorKind.Usage);
    assert.match(captured.message, /kind=Usage/);
  });
});

test("native error paths do not become error metadata", async () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "plasmite-native-error-"));
  const poolDir = path.join(directory, "pools; seq=99; message=injected");
  const client = new Client(poolDir);
  try {
    await assert.rejects(client.openPool("missing"), (err) => {
      assert.ok(err instanceof PlasmiteError);
      assert.equal(err.kind, ErrorKind.NotFound);
      assert.equal(err.path, path.join(poolDir, "missing.plasmite"));
      assert.equal(err.seq, undefined);
      return true;
    });
  } finally {
    client.close();
    fs.rmSync(directory, { recursive: true, force: true });
  }
});

test("missing sequences and corrupt pool files carry different error details", async () => {
  await withPool("damaged", async ({ client, pool, poolDir }) => {
    assert.throws(() => parseMessage(pool._getJson(1n)), {
      kind: ErrorKind.NotFound,
      seq: 1,
      path: undefined,
    });
    pool.close();
    const poolPath = path.join(poolDir, "damaged.plasmite");
    fs.truncateSync(poolPath, 4);
    await assert.rejects(client.openPool("damaged"), {
      kind: ErrorKind.Corrupt,
      path: poolPath,
      seq: undefined,
    });
  });
});

test("native corrupt-frame errors retain the file offset as a bigint", async () => {
  await withPool("offset-error", async ({ pool, poolDir }) => {
    await feedForTest(pool, { value: 1 });
    const filename = path.join(poolDir, "offset-error.plasmite");
    const marker = Buffer.from('"value":1');
    const at = fs.readFileSync(filename).indexOf(marker);
    assert.notEqual(at, -1);
    const offset = BigInt(pool.info().ring_offset);
    const file = fs.openSync(filename, "r+");
    try { fs.writeSync(file, Buffer.from("2"), 0, 1, at + marker.length - 1); }
    finally { fs.closeSync(file); }
    assert.throws(() => parseMessage(pool._getJson(1n)), (err) => {
      assert.ok(err instanceof PlasmiteError);
      assert.equal(err.kind, ErrorKind.Corrupt);
      assert.equal(err.offset, offset);
      return true;
    });
  });
});

test("native errors reject unsafe sequence numbers", async () => {
  await withPool("exact-errors", async ({ pool }) => {
    assert.throws(() => pool._getJson(1), { kind: ErrorKind.NotFound, seq: 1 });
    assert.throws(() => pool._getJson(9007199254740993n), /Number.MAX_SAFE_INTEGER/);
  });
});

test("native errors with unknown kind default to Io", async () => {
  const pool = new Pool({
    prepareAppend() {
      throw Object.assign(new Error("plasmite error: kind=NoSuchKind; message=bad"), { kind: "NoSuchKind" });
    },
  });

  await assert.rejects(
    () => pool.feed({}, { durability: Durability.Fast }),
    (err) => {
      assert.ok(err instanceof PlasmiteError);
      assert.equal(err.kind, ErrorKind.Io);
      return true;
    }
  );
});

test("JSON forwarding retains bytes and tags", async () => {
  await withPoolAsync("byte-fields", async ({ pool }) => {
    const bytes = Buffer.from([0, 255, 1]);
    const first = await feedAndRead(pool, { blob: bytes }, { tags: ["alpha"] });
    const second = await pool.feed(first);
    const stream = await pool.fetch({ since: second.seq });
    try {
      const { value: stored } = await stream.next();
      assert.equal(stored.seq, second.seq);
      assert.equal(stored.time, second.time);
      assert.deepEqual(toNative(stored.data).blob, bytes);
      assert.deepEqual(stored.meta.tags, ["alpha"]);
      assert.equal((await stream.next()).done, true);
    } finally {
      stream.close();
    }
  });
});

test("remote tail encodes tags as repeated tag query params", async () => {
  const originalFetch = global.fetch;
  let capturedUrl = null;

  global.fetch = async (input) => {
    capturedUrl = new URL(String(input));
    return new Response(
      message(1n, 1n, {}, { tags: ["keep", "prod"] }),
      { headers: { "Plasmite-Incarnation": "demo" } },
    );
  };

  try {
    const client = new RemoteClient("http://127.0.0.1:9700");
    const pool = new RemotePool(client, "demo");
    for await (const message of await pool.follow({ since: "oldest",
      tags: ["keep", "prod"],
    })) {
      assert.equal(message.seq, 1);
      assert.equal(typeof message.time, "bigint");
      assert.deepEqual(message.meta.tags, ["keep", "prod"]);
      break;
    }

    assert.ok(capturedUrl, "expected fetch URL to be captured");
    assert.equal(capturedUrl.pathname, "/pools/demo/follow");
    assert.deepEqual(capturedUrl.searchParams.getAll("tag"), ["keep", "prod"]);
  } finally {
    global.fetch = originalFetch;
  }
});

test("remote tail preserves terminal retention-gap errors", async () => {
  const originalFetch = global.fetch;
  global.fetch = async () => new Response(
    control({ type: "error", error: { kind: "RetentionGap", message: "retention gap", missing: 7, next_seq: 18 } }),
    { headers: { "Plasmite-Incarnation": "demo" } },
  );

  try {
    const client = new RemoteClient("http://127.0.0.1:9700");
    const pool = new RemotePool(client, "demo");
    await assert.rejects(
      async () =>
        (await pool.follow({ since: 7 })).next(),
      (err) => {
        assert.ok(err instanceof PlasmiteError);
        assert.equal(err.kind, ErrorKind.RetentionGap);
        assert.equal(err.missing, 7);
        assert.equal(err.nextSeq, 18);
        return true;
      },
    );
  } finally {
    global.fetch = originalFetch;
  }
});

test("remote errors with unknown kind map to Io", async () => {
  const originalFetch = global.fetch;
  global.fetch = async () => ({
    ok: false,
    status: 400,
    async text() {
      return '{"error":{"kind":"NoSuchKind","message":"bad request"}}';
    },
  });

  try {
    const client = new RemoteClient("http://127.0.0.1:9700");
    const pool = new RemotePool(client, "demo");
    await assert.rejects(
      pool.feed({ value: 1 }),
      (err) => {
        assert.equal(err.kind, ErrorKind.Io);
        return true;
      }
    );
  } finally {
    global.fetch = originalFetch;
  }
});

test("remote append rejects invalid durability before fetch", async () => {
  const originalFetch = global.fetch;
  let called = false;
  global.fetch = async () => {
    called = true;
    throw new Error("unexpected fetch");
  };

  try {
    const client = new RemoteClient("http://127.0.0.1:9700");
    const pool = new RemotePool(client, "demo");
    await assert.rejects(
      pool.feed({ value: 1 }, { durability: "bogus" }),
      /durability must be Durability\.Fast or Durability\.Flush/
    );
    assert.equal(called, false);
  } finally {
    global.fetch = originalFetch;
  }
});

test("UDP SDK waits without blocking, cancels, and rejects imprecise sequence numbers", async () => {
  let closeCalls = 0;
  const follow = new UdpFollow({
    async nextEventWait(timeoutMs) {
      assert.equal(timeoutMs, 1000n);
      await new Promise(resolve => setTimeout(resolve, 10));
      return { status: 0, event: null };
    },
    get isFinished() {
      return false;
    },
    close() {
      closeCalls += 1;
    },
  });
  const pool = new UdpPool({
    follow() {
      assert.fail("unsafe start values must be rejected before calling the native addon");
    },
    close() {},
  });

  await assert.rejects(
    pool.follow({ since: Number.MAX_SAFE_INTEGER + 1 }),
    err => err.kind === ErrorKind.Usage,
  );

  let timerFired = false;
  const timer = setTimeout(() => {
    timerFired = true;
    follow.cancel();
  }, 5);
  try {
    assert.equal(await follow.nextEvent(1000), null);
    assert.equal(timerFired, true);
    assert.equal(closeCalls, 1);
    assert.equal(follow.finished, true);
  } finally {
    clearTimeout(timer);
    follow.close();
    pool.close();
  }
});

test("UDP follow handshake is async, bounded, and safe when its pool closes", async () => {
  const blackhole = dgram.createSocket("udp4");
  const firstRequest = new Promise((resolve) => {
    blackhole.once("message", (message) => resolve(message));
  });
  await new Promise((resolve, reject) => {
    blackhole.once("error", reject);
    blackhole.bind(0, "127.0.0.1", resolve);
  });

  const port = blackhole.address().port;
  const client = new UdpClient(`udp://127.0.0.1:${port}`);
  const pool = client.openPool("udp-opening");
  let openingSettled = false;
  let closedAt = null;
  let openedFollow = null;
  const startedAt = Date.now();
  let closeTimer;
  let requestTimer;

  try {
    const closeDuringOpen = new Promise((resolve) => {
      closeTimer = setTimeout(() => {
        closedAt = Date.now();
        pool.close();
        resolve();
      }, 25);
    });
    const opening = pool.fetch({ since: "oldest" }).then(
      (follow) => {
        openingSettled = true;
        openedFollow = follow;
        return { follow };
      },
      (error) => {
        openingSettled = true;
        return { error };
      },
    );
    const requestTimeout = new Promise((_, reject) => {
      requestTimer = setTimeout(() => reject(new Error("UDP follow sent no request")), 1500);
    });
    const request = await Promise.race([firstRequest, requestTimeout]);
    clearTimeout(requestTimer);
    assert.ok(request.length > 0);
    await closeDuringOpen;

    assert.ok(closedAt - startedAt < 500, "pool close waited for the native handshake");
    assert.equal(openingSettled, false, "the silent peer should leave the handshake pending");

    const result = await opening;
    const elapsedMs = Date.now() - startedAt;
    assert.ok(result.error instanceof Error, "silent peer should fail the startup handshake");
    assert.match(result.error.message, /startup deadline/);
    assert.ok(elapsedMs >= 4500, `handshake ended before its deadline (${elapsedMs} ms)`);
    assert.ok(elapsedMs < 7000, `handshake exceeded its five-second bound (${elapsedMs} ms)`);
  } finally {
    clearTimeout(closeTimer);
    clearTimeout(requestTimer);
    openedFollow?.close();
    pool.close();
    client.close();
    await new Promise((resolve) => blackhole.close(resolve));
  }
});

test("UDP SDK sends JSON and forwards a message through a server process", async (t) => {
  const repoRoot = path.resolve(__dirname, "../../..");
  const binary = process.env.PLASMITE_BIN ?? path.join(repoRoot, "target", "debug", "plasmite");
  if (!fs.existsSync(binary)) {
    t.skip(`Plasmite CLI is not built: ${binary}`);
    return;
  }

  const temp = makeTempDir();
  const poolDir = path.join(temp, "pools");
  const home = path.join(temp, "home");
  const ready = path.join(temp, "server-ready");
  fs.mkdirSync(poolDir, { recursive: true });
  fs.mkdirSync(home, { recursive: true });

  const held = dgram.createSocket("udp4");
  const port = await new Promise((resolve, reject) => {
    held.once("error", reject);
    held.bind(0, "127.0.0.1", () => resolve(held.address().port));
  });
  await new Promise((resolve) => held.close(resolve));

  const localClient = new Client(poolDir);
  localClient.createPool("udp-sdk", DEFAULT_POOL_SIZE_BYTES).close();
  const localPool = await localClient.openPool("udp-sdk", { source: "original-sensor" });
  const original = await feedAndRead(localPool, { origin: "sensor", value: 7 }, { tags: ["source"] });
  const server = childProcess.spawn(
    binary,
    [
      "--dir", poolDir,
      "serve",
      "--bind", "127.0.0.1:0",
      "--remote-bind", "127.0.0.1:0",
      `--udp=127.0.0.1:${port}`,
      "--udp-follow", "--ready-file", ready,
    ],
    {
      cwd: repoRoot,
      env: {
        ...process.env,
        HOME: home,
        APPDATA: home,
        XDG_CONFIG_HOME: path.join(home, ".config"),
      },
      stdio: ["ignore", "ignore", "pipe"],
    },
  );
  let serverError = "";
  server.stderr.setEncoding("utf8");
  server.stderr.on("data", (chunk) => { serverError += chunk; });

  let udpPool;
  let follow;
  try {
    const readyDeadline = Date.now() + 10_000;
    while (!fs.existsSync(ready)) {
      if (server.exitCode !== null) {
        assert.fail(`server exited before readiness: ${serverError}`);
      }
      if (Date.now() >= readyDeadline) {
        assert.fail(`server did not become ready: ${serverError}`);
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }

    const sourceCase = JSON.parse(fs.readFileSync(
      path.join(repoRoot, "tests/fixtures/conformance/udp-source.json"), "utf8",
    ));
    const ref = `udp://127.0.0.1:${port}/udp-sdk`;
    for (const source of sourceCase.invalid_sources) {
      await assert.rejects(localClient.openPool(ref, { source }), { kind: ErrorKind.Usage });
    }
    udpPool = await localClient.openPool(ref, { source: sourceCase.source });
    follow = await udpPool.follow({ after: original.seq });

    let payloadReads = 0;
    const payload = {
      origin: "json",
      get value() { payloadReads++; return 8; },
      exact: 9223372036854775807n,
      bytes: Buffer.from([0, 255]),
      negativeZero: -0,
    };
    assert.equal(await udpPool.feed(payload, { tags: ["sensor"] }), null);
    assert.equal(payloadReads, 1);
    const jsonEvent = await nextUdpFrame(follow);
    assert.equal(jsonEvent.message.data.origin, "json");
    assert.equal(jsonEvent.message.data.value, 8);
    assert.equal(jsonEvent.message.data.exact, 9223372036854775807n);
    assert.deepEqual(jsonEvent.message.data.bytes, Buffer.from([0, 255]));
    assert.ok(Object.is(jsonEvent.message.data.negativeZero, -0));
    assert.deepEqual(jsonEvent.message.meta.tags, ["sensor"]);
    assert.equal(jsonEvent.message.meta.source, sourceCase.source);
    const jsonTime = parseMessage(localPool._getJson(jsonEvent.seq)).time;
    assert.equal(jsonEvent.time, jsonTime);
    assert.ok(jsonEvent.time > (1n << 53n));
    assert.equal(parseMessage(localPool._getJson(jsonEvent.seq)).data.value, 8);

    assert.equal(await udpPool.feed(Buffer.from('{"value":9}'), { format: "json" }), null);
    const explicitEvent = await nextUdpFrame(follow);
    assert.equal(explicitEvent.message.data.value, 9);
    assert.equal(explicitEvent.message.meta.source, sourceCase.source);

    assert.equal(await udpPool.feed(original), null);
    const forwardedEvent = await nextUdpFrame(follow);
    assert.equal(forwardedEvent.message.data.origin, "sensor");
    assert.equal(forwardedEvent.message.data.value, 7);
    assert.deepEqual(forwardedEvent.message.meta.tags, ["source"]);
    assert.equal(forwardedEvent.message.meta.source, "original-sensor");
    assert.equal(parseMessage(localPool._getJson(forwardedEvent.seq)).data.value, 7);

    const largeStart = (1n << 53n) + 1n;
    await assert.rejects(udpPool.fetch({ since: largeStart }),
      err => err.kind === ErrorKind.Usage);

    const cancelFollow = await udpPool.follow();
    await cancelFollow.nextEvent(0);
    const controller = new AbortController();
    const pending = cancelFollow.nextEvent(5000, { signal: controller.signal });
    setTimeout(() => controller.abort(), 10);
    await assert.rejects(pending, (err) => err.name === "AbortError");
    // Aborting one wait leaves the follower reusable and releases its read lease.
    assert.equal(await cancelFollow.nextEvent(0), null);
    const afterCancel = await localPool.feed({ afterCancel: true });
    const resumed = await nextUdpFrame(cancelFollow);
    assert.equal(resumed.seq, afterCancel.seq);
    assert.equal(resumed.message.data.afterCancel, true);
    cancelFollow.close();

    const ownedFollow = await udpPool.fetch({ since: original.seq });
    let ownedFrame;
    for await (const message of ownedFollow) { ownedFrame = message; break; }
    ownedFollow.close();
    assert.equal(ownedFrame.data.origin, "sensor");
    assert.equal(ownedFrame.seq, original.seq);
    assert.equal(ownedFrame.data.value, 7);
    ownedFrame.data.value = 123;
    assert.equal(ownedFrame.field("value"), 7);

    const returnFollow = await udpPool.follow();
    await returnFollow.nextEvent(0);
    const events = returnFollow.events({ pollIntervalMs: 5000 });
    const idleNext = events.next();
    setTimeout(() => events.return(), 5);
    assert.equal((await idleNext).done, true);
    returnFollow.close();

    const closeFollow = await udpPool.follow();
    await closeFollow.nextEvent(0);
    const pendingClose = closeFollow.nextEvent(5000);
    setTimeout(() => closeFollow.close(), 10);
    assert.equal(await pendingClose, null);
  } finally {
    if (follow) follow.close();
    if (udpPool) udpPool.close();
    localPool.close();
    localClient.close();
    if (server.exitCode === null) {
      server.kill("SIGTERM");
      await Promise.race([
        new Promise((resolve) => server.once("exit", resolve)),
        new Promise((resolve) => setTimeout(resolve, 3000)),
      ]);
    }
    if (server.exitCode === null) server.kill("SIGKILL");
    fs.rmSync(temp, { recursive: true, force: true });
  }
});

async function nextUdpFrame(follow) {
  const deadline = Date.now() + 5000;
  while (Date.now() < deadline) {
    const event = await follow.nextEvent(100);
    if (event?.kind === "frame") return event;
  }
  assert.fail("UDP follower did not receive a frame");
}

test("UDP native frames retain arrival order, duplicates, and exact timestamps", { timeout: 5000 }, async (t) => {
  const temp = makeTempDir();
  const client = new Client(temp);
  const pool = client.createPool("udp-order", DEFAULT_POOL_SIZE_BYTES);
  const original = await feedForTest(pool, { value: 17 }, ["tag"]);
  const base = BigInt(Number.MAX_SAFE_INTEGER) - 20n;
  const timestamp = 1_700_000_000_000_000_001n;
  const peer = dgram.createSocket("udp4");
  let udpClient, udpPool, follow;
  t.after(() => {
    follow?.close();
    udpPool?.close();
    udpClient?.close();
    peer.close();
    pool.close();
    client.close();
    fs.rmSync(temp, { recursive: true, force: true });
  });
  await new Promise((resolve) => peer.bind(0, "127.0.0.1", resolve));
  let started = false;
  peer.on("message", (request, address) => {
    if (request[6] !== 1 || started) return;
    const id = request.subarray(8, 24);
    const subscribe = JSON.parse(request.subarray(24));
    const send = (op, body) => peer.send(Buffer.concat([
      Buffer.from([0, 80, 85, 68, 80, 2, op, 0]), id, Buffer.from(body),
    ]), address.port, address.address);
    if (!subscribe.cookie) {
      send(3, JSON.stringify({ cookie: { expires_ms: 10000, mac: "test-cookie" } }));
      return;
    }
    assert.equal(subscribe.cookie.mac, "test-cookie");
    started = true;
    const data = seq => send(7,
      `{"seq":${seq},"time":"2023-11-14T22:13:20.000000001Z","meta":{"tags":["tag"]},"data":{"value":17}}\n`);
    const progress = (terminal) => send(4,
      `{"start_seq":${base + 10n},"next_seq":${base + 13n},"end_seq":${base + 12n},"lease_ms":30000,"terminal":${terminal}}`);
    data(base + 10n);
    progress(false);
    send(5, `{"first":${base + 11n},"last":${base + 11n},"reason":"pressure"}`);
    for (const seq of [base + 12n, base + 11n, base + 12n]) data(seq);
    progress(true);
  });
  udpClient = new UdpClient(`udp://127.0.0.1:${peer.address().port}`);
  udpPool = udpClient.openPool("sensors");
  follow = await udpPool.fetch({ last: 4 });
  const events = [];
  for (let i = 0; i < 7; i++) events.push(await follow.nextEvent(1000));
  assert.equal(await follow.nextEvent(0), null);
  const frames = events.filter((event) => event?.kind === "frame");
  assert.deepEqual(frames.map((frame) => frame.seq), [base + 10n, base + 12n, base + 11n, base + 12n].map(Number));
  for (const frame of frames) {
    assert.equal(frame.time, timestamp);
    assert.equal(frame.message.seq, frame.seq);
    assert.deepEqual(toNative(frame.message.data), { value: 17 });
  }
  assert.deepEqual(events.filter((event) => event?.kind === "skip").map((event) => [event.first, event.last, event.reason]),
    [[Number(base + 11n), Number(base + 11n), "pressure"]]);
  const progress = events.filter((event) => event?.kind === "progress");
  assert.deepEqual(progress.map((event) => event.nextSeq), [Number(base + 13n), Number(base + 13n)]);
  assert.equal(progress.at(-1).terminal, true);
});


test("feed receipts identify immutable stored messages", async () => {
  await withPoolAsync("identities", async ({ pool }) => {
    const value = { nested: [1, { text: "hello" }] };
    const first = await feedAndRead(pool, value, { tags: ["tag"], durability: Durability.Flush });
    assert.ok(first instanceof Message);
    assert.equal(first.seq, 1);
    assert.equal(first.time, parseMessage(pool._getJson(first.seq)).time);
    assert.ok(first.time > 2n ** 53n);
    value.nested.length = 0;
    assert.deepEqual(toNative(first.data), { nested: [1, { text: "hello" }] });
    const second = await pool.feed(first);
    assert.equal(second.seq, 2);
    assert.equal(second.time, parseMessage(pool._getJson(2n)).time);
    await assert.rejects(pool.feed(Buffer.from("bad")), { kind: ErrorKind.Usage });
    await assert.rejects(pool.feed(Buffer.from("bad"), { format: "json" }));
    await assert.rejects(pool.feed(Buffer.from("bad"), { format: "binary" }));
    assert.equal((await pool.feed({})).seq, 3);
  });
});

test("follow defaults to new messages and history requires a selection", async () => {
  await withPoolAsync("follow-default", async ({pool}) => {
    await feedForTest(pool, {old:1}, ["skip"]);
    await feedForTest(pool, {old:2}, ["keep"]);
    const stream = (await pool.follow())._stream;
    try {
      assert.equal((await stream.nextJsonWait(0)).status, 0);
      const appended = await feedForTest(pool, {new:1}, ["keep"]);
      const item = await stream.nextJsonWait(100);
      assert.equal(item.status, 1);
      assert.equal(item.view.seq, BigInt(appended.seq));
    } finally { stream.close(); }
    const seen=[];
    for await (const message of await pool.fetch({ last: 2 })) seen.push(message.seq);
    assert.deepEqual(seen,[2,3]);
    const retained=[];
    for await (const message of await pool.fetch()) retained.push(message.seq);
    assert.deepEqual(retained,[1,2,3]);
  });
});


test("2.0 listener opens before first pull, resumes, and inspects history", async () => {
  await withPoolAsync("v2-listener", async ({ pool }) => {
    const old = await pool.feed({ n: 1 }, { tags: ["keep"] });
    const reader = await pool.follow({ tags: ["keep"] });
    try {
      assert.deepEqual(await reader.read({ timeoutMs: 0 }), null);
      await pool.feed({ n: 2 });
      const added = await feedAndRead(pool, { n: 3 }, { tags: ["keep"] });
      assert.equal((await reader.next()).value.seq, added.seq);
      assert.equal(typeof added.time, "bigint");
      assert.deepEqual(pool.info().bounds, { oldest: old.seq, newest: added.seq });
      const batch = await pool.fetch({ since: added.seq, tags: ["keep"] });
      const forwarded = await feedAndRead(pool, added);
      assert.deepEqual(forwarded.meta.tags, added.meta.tags);
      assert.equal((await batch.next()).value.seq, added.seq);
      assert.equal((await batch.next()).done, true);
      await assert.rejects(pool.feed(added, { tags: [] }), err => err.kind === ErrorKind.Usage);
      const view = await feedAndRead(pool, added);
      assert.deepEqual([...view.meta.tags], added.meta.tags);
      await assert.rejects(pool.feed(view, { tags: [] }), err => err.kind === ErrorKind.Usage);
      await assert.rejects(pool.fetch({ since: "oldest", last: 1 }), err => err.kind === ErrorKind.Usage);
    } finally {
      await reader.return();
    }
  });
});

const conformance = JSON.parse(fs.readFileSync(
  path.resolve(__dirname, "../../../tests/fixtures/conformance/reads.json"), "utf8",
));

async function conformanceFeed(pool, records) {
  for (const record of records) await pool.feed(record.data, { tags: record.tags });
}

function selection({ since, last, tags }) {
  return { since, last, tags };
}

async function checkReadCases(pool) {
  for (const [single, cases] of [[false, conformance.fetch], [true, conformance.single_fetch]]) {
    for (const entry of cases) {
      const start = () => pool.fetch(selection(entry));
      if (entry.error) {
        await assert.rejects(start, err => err.kind === ErrorKind[entry.error], entry.name);
        continue;
      }
      const reader = await start();
      try {
        const sequences = [];
        for await (const message of reader) {
          const seq = Number(message.seq);
          if (seq === 1) assert.deepEqual([...message.meta.tags], conformance.seed[0].tags);
          sequences.push(seq);
          if (single) break;
        }
        assert.deepEqual(sequences, entry.expect, entry.name);
      } finally {
        await reader.return();
      }
    }
  }

  const snapshot = conformance.fetch_snapshot;
  const reader = await pool.fetch();
  await conformanceFeed(pool, snapshot.after_open);
  const sequences = [];
  for await (const message of reader) sequences.push(Number(message.seq));
  assert.deepEqual(sequences, snapshot.expect, snapshot.name);
}

test("2.0 shared conformance covers retained history, snapshots, and gaps", async () => {
  await withPoolAsync("events", async ({ client, pool }) => {
    await assert.rejects(client.openPool("missing"), err => err.kind === ErrorKind[conformance.pools.missing]);
    assert.throws(() => client.createPool("events"), err => err.kind === ErrorKind[conformance.pools.existing]);
    await assert.rejects(pool.feed([]), err => err.kind === ErrorKind[conformance.pools.non_object_feed]);
    const invalid = conformance.invalid_tags;
    await assert.rejects(pool.feed(invalid.data, { tags: invalid.tags }), { kind: ErrorKind[invalid.error] });
    await conformanceFeed(pool, conformance.seed);
    await checkReadCases(pool);
  });
  const retained = conformance.retention;
  await withPoolAsync("retained", async ({ pool }) => {
    for (let i = 0; i < retained.inserts; i++) {
      await pool.feed({ i, padding: "x".repeat(retained.padding_bytes) });
    }
    await assert.rejects(pool.fetch({ since: retained.since, tags: retained.tags }), err => {
      assert.equal(err.kind, ErrorKind[retained.error]);
      assert.equal(err.missing, Number(retained.since));
      assert.equal(err.nextSeq, pool.info().bounds.oldest);
      return true;
    });
  }, retained.size);
  await withPoolAsync("unused", async ({ client, poolDir }) => {
    const previous = conformance.previous_release;
    const source = path.resolve(__dirname, "../../..", previous.fixture);
    const copy = path.join(poolDir, "previous.plasmite");
    fs.copyFileSync(source, copy);
    await assert.rejects(client.openPool("previous"), /Plasmite 1\.x pool/);
    assert.deepEqual(fs.readFileSync(copy), fs.readFileSync(source));
  });
});

async function checkLiveCases(withFreshPool) {
  for (const entry of conformance.follow) {
    await withFreshPool(async pool => {
      await conformanceFeed(pool, conformance.seed);
      const controller = new AbortController();
      const reader = await pool.follow({ ...selection(entry), signal: controller.signal });
      try {
        await conformanceFeed(pool, entry.after_open ?? []);
        const sequences = [];
        for (const _ of entry.expect) sequences.push(Number((await reader.read({ timeoutMs: 2000 })).seq));
        assert.deepEqual(sequences, entry.expect, entry.name);
        controller.abort();
        assert.equal((await reader.next()).done, true);
      } finally {
        await reader.return();
      }
    });
  }
}

test("2.0 shared conformance covers live starts, checkpoints, and cancellation", async () => {
  await checkLiveCases(run => withPoolAsync("events", ({ pool }) => run(pool)));
});

test("2.0 shared reads use the same contract over HTTP", { timeout: 20000 }, async t => {
  const binary = process.env.PLASMITE_BIN ?? path.resolve(__dirname, "../../../target/debug/plasmite");
  if (!fs.existsSync(binary)) {
    t.skip("Plasmite CLI is not built");
    return;
  }
  const directory = makeTempDir();
  const server = childProcess.spawn(binary, [
    "--dir", directory, "serve", "--bind", "127.0.0.1:0", "--remote-bind", "127.0.0.1:0",
  ], {
    env: { ...process.env, HOME: directory, APPDATA: directory, XDG_CONFIG_HOME: path.join(directory, ".config") },
    stdio: ["ignore", "ignore", "pipe"],
  });
  let stderr = "";
  server.stderr.on("data", chunk => { stderr += chunk; });
  t.after(async () => {
    if (server.exitCode === null) {
      const exited = new Promise(resolve => server.once("exit", resolve));
      server.kill();
      await exited;
    }
    fs.rmSync(directory, { recursive: true, force: true });
  });
  const bind = path.join(directory, ".plasmite-serve", "local.json");
  const deadline = Date.now() + 5000;
  while (!fs.existsSync(bind)) {
    assert.ok(server.exitCode === null && Date.now() < deadline, stderr || "server did not start");
    await new Promise(resolve => setTimeout(resolve, 10));
  }
  const address = "http://" + JSON.parse(fs.readFileSync(bind, "utf8"));
  const client = new RemoteClient(address);
  assert.equal((await client.listPools()).length, 0);
  await assert.rejects(client.openPool("missing"), { kind: ErrorKind[conformance.pools.missing] });
  const history = await client.createPool("history");
  using nativeClient = new Client(directory);
  await using commonOpen = await nativeClient.openPool(address + "/history");
  assert.match((await commonOpen.info()).name, /history(?:\.plasmite)?$/);
  // Even ordinary starts wait for HTTP headers, so the native call must yield.
  for (const finite of [true, false]) {
    const opening = commonOpen._inner.openRead(finite, 0, 0n, [], true);
    assert.ok(opening instanceof Promise);
    (await opening).close();
  }
  await using portableOpen = await nativeClient.openPool(address + "/pools/history", { token: "" });
  assert.match((await portableOpen.info()).name, /history(?:\.plasmite)?$/);
  await assert.rejects(client.createPool("history"), { kind: ErrorKind[conformance.pools.existing] });
  await assert.rejects(history.feed([]), { kind: ErrorKind[conformance.pools.non_object_feed] });
  const invalid = conformance.invalid_tags;
  await assert.rejects(history.feed(invalid.data, { tags: invalid.tags }), { kind: ErrorKind[invalid.error] });
  const changing = await client.createPool("timed-read");
  {
    await using active = await changing.follow();
    assert.equal(await active.read({ timeoutMs: 10 }), null);
    const pending = active.next();
    await assert.rejects(active.read({ timeoutMs: 0 }), { kind: ErrorKind.Busy });
    const stored = await changing.feed({ from: "remote" });
    assert.equal((await pending).value.seq, stored.seq);
  }
  await conformanceFeed(history, conformance.seed);
  await checkReadCases(history);

  let next = 0;
  await checkLiveCases(async run => run(await client.createPool(`live-${next++}`)));

  const retained = conformance.retention;
  const pool = await client.createPool("retained", retained.size);
  for (let i = 0; i < retained.inserts; i++) {
    await pool.feed({ i, padding: "x".repeat(retained.padding_bytes) });
  }
  const reader = await pool.fetch({ since: retained.since, tags: retained.tags });
  const oldest = (await pool.info()).bounds.oldest;
  try {
    await assert.rejects(reader.next(), {
      kind: ErrorKind[retained.error], missing: Number(retained.since), nextSeq: oldest,
    });
  } finally {
    await reader.return();
  }
});
