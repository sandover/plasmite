// Run against a dedicated server/pool directory; never point at a user's pool.
// node scripts/bench_http_views.js BASE_URL OUTPUT [operations=300] [repeats=7]
// PLASMITE_BENCH_BINDING selects a fixed package; RECEIPT_ONLY=1 skips read lanes.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { performance } = require('node:perf_hooks');
const root = path.resolve(process.env.PLASMITE_BENCH_BINDING || path.join(__dirname, '..'));
const { RemoteClient, field } = require(path.join(root, 'advanced'));
const [baseUrl, output] = process.argv.slice(2);
const operations = Number(process.argv[4] || 300), repeats = Number(process.argv[5] || 7);
assert.ok(baseUrl && output && Number.isSafeInteger(operations) && operations > 0);
assert.ok(Number.isSafeInteger(repeats) && repeats > 0);
const fixtures = {
  small: { metrics: { power: 42 }, samples: [1, 2, 3, 4] },
  wide: { metrics: { power: 42 }, ...Object.fromEntries(Array.from({ length: 256 }, (_, i) => ['field' + i, 'x'.repeat(64)])) },
  text64k: { metrics: { power: 42 }, text: 'x'.repeat(65536) },
  array: { metrics: { power: 42 }, samples: Array.from({ length: 4096 }, (_, value) => ({ value })) },
};
function serverCpuMs() {
  const pid = process.env.PLASMITE_BENCH_SERVER_PID;
  if (!pid) return null;
  assert.match(pid, /^[0-9]+$/);
  if (process.env.PLASMITE_SERVER_CPU_PROBE) {
    return Number(execFileSync(process.env.PLASMITE_SERVER_CPU_PROBE, [pid], { encoding: 'utf8' }).trim()) / 1e6;
  }
  const parts = execFileSync('ps', ['-p', pid, '-o', 'time='], { encoding: 'utf8' }).trim().split(':');
  return parts.reduce((total, part) => total * 60 + Number(part), 0) * 1000;
}
async function measure(name, run) {
  const serverStart = serverCpuMs(), cpu = process.cpuUsage(), start = performance.now();
  for (let i = 0; i < operations; i++) await run();
  const elapsedMs = performance.now() - start, used = process.cpuUsage(cpu), serverEnd = serverCpuMs();
  return { name, operations, elapsedMs, clientCpuUs: used.user + used.system,
    serverCpuMs: serverStart === null ? null : serverEnd - serverStart };
}
async function first(read) {
  const reader = await read;
  try { return (await reader.next()).value; }
  finally { await reader.return(); }
}
async function main() {
  const client = new RemoteClient(baseUrl), poolName = 'bench-http-' + crypto.randomBytes(6).toString('hex');
  await client.createPool(poolName, 64 * 1024 * 1024);
  await client.createPool(poolName + '-read', 64 * 1024 * 1024);
  const source = await client.openPool(poolName + '-read');
  const pool = await client.openPool(poolName), measurements = [];
  try {
    for (const [fixture, data] of Object.entries(fixtures)) {
      const prepared = await source.feed(data, { tags: ['fixture'] });
      const fetchSource = () => first(source.fetch({ since: prepared.seq }));
      const message = await fetchSource();
      const json = Buffer.from(JSON.stringify(data));
      async function append(value, options) {
        const receipt = await pool.feed(value, options);
        assert.ok(Number.isSafeInteger(receipt.seq) && receipt.seq > 0);
        assert.ok(receipt.time > 0n);
        return receipt;
      }
      const lanes = [
        ['append/object', () => append(data)],
        ['append/json-bytes', () => append(json, { format: 'json' })],
        ['forward/message', () => append(message)],
      ];
      for (const [name, run] of lanes) {
        const receipt = await run();
        const stored = await first(pool.fetch({ since: receipt.seq }));
        assert.equal(stored.seq, receipt.seq);
        assert.equal(stored.time, receipt.time);
        assert.deepEqual(stored.data, data);
        assert.deepEqual(stored.meta.tags, name === 'forward/message' ? ['fixture'] : []);
      }
      if (process.env.RECEIPT_ONLY !== '1') {
        lanes.push(
          ['get-selected/message', async () => {
            const stored = await fetchSource();
            assert.equal(stored.seq, prepared.seq);
            assert.equal(field(stored, 'metrics').power, 42);
          }],
          ['get-native/message', async () => {
            const stored = await fetchSource();
            assert.equal(stored.seq, prepared.seq);
            assert.equal(stored.data.metrics.power, 42);
          }],
        );
      }
      for (const [, run] of lanes) for (let i = 0; i < 5; i++) await run();
      const rows = [];
      for (let repeat = 0; repeat < repeats; repeat++) {
        for (const [name, run] of repeat % 2 ? [...lanes].reverse() : lanes) rows.push({ repeat, ...await measure(name, run) });
      }
      // Verify all data outside selected-field timing, including array/text contents.
      assert.deepEqual((await fetchSource()).data, data);
      measurements.push({ fixture, jsonDataBytes: json.length, rows });
    }
    const hashes = {};
    for (const file of ['remote.js', 'views.js', 'portable.js', 'portable/plasmite_core.wasm', 'portable/plasmite_core.wasm.br', 'portable/manifest.json']) {
      const full = path.join(root, file);
      if (fs.existsSync(full)) hashes[file] = crypto.createHash('sha256').update(fs.readFileSync(full)).digest('hex');
    }
    const probe = process.env.PLASMITE_SERVER_CPU_PROBE;
    if (probe) hashes.serverCpuProbe = crypto.createHash('sha256').update(fs.readFileSync(probe)).digest('hex');
    fs.writeFileSync(output, JSON.stringify({ node: process.version, operations, repeats, measurements, hashes,
      serverCpuProbe: process.env.PLASMITE_SERVER_CPU_PROBE || 'ps time (coarse)',
      limits: ['Sequential loopback HTTP includes fetch/request scheduling.',
        probe ? 'Server CPU uses the native process counter probe, sampled outside client timing.'
          : 'Server CPU uses ps time deltas; short intervals have coarse resolution.',
        'Append lanes include input preparation and verification of the returned receipt. Full payload checks run outside timing.',
        'JSON fixtures contain safe integers and no native bytes.'] }, null, 2) + '\n');
  } finally { await client.deletePool(poolName); await client.deletePool(poolName + '-read'); }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
