/*
Purpose: Exercise the Node cookbook snippet path in smoke automation.
Key Exports: main (script entrypoint).
Role: Validate create-on-open, the feed result, and missing-pool errors.
Invariants: Runs against local pool directories only; no network usage.
Invariants: Produces deterministic JSON output for shell assertions.
Notes: Designed for scripts/cookbook_smoke.sh integration.
*/

const fs = require("node:fs/promises");
const { Client, ErrorKind, PlasmiteError } = require("./index");

async function main() {
  if (process.argv.length !== 3) {
    throw new Error("usage: cookbook_smoke_fixture.js <pool-dir>");
  }
  const poolDir = process.argv[2];
  await fs.mkdir(poolDir);

  const client = new Client(poolDir);
  let pool = null;
  try {
    pool = await client.openPool("cookbook-smoke", { create: true });
    const receipt = await pool.feed({ task: "resize", id: 1 }, { tags: ["cookbook"] });
    await using reader = await pool.fetch({ since: receipt.seq });
    const msg = await reader.read();
    if (msg.seq < 1) {
      throw new Error("expected positive seq");
    }
    if (!Array.isArray(msg.meta.tags) || msg.meta.tags.length !== 1 || msg.meta.tags[0] !== "cookbook") {
      throw new Error(`unexpected tags: ${JSON.stringify(msg.meta.tags)}`);
    }
    if (!msg.data || msg.data.task !== "resize") {
      throw new Error(`unexpected data: ${JSON.stringify(msg.data)}`);
    }

    try {
      await client.openPool("missing-cookbook-smoke-pool");
      throw new Error("expected not-found error");
    } catch (err) {
      if (!(err instanceof PlasmiteError) || err.kind !== ErrorKind.NotFound) {
        throw err;
      }
    }

    process.stdout.write(
      `${JSON.stringify({ seq: Number(msg.seq), tags: msg.meta.tags, data: msg.data })}\n`,
    );
  } finally {
    if (pool) {
      pool.close();
    }
    client.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
