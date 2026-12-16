const test = require("node:test");
const assert = require("node:assert/strict");
const { RemoteClient, RemotePool } = require("../remote");
const { PlasmiteError } = require("../errors");

const { message, control } = require("./http_records");
const { timeText } = require("../message");
const { Message } = require("../views");

async function stub(response, run) {
  const previous = global.fetch;
  let call;
  global.fetch = async (url, options) => { call = { url, options }; return response; };
  try { await run(() => call); } finally { global.fetch = previous; }
}

test("remote creation defaults to 4 MiB and respects explicit sizes", async () => {
  const client = new RemoteClient("https://example.com");
  for (const [options, size] of [[undefined, 4194304], [{}, 4194304], [{ sizeBytes: 1048576 }, 1048576]]) {
    await stub(new Response(JSON.stringify({ pool: { name: "events", file_size: size } })), async (getCall) => {
      await client.createPool("events", options);
      assert.equal(JSON.parse(getCall().options.body).size_bytes, size);
    });
  }
});

function responseChunks(chunks, cancelled = () => {}) {
  return new Response(new ReadableStream({
    start(controller) { for (const chunk of chunks) controller.enqueue(chunk); controller.close(); },
    cancel: cancelled,
  }));
}

test("a per-pool token covers the open and later requests without changing the client", async () => {
  const client = new RemoteClient("https://example.com", { token: "client-key" });
  const info = () => new Response(JSON.stringify({ pool: { name: "events", size_bytes: 1048576 } }));
  let pool;
  await stub(info(), async (getCall) => {
    pool = await client.openPool("events", { token: "pool-key" });
    assert.equal(getCall().options.headers.Authorization, "Bearer pool-key");
  });
  await stub(info(), async (getCall) => {
    await pool.info();
    assert.equal(getCall().options.headers.Authorization, "Bearer pool-key");
  });
  await stub(info(), async (getCall) => {
    await client.poolInfo("events");
    assert.equal(getCall().options.headers.Authorization, "Bearer client-key");
  });
});

test("JSON HTTP reads preserve exact values across arbitrary transport boundaries", async () => {
  const payload = Buffer.from([0, 255, 23, 0, 9]);
  const seq = 9007199254740990n;
  const ns = 18446744073709551615n;
  const record = (sequence, time) => message(sequence, time,
    { data: payload.toString("base64"), exact: JSON.rawJSON("9223372036854775807"), text: "雪" },
    { types: { "/data/data": "bytes/base64" } });
  const bytes = Buffer.concat([record(seq, ns), record(seq + 1n, ns - 1n), control({ type: "complete" })]);
  const unicode = bytes.indexOf(Buffer.from("雪"));
  const chunks = [bytes.subarray(0, 3), bytes.subarray(3, unicode + 1), bytes.subarray(unicode + 1)];
  await stub(responseChunks(chunks), async (getCall) => {
    const pool = new RemotePool(new RemoteClient("https://example.com", { token: "secret" }), "a/b");
    const received = [];
    for await (const value of await pool.fetch({ since: seq, tags: ["x", "y"] })) received.push(value);
    assert.equal(received.length, 2);
    assert.equal(received[0].seq, Number(seq));
    assert.ok(received[0] instanceof Message);
    assert.equal(received[0].time, ns);
    assert.equal(received[1].seq, Number(seq + 1n));
    bytes.fill(0);
    for (const value of received) {
      assert.deepEqual(value.data.data, payload);
      assert.equal(value.data.exact, 9223372036854775807n);
      assert.equal(value.data.text, "雪");
    }
    const call = getCall();
    assert.match(call.url, /a%2Fb\/fetch/);
    assert.equal(new URL(call.url).searchParams.get("since"), String(seq));
    assert.deepEqual(new URL(call.url).searchParams.getAll("tag"), ["x", "y"]);
    assert.equal(call.options.headers.Accept, "application/jsonl");
    assert.equal(call.options.headers.Authorization, "Bearer secret");
    assert.equal(call.options.redirect, "manual");
  });
});

test("JSON HTTP reads reject incomplete and oversized records", async () => {
  for (const bytes of [Buffer.alloc(3), message(1n, 1n, { value: "ab" }).subarray(0, 21)]) {
    await stub(responseChunks([bytes]), async () => {
      const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
      await assert.rejects(async () => { for await (const _ of await pool.follow()) {} }, /truncated/);
    });
  }
  const part = Buffer.alloc(16 * 1024 * 1024);
  await stub(responseChunks(Array(17).fill(part)), async () => {
    const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
    await assert.rejects((await pool.follow()).next(), /JSON stream record exceeds maximum size/);
  });
});

test("ending a JSON follow cancels transport while retained data stays usable", async () => {
  let cancelled = false;
  const response = new Response(new ReadableStream({
    start(controller) { controller.enqueue(message(1n, 1n, { text: "retained" })); },
    cancel() { cancelled = true; },
  }));
  await stub(response, async (getCall) => {
    const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
    const iterator = await pool.follow();
    const first = await iterator.next();
    await iterator.return();
    assert.equal(cancelled, true);
    assert.equal(getCall().options.signal.aborted, true);
    assert.equal(first.value.data.text, "retained");
  });
});

test("idle timeouts reuse one pull without accumulating promise handlers", async () => {
  const { promiseHooks } = require("node:v8");
  let stream;
  const response = new Response(new ReadableStream({
    start(controller) { stream = controller; },
  }));
  await stub(response, async () => {
    const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
    await using reader = await pool.follow();
    const handlers = new WeakMap();
    let most = 0;
    const stop = promiseHooks.onInit((_, parent) => {
      if (!parent) return;
      const count = (handlers.get(parent) ?? 0) + 1;
      handlers.set(parent, count);
      most = Math.max(most, count);
    });
    try {
      for (let i = 0; i < 20; i++) assert.equal(await reader.read({ timeoutMs: 0 }), null);
    } finally { stop(); }
    assert.ok(most < 20, "one pending promise acquired a handler on every timeout");
    stream.enqueue(message(1n, 1n, {}));
    assert.equal((await reader.read()).seq, 1);
    assert.equal(await reader.read({ timeoutMs: 0 }), null);
    stream.enqueue(message(2n, 2n, {}));
    stream.close();
    assert.equal((await reader.read()).seq, 2);
  });
});

test("JSON feed preserves durability and exact receipt identity", async () => {
  const time = 18446744073709551614n;
  const response = new Response(JSON.stringify({ seq: Number.MAX_SAFE_INTEGER, time: timeText(time) }));
  await stub(response, async (getCall) => {
    const pool = new RemotePool(new RemoteClient("https://example.com", { token: "secret" }), "p");
    await assert.rejects(pool.feed({ checked: true }, { durability: "constructor" }), /durability/);
    assert.equal(getCall(), undefined);
    const receipt = await pool.feed({ checked: true }, { durability: "flush" });
    assert.deepEqual(receipt, { seq: Number.MAX_SAFE_INTEGER, time });
    assert.equal(getCall().options.headers["Content-Type"], "application/json");
    assert.deepEqual(JSON.parse(getCall().options.body).data, { checked: true });
    assert.equal(JSON.parse(getCall().options.body).durability, "flush");
  });
});

test("JSON reads carry terminal retention errors and require a final record", async () => {
  const seq = 9007199254740990n;
  const failure = control({ type: "error", error: {
    kind: "RetentionGap", message: "lost", missing: JSON.rawJSON(String(seq)), next_seq: Number.MAX_SAFE_INTEGER,
  } });
  await stub(responseChunks([failure]), async () => {
    const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
    await assert.rejects((await pool.follow({ since: seq })).next(), (error) => {
      assert.ok(error instanceof PlasmiteError);
      assert.equal(error.missing, Number(seq));
      assert.equal(error.nextSeq, Number.MAX_SAFE_INTEGER);
      assert.equal(error.kind, 9);
      return true;
    });
  });
  await stub(responseChunks([message(1n, 1n, {})]), async () => {
    const pool = new RemotePool(new RemoteClient("http://localhost"), "p");
    const reader = await pool.fetch();
    assert.equal((await reader.next()).value.seq, 1);
    await assert.rejects(reader.next(), /without a control record/);
  });
});
