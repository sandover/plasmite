const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const root = path.resolve(process.env.PLASMITE_HTTP_TEST_BINDING || path.join(__dirname, '..'));
const available = fs.existsSync(path.join(root, 'portable.js'));
const binary = process.env.PLASMITE_BIN || path.resolve(__dirname, '../../../target/debug/plasmite');
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

async function fetchReceipt(pool, receipt) {
  await using reader = await pool.fetch({ since: receipt.seq });
  const result = await reader.read();
  assert.equal(result.seq, receipt.seq);
  assert.equal(result.time, receipt.time);
  return result;
}

async function feedAndRead(pool, ...args) {
  return fetchReceipt(pool, await pool.feed(...args));
}

test('HTTP views preserve exact values, forwarding, transport limits and retained children', {
  skip: !available || !fs.existsSync(binary), timeout: 20000,
}, async t => {
  const { ErrorKind, Message } = require(root);
  const { RemoteClient, toNative } = require(path.join(root, "advanced"));
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'plasmite-http-views-'));
  const server = spawn(binary, ['--dir', directory, 'serve', '--bind', '127.0.0.1:0', '--remote-bind', '127.0.0.1:0'], {
    env: { ...process.env, HOME: directory, APPDATA: directory, XDG_CONFIG_HOME: path.join(directory, '.config') }, stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  server.stderr.on('data', value => { stderr += value; });
  t.after(async () => {
    if (server.exitCode === null) {
      const exited = new Promise(resolve => server.once('exit', resolve));
      server.kill(); await exited;
    }
    fs.rmSync(directory, { recursive: true, force: true });
  });
  const bind = path.join(directory, '.plasmite-serve', 'local.json');
  const deadline = Date.now() + 5000;
  while (!fs.existsSync(bind)) {
    assert.ok(server.exitCode === null && Date.now() < deadline, stderr || 'server did not start');
    await sleep(10);
  }
  const client = new RemoteClient('http://' + JSON.parse(fs.readFileSync(bind, 'utf8')));
  await client.createPool('views', {
    sizeBytes: 1048576, about: 'Readings', example: { file_size: 11, bounds: { oldest: 1 } },
  });
  const pool = await client.openPool('views');
  assert.equal((await pool.info()).about, 'Readings');
  assert.deepEqual((await client.listPools())[0].example, { file_size: 11, bounds: { oldest: 1 } });
  await pool.setDescription({ about: 'Kitchen readings' });
  assert.equal((await pool.info()).about, 'Kitchen readings');
  assert.equal((await pool.info()).example, undefined);
  const data = { metrics: { power: 42 }, exact: 9223372036854775807n,
    bytes: Buffer.from([0, 255]), zero: -0, samples: [{ value: 1 }], text: '雪\0😀' };
  const pending = pool.feed(data, { tags: ['source', '\0'] });
  data.metrics.power = 99; data.bytes[0] = 9;
  const first = await fetchReceipt(pool, await pending);
  assert.ok(first instanceof Message);
  assert.equal(first.data.metrics.power, 42);
  assert.equal(first.data.bytes[0], 0);
  assert.equal(first.data.exact, 9223372036854775807n);
  assert.ok(Object.is(first.data.zero, -0));
  assert.ok(first.time > 0n);
  const line = JSON.stringify(first);
  assert.equal(line, String(first));
  assert.deepEqual(JSON.parse(line).meta.types, { "/data/bytes": "bytes/base64" });
  assert.match(line, /"exact":9223372036854775807/);
  const encoded = Buffer.from(first.json);
  encoded.fill(0);
  assert.equal(first.data.exact, 9223372036854775807n);
  const copied = toNative(first.data);
  copied.samples[0].value = 99;
  assert.equal(first.data.samples[0].value, 1);
  const forwarded = await feedAndRead(pool, first);
  assert.deepEqual(toNative(forwarded.meta.tags), ['source', '\0']);
  assert.deepEqual(toNative(forwarded.data), toNative(first.data));
  await assert.rejects(pool.feed(first, { tags: [] }), err => err.kind === ErrorKind.Usage);
  const retagged = await feedAndRead(pool, first.data, { tags: [] });
  assert.deepEqual(toNative(retagged.meta.tags), []);
  const reader = await pool.fetch({ since: first.seq });
  const { value: fetched } = await reader.next();
  await reader.return();
  assert.equal(fetched.seq, first.seq);
  assert.equal(fetched.time, first.time);
  assert.deepEqual(toNative(fetched.data), toNative(first.data));
  const observed = [];
  for await (const message of await pool.fetch({ since: first.seq })) observed.push(message);
  assert.deepEqual(observed.map(value => value.seq), [first.seq, forwarded.seq, retagged.seq]);
  const forwardedMessage = await feedAndRead(pool, first);
  assert.deepEqual(forwardedMessage.meta.tags, ['source', '\0']);
  assert.ok(forwardedMessage.seq > retagged.seq);
  await assert.rejects(pool.feed(first, { tags: [] }), err => err.kind === ErrorKind.Usage);
  const fetch = global.fetch;
  // A failed feed frees its unpublished encoding. Caller snapshots live on.
  const portable = require(path.join(root, 'portable'));
  const beforeFailure = portable.diagnostics();
  global.fetch = async () => { throw new Error('deliberate transport failure'); };
  try {
    await assert.rejects(pool.feed({ value: 1 }), /deliberate transport failure/);
    await assert.rejects(pool.feed(first), /deliberate transport failure/);
  } finally { global.fetch = fetch; }
  assert.equal(portable.diagnostics().ownerCount, beforeFailure.ownerCount);
  assert.equal(portable.diagnostics().backingBytes, beforeFailure.backingBytes);
  assert.equal(first.data.metrics.power, 42);
  const json = await feedAndRead(pool, Buffer.from('{"maximum":9223372036854775807}'), {
    format: 'json', tags: ['exact'],
  });
  assert.ok(json instanceof Message);
  assert.equal(json.data.maximum, 9223372036854775807n);
  assert.deepEqual(json.meta.tags, ['exact']);
  await using labeled = await client.openPool('views', { source: 'sensor + 東京' });
  let reads = 0;
  const labeledValue = await feedAndRead(labeled, {
    get value() { reads++; return 1; },
  }, { durability: 'flush' });
  assert.equal(reads, 1);
  assert.equal(labeledValue.data.value, 1);
  assert.equal(labeledValue.meta.source, 'sensor + 東京');
  assert.equal((await feedAndRead(labeled, Buffer.from('{"value":2}'), { format: 'json' })).meta.source, 'sensor + 東京');
  assert.equal((await feedAndRead(pool, labeledValue)).meta.source, 'sensor + 東京');
  assert.equal((await feedAndRead(labeled, first)).meta.source, undefined);
  await assert.rejects(labeled.feed(Buffer.from(first.json), { format: 'binary' }), { kind: ErrorKind.Usage });
  const beforeInvalid = (await labeled.info()).bounds.newest;
  await assert.rejects(labeled.feed({ n: -9223372036854775809n }),
    err => err.kind === ErrorKind.Usage && err.message.includes('-9223372036854775809 at /data/n'));
  assert.equal((await labeled.info()).bounds.newest, beforeInvalid);
  await assert.rejects(labeled.feedMany([{ n: 0 }, { n: -9223372036854775809n }]),
    err => err.kind === ErrorKind.Usage && err.message.includes('-9223372036854775809 at /data/n'));
  const quiet = await labeled.follow();
  try { assert.equal(await quiet.readMany({ max: 2, timeoutMs: 10 }), null); }
  finally { quiet.close(); }
  const batchStart = (await labeled.info()).bounds.newest;
  const receipts = await labeled.feedMany([
    { n: 9223372036854775807n, bytes: Buffer.from([0, 255]), zero: -0 },
    { n: -9223372036854775808n, bytes: Buffer.from([255, 0]) },
  ], { tags: ['batch'], durability: 'flush' });
  assert.equal(receipts.length, 2);
  assert.equal(BigInt(receipts[0].seq), BigInt(batchStart) + 1n);
  await using batchReader = await labeled.fetch({ after: batchStart, tags: ['batch'] });
  const messages = [];
  while (messages.length < receipts.length) {
    const part = await batchReader.readMany({ max: 2, timeoutMs: 2000 });
    assert.ok(part.length > 0);
    messages.push(...part);
  }
  assert.deepEqual(await batchReader.readMany({ max: 2 }), []);
  assert.deepEqual(messages.map(({ seq, time }) => ({ seq, time })), receipts);
  assert.deepEqual(messages.map(message => [message.data.n, [...message.data.bytes]]),
    [[9223372036854775807n, [0, 255]], [-9223372036854775808n, [255, 0]]]);
  assert.ok(Object.is(messages[0].data.zero, -0));
  assert.ok(messages.every(message => message.meta.source === 'sensor + 東京'));
  await assert.rejects(client.openPool('views', { source: 'bad\nsource' }), { kind: ErrorKind.Usage });
  const child = fetched.data.samples;
  await client.deletePool('views');
  assert.equal(child[0].value, 1);
  assert.equal(first.data.exact, 9223372036854775807n);
});
