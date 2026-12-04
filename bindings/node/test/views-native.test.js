const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { Client, ErrorKind } = require('..');
const { field, toNative, toJson } = require('../advanced');

test('plaintext batch feeds publish together and retain byte fields', async t => {
  const binary = process.env.PLASMITE_BIN || path.resolve(__dirname, '../../../target/debug/plasmite');
  if (!fs.existsSync(binary)) return t.skip('build the Plasmite CLI to create a plaintext pool');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-batch-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  execFileSync(binary, ['--dir', dir, 'pool', 'create', 'samples']);
  const client = new Client(dir);
  const pool = await client.openPool('samples');
  t.after(() => { pool.close(); client.close(); });
  const values = [{ reading: Buffer.from([0, 255]) }, { reading: Buffer.from([2]) }];
  const live = await pool.follow();
  try { assert.equal(await live.readMany({ max: 2, timeoutMs: 10 }), null); }
  finally { live.close(); }
  await assert.rejects(pool.feedMany([values[0], 3]), error => error.kind === ErrorKind.Usage);
  const receipts = await pool.feedMany(values, { tags: ['sensor'] });
  const reader = await pool.fetch({ tags: ['sensor'] });
  t.after(() => reader.close());
  const messages = await reader.readMany({ max: 5 });
  assert.deepEqual(receipts.map(receipt => receipt.seq), [1, 2]);
  assert.deepEqual(messages.map(message => [message.seq, message.time]),
    receipts.map(receipt => [receipt.seq, receipt.time]));
  assert.deepEqual(messages.map(message => toNative(message.data).reading), values.map(value => value.reading));
  assert.deepEqual(await reader.readMany({ max: 5 }), []);
});

test('native views retain exact values and independent snapshot lifetime', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-view-'));
  const client = new Client(dir);
  const pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  await pool._feedJson(Buffer.from('{"metrics":{"power":42},"samples":[{"value":1},{"value":2}],"large":9223372036854775807,"negativeZero":-0.0,"__proto__":{"x":1},"then":null,"mixed":[null,false,0,""],"�":5}'));
  const [first, second] = await Promise.all([pool._getView(1n), pool._getView(1n)]);
  assert.equal(first.seq, 1);
  assert.equal('large' in first.data, true);
  assert.equal('absent' in first.data, false);
  assert.equal(first.data['\ud800'], undefined);
  assert.equal('\ud800' in first.data, false);
  assert.equal(first.data['�'], 5);
  assert.equal('bad\0key' in first.data, false);
  assert.equal(0 in first.data.samples, true);
  assert.equal(2 in first.data.samples, false);
  assert.deepEqual([...first.data.mixed], [null, false, 0, '']);
  assert.equal(typeof first.time, 'bigint');
  assert.equal(first.data.large, 9223372036854775807n);
  assert.equal(Object.is(first.data.negativeZero, -0), true);
  assert.equal(first.data.metrics, first.data.metrics);
  assert.deepEqual([...first.data.samples].map(x => x.value), [1, 2]);
  const native = toNative(first.data);
  assert.equal(Object.hasOwn(native, '__proto__'), true);
  assert.equal(Object.getPrototypeOf(native), Object.prototype);
  assert.equal(native.__proto__.x, 1);
  assert.match(toJson(first), /9223372036854775807/);
  assert.throws(() => JSON.stringify(first.data), TypeError);
  const metrics = first.data.metrics;
  const json = toJson(first.data);
  for (let i = 0; i < 30; i++) await pool.feed({ text: 'x'.repeat(4096) });
  await assert.rejects(pool._getView(1n), /not found|retention|sequence/i);
  pool.close();
  client.close();
  assert.equal(metrics.power, 42);
  const meta = second.meta;
  assert.equal(second.meta, meta);
  assert.equal(Object.getOwnPropertyDescriptor(meta, 'tags').value, meta.tags);
  assert.deepEqual([...meta.tags], []);
  assert.throws(() => { meta.tags = ['changed']; }, TypeError);
  assert.equal(second.data.samples.at(-1).value, 2);
  assert.equal(toJson(first.data), json);
  native.metrics.power = 1;
  assert.equal(first.data.metrics.power, 42);
});

test('default metadata survives forwarding and leaves tagged messages independent', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-meta-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  await pool.feed({ id: 1 });
  await pool.feed({ id: 2 }, { tags: ['other'] });
  const reader = await pool.fetch();
  const [plain, tagged] = await reader.readMany({ max: 2 });
  reader.close();
  assert.deepEqual(JSON.parse(plain.json).meta, { tags: [] });
  assert.deepEqual(toNative(tagged.meta), { tags: ['other'] });
  await pool.feed({ copied: plain.meta, tags: plain.meta.tags });
  const copy = await pool._getView(3n);
  assert.deepEqual(copy.data, { copied: { tags: [] }, tags: [] });
  assert.throws(() => plain.meta.tags.push('changed'), TypeError);
});

test('single-tag views preserve descriptors, detached iteration and native copies', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-single-tag-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  const labels = ['sensor "東"', 'x'.repeat(257)];
  for (const tag of labels) await pool.feed({ value: 1 }, { tags: [tag] });
  const reader = await pool.fetch();
  const messages = await reader.readMany({ max: 2 });
  reader.close();
  for (const [i, message] of messages.entries()) {
    const { meta } = message;
    const { tags } = meta;
    assert.equal(Object.getPrototypeOf(meta), null);
    assert.deepEqual(Object.keys(meta), ['tags']);
    assert.equal(Object.getOwnPropertyDescriptor(meta, 'tags').value, tags);
    assert.deepEqual(Object.getOwnPropertyDescriptor(tags, '0'),
      { value: labels[i], enumerable: true, writable: false, configurable: true });
    assert.equal(Object.getOwnPropertyDescriptor(tags, 'length').writable, false);
    const iterate = tags[Symbol.iterator];
    assert.equal(iterate, tags[Symbol.iterator]);
    assert.deepEqual([...iterate()], [labels[i]]);
    assert.throws(() => tags.push('changed'), TypeError);
    assert.throws(() => Object.defineProperty(meta, 'tags', { value: [] }), TypeError);
    assert.deepEqual(JSON.parse(message.json).meta, { tags: [labels[i]] });
    assert.deepEqual(toNative(meta), { tags: [labels[i]] });
    const { seq } = await pool.feed({ meta, tags });
    assert.deepEqual((await pool._getView(BigInt(seq))).data, { meta: { tags: [labels[i]] }, tags: [labels[i]] });
  }
});

test('multi-tag iteration reuses compact tags and streams oversized lists', async t => {
  const { messageReference } = require('../views');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-tag-iterator-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  const labels = ['roof', 'sensor "東"'];
  for (const [expected, compact] of [[labels, true], [[...labels, 'roof'], true], [[...labels, 'x'.repeat(8192)], false]]) {
    const { seq } = await pool.feed({ tags: ['payload', 'array'], reading: 42 }, { tags: expected });
    const message = await pool._getView(BigInt(seq));
    const owner = messageReference(message).backend.owner;
    const calls = [];
    const open = owner.tagCursor.bind(owner);
    Object.defineProperty(owner, 'tagCursor', { value(node) {
      const cursor = open(node);
      calls.push(typeof cursor);
      return cursor;
    } });
    assert.deepEqual([...field(message, 'tags')], ['payload', 'array']);
    const lookup = owner.lookup.bind(owner);
    Object.defineProperty(owner, 'lookup', { value(node, key) {
      assert.notEqual(key, 'tags', 'opening metadata already located its tag array');
      return lookup(node, key);
    } });
    const tags = message.meta.tags;
    assert.equal(tags.length, expected.length);
    assert.equal(tags[0], expected[0]);
    const iterate = tags[Symbol.iterator];
    const partial = iterate();
    assert.deepEqual(calls, []);
    assert.deepEqual(partial.next(), { done: false, value: expected[0] });
    partial.return();
    assert.deepEqual([...iterate()], expected);
    assert.deepEqual(calls, compact ? [] : ['object', 'object']);
    assert.throws(() => tags.push('changed'), TypeError);
    if (compact) {
      const again = await pool._getView(BigInt(seq));
      assert.notEqual(again.meta.tags, tags);
      assert.deepEqual([...again.meta.tags], expected);
      assert.deepEqual(toNative(again.meta), { tags: expected });
    }
  }
});

test('queued reads retain their pool after close', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-view-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  await pool.feed({ x: 1 });
  const reads = [pool._getView(1n), pool._getView(1n)];
  pool.close();
  const views = await Promise.all(reads);
  assert.deepEqual(views.map(x => x.data.x), [1, 1]);
  await assert.rejects(pool._getView(1n), error => error.kind === ErrorKind.Usage && /closed/.test(error.message));
  assert.throws(() => pool._getJson(1n), error => error.kind === ErrorKind.Usage && /closed/.test(error.message));
});

test('native cursor supports early return and mixed values across chunks', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-cursor-'));
  const client = new Client(dir), pool = client.createPool('views', 1024 * 1024);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  const values = Array.from({ length: 70 }, (_, i) => i % 3 === 0 ? null : i);
  await pool.feed({ values });
  const view = await pool._getView(1n);
  const first = field(view, 'values')[Symbol.iterator]();
  assert.deepEqual(first.next(), { value: null, done: false });
  first.return();
  assert.deepEqual([...field(view, 'values')], values);
  const retained = field(view, 'values')[Symbol.iterator]();
  assert.equal(retained.next().value, null);
  pool.close();
  assert.deepEqual([...retained], values.slice(1));
});

test('native byte views preserve bytes and export independent mutable buffers', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-bytes-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  const expected = Buffer.from('native-byte-fixture-with-zero\0');
  const receipt = await pool.feed({ blob: expected });
  const view = await pool._getView(receipt.seq);
  assert.equal(Array.isArray(view.data.blob), false);
  assert.deepEqual([...view.data.blob], [...expected]);
  const native = toNative(view.data);
  assert.ok(Buffer.isBuffer(native.blob));
  assert.deepEqual(native.blob, expected);
  native.blob[0] = 0;
  assert.equal(view.data.blob[0], expected[0]);
  assert.throws(() => { field(view, 'blob')[0] = 0; }, TypeError);
  assert.equal(toJson(view.data.blob), JSON.stringify(expected.toString('base64')));
});


test('large payload strings retain every code point across the native conversion', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-text-'));
  const client = new Client(dir), pool = client.createPool('strings', 1024 * 1024);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  for (const text of ['a'.repeat(1023), 'é'.repeat(512), '東京🚀\0'.repeat(1000),
    'x'.repeat(8192), 'x'.repeat(8192) + '🚀']) {
    const { seq } = await pool.feed({ text });
    const message = await pool._getView(BigInt(seq));
    assert.equal(message.data.text, text);
    assert.equal(field(message, 'text'), text);
  }
});

test('native conversion preserves stored key order and exact scalar semantics', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-conversion-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  await pool._feedJson(Buffer.from('{"z":-0.0,"9":9,"2":2,"a":"\\u0000\\n雪","safe":9007199254740991,"low":-9007199254740991,"nested":{"y":1,"b":2},"__proto__":{"ok":true}}'));
  const view = await pool._getView(1n);
  const native = toNative(view.data);
  assert.deepEqual(Object.keys(native), Object.keys(view.data));
  assert.deepEqual(Object.keys(native.nested), Object.keys(view.data.nested));
  assert.equal(Object.is(native.z, -0), true);
  assert.equal(native.a, '\0\n雪');
  assert.equal(native.safe, Number.MAX_SAFE_INTEGER);
  assert.equal(native.low, Number.MIN_SAFE_INTEGER);
  assert.equal(Object.hasOwn(native, '__proto__'), true);
  assert.equal(Object.getPrototypeOf(native), Object.prototype);
  await pool._feedJson(Buffer.from('{"z":9223372036854775807,"a":-9223372036854775808}'));
  const unsafe = toNative((await pool._getView(2n)).data);
  assert.equal(unsafe.z, 9223372036854775807n);
  assert.equal(unsafe.a, -9223372036854775808n);
  assert.deepEqual(Object.getOwnPropertyDescriptor(unsafe, 'z'), {
    value: 9223372036854775807n, writable: true, enumerable: true, configurable: true,
  });
  unsafe.z = 1n;
  assert.equal(unsafe.z, 1n);
  assert.equal(delete unsafe.a, true);
});


test('native copies select the parser only for JSON-safe owners', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-native-json-safe-'));
  const client = new Client(dir), pool = client.createPool('views', 65536);
  t.after(() => { pool.close(); client.close(); fs.rmSync(dir, { recursive: true, force: true }); });
  const dense = { z: Array.from({ length: 40 }, (_, index) => index), a: 2 };
  await pool.feed(dense);
  await pool._feedJson(Buffer.from('{"z":9223372036854775807}'));
  let parses = 0;
  const parse = text => { parses++; return JSON.parse(text); };
  const safe = await pool._inner.getView(1n);
  assert.deepEqual(safe.materialize(safe.dataNode(), parse), dense);
  assert.deepEqual(safe.materialize(undefined, parse), dense);
  assert.equal(parses, 2);
  const unsafe = await pool._inner.getView(2n);
  assert.equal(unsafe.materialize(unsafe.dataNode(), parse).z, 9223372036854775807n);
  assert.equal(unsafe.materialize(undefined, parse).z, 9223372036854775807n);
  assert.equal(parses, 2);
});
