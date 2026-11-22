const assert = require("node:assert/strict");
const fs = require("node:fs");
const {Client} = require("../../../bindings/node");
const [directory, payload, count] = process.argv.slice(2);
const input = fs.readFileSync(payload);
(async () => {
    const client = new Client(directory);
    const writer = await client.openPool("events");
    const pool = await client.openPool("events");
    const reader = await pool.follow();
    const start = process.hrtime.bigint();
    for (let seq = 1n; seq <= BigInt(count); seq++) {
        const written = await writer.feed(input, {format: "json"});
        const {value: message} = await reader.next();
        assert(written.seq === seq && message.seq === seq && message.field("value") === 21);
    }
    console.log(String(process.hrtime.bigint() - start));
    reader.close();
    pool.close();
    writer.close();
    client.close();
})().catch(error => { console.error(error); process.exitCode = 1; });
