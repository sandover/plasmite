/* Check every payload through the documented local Node loop. */
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const [version, operation, poolPath, fixturePath, binding, ...tags] = process.argv.slice(2);
const plasmite = require(binding);
const legacy = version === "legacy";
const handoff = operation === "handoff";
const items = fs.readFileSync(fixturePath, "utf8").trimEnd().split("\n").map(JSON.parse);

function verify(message, sequence) {
  assert.equal(Number(message.seq), sequence);
  assert.deepEqual(message.data, items[sequence - 1]);
  assert.deepEqual(legacy ? message.tags : [...message.meta.tags], tags);
}

async function run() {
  const client = new plasmite.Client(path.dirname(poolPath));
  try {
    const pool = await client.openPool(poolPath);
    try {
      const reader = legacy
        ? pool.openStream(1n, BigInt(items.length), 3000, true)
        : await (handoff ? pool.follow() : pool.fetch());
      try {
        let sequence = 0;
        let feedNs = 0n;
        let readNs = 0n;
        const start = process.hrtime.bigint();
        if (handoff) {
          for (const value of items) {
            sequence++;
            const beforeFeed = process.hrtime.bigint();
            const receipt = legacy ? pool.append(value, tags) : await pool.feed(value, { tags });
            const beforeRead = process.hrtime.bigint();
            const message = legacy ? plasmite.parseMessage(reader.nextJson()) : (await reader.next()).value;
            const afterRead = process.hrtime.bigint();
            feedNs += beforeRead - beforeFeed;
            readNs += afterRead - beforeRead;
            assert.equal(Number(receipt.seq), sequence);
            verify(message, sequence);
          }
        } else if (legacy) {
          for (let index = 1; index <= items.length; index++) {
            verify(plasmite.parseMessage(reader.nextJson()), ++sequence);
          }
          assert.equal(reader.nextJson(), null);
        } else {
          for await (const message of reader) verify(message, ++sequence);
        }
        const elapsedNs = process.hrtime.bigint() - start;
        assert.equal(sequence, items.length);
        console.log(JSON.stringify({
          verified: sequence,
          elapsed_ns: Number(elapsedNs),
          ...(handoff && { feed_ns: Number(feedNs), read_ns: Number(readNs) }),
        }));
      } finally {
        reader.close();
      }
    } finally {
      pool.close();
    }
  } finally {
    client.close();
  }
}

run().catch(error => { console.error(error); process.exitCode = 1; });
