// Give each case a fresh Wasm heap so the previous document cannot retain
// hundreds of MiB while the next one parses.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { decodeJsonMessage } = require('../portable');

if (process.argv.length === 2) {
  for (const layout of ['compact', 'spaced']) {
    for (const count of [2 ** 24 - 1, 2 ** 24, 2 ** 24 + 1]) {
      execFileSync(process.execPath, [__filename, layout, String(count)], { stdio: 'inherit' });
    }
  }
} else {
  const count = Number(process.argv[3]);
  const prefix = '{"seq":7,"time":"2026-12-01T11:24:01Z","meta":{"tags":[]},"data":{"samples":[';
  const space = process.argv[2] === 'compact' ? '' : ' ';
  const input = Buffer.from(prefix + space + '0,'.repeat(count - 1) + '1]}}');
  const samples = decodeJsonMessage(input).data.samples;
  assert.equal(samples.length, count);
  assert.equal(samples.at(-1), 1);
  console.log(process.argv[2], count, 'OK');
}
