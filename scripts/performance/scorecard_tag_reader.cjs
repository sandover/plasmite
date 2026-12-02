/* Emit the matched messages from the public Node reader for the scorecard verifier. */
"use strict";
const path = require("node:path");
const [version, poolPath, binding, tag] = process.argv.slice(2);
const plasmite = require(binding);

async function run() {
  const client = new plasmite.Client(path.dirname(poolPath));
  try {
    const pool = await client.openPool(poolPath);
    try {
      const legacy = version === "legacy";
      const reader = legacy
        ? pool.tail({ sinceSeq: 1n, tags: [tag], errorOnGap: true })
        : await pool.follow({ since: "oldest", tags: [tag] });
      for await (const message of reader) {
        const tags = legacy ? message.tags : [...message.meta.tags];
        console.log(JSON.stringify({ seq: Number(message.seq), meta: { tags }, data: message.data }));
      }
    } finally {
      pool.close();
    }
  } finally {
    client.close();
  }
}

run().catch(error => { console.error(error); process.exitCode = 1; });
