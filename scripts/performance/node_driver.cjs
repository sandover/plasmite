/* A local live-load participant using the public Node binding. */
"use strict";

const { once, on } = require("node:events");
const fs = require("node:fs");
const { dirname } = require("node:path");
const { performance } = require("node:perf_hooks");
const { createInterface } = require("node:readline");
const { isMainThread, parentPort, Worker } = require("node:worker_threads");

const epochNs = performance.timeOrigin * 1e6;
const now = () => Math.round(epochNs + performance.now() * 1e6);
const queueDepth = 1024;

function fixture(name) {
  switch (name) {
    case "small-json":
      return {
        payload: id => ({ device: "roof", id, reading: 21 }),
        matches: (data, count) => count === 3 && data.device === "roof" && data.reading === 21,
      };
    case "agent-diff": {
      const diff = fs.readFileSync(process.env.PLASMITE_BENCH_DIFF, "utf8");
      const path = "service/checks.py";
      return {
        payload: id => ({ id, path, diff }),
        matches: (data, count) => count === 3 && data.path === path && data.diff === diff,
      };
    }
    case "small-binary":
    case "image":
    case "small-native-bytes":
    case "image-native-bytes": {
      const bytes = fs.readFileSync(process.env.PLASMITE_BENCH_BYTES);
      if (name.endsWith("-native-bytes")) {
        return {
          payload: id => ({ id, bytes }),
          matches: (data, count) =>
            count === 2 && data.bytes instanceof Uint8Array && bytes.equals(data.bytes),
        };
      }
      const encoded = bytes.toString("base64");
      return {
        payload: id => ({ id, encoding: "base64", bytes: encoded }),
        matches: (data, count) => count === 3 && data.encoding === "base64" && data.bytes === encoded,
      };
    }
    default:
      throw new Error(`unknown benchmark fixture: ${name}`);
  }
}

function dispatch({ clock, first, stride, rate, seconds, counter }) {
  const pending = new Int32Array(counter);
  const scheduled = [];
  for (let id = first; id < rate * seconds; id += stride) {
    const due = clock + Math.floor(id * 1e9 / rate);
    let delay;
    while ((delay = due - now()) > 0) {
      if (delay > 60_000) Atomics.wait(pending, 1, 0, (delay - 50_000) / 1e6);
    }
    const queued = now();
    const admitted = Atomics.load(pending, 0) < queueDepth;
    if (admitted) {
      Atomics.add(pending, 0, 1);
      parentPort.postMessage(id);
    }
    scheduled.push([id, due, queued, admitted]);
  }
  parentPort.postMessage(scheduled);
}

async function writeResults(feed, ready, [firstArg, strideArg, rateArg, secondsArg], payload) {
  const [first, stride, rate, seconds] = [firstArg, strideArg, rateArg, secondsArg].map(Number);
  const counter = new SharedArrayBuffer(2 * Int32Array.BYTES_PER_ELEMENT);
  const pending = new Int32Array(counter);
  const scheduler = new Worker(__filename);
  const written = [];
  try {
    await once(scheduler, "message");
    const input = createInterface({ input: process.stdin });
    fs.writeFileSync(ready, "");
    const [epoch] = await once(input, "line");
    input.close();

    const messages = on(scheduler, "message", { close: ["exit"] });
    scheduler.postMessage({ clock: Number(epoch), first, stride, rate, seconds, counter });
    for await (const [entry] of messages) {
      if (Array.isArray(entry)) return { scheduled: entry, written };
      Atomics.sub(pending, 0, 1);
      const began = now();
      const result = await feed(payload(entry));
      written.push([entry, Number(result.seq), began, now()]);
    }
    throw new Error("benchmark scheduler exited before sending its trace");
  } finally {
    await scheduler.terminate();
  }
}

function verify(data, matches) {
  const keys = Object.keys(data);
  if (keys.length === 1 && data.end === true) return false;
  if (!Number.isSafeInteger(data.id) || data.id < 0 || !matches(data, keys.length)) {
    throw new Error("unexpected benchmark payload");
  }
  return true;
}

async function readResults(pool, legacy, parseMessage, ready, matches) {
  const reader = legacy ? pool.openStream(1n, null, null, true) : await pool.follow();
  const verified = [];
  fs.writeFileSync(ready, "");
  try {
    while (true) {
      let message;
      try {
        if (legacy) {
          const bytes = reader.nextJson();
          message = bytes && parseMessage(bytes);
        } else {
          const item = await reader.next();
          message = item.value;
        }
      } catch (error) {
        return { verified, error: String(error) };
      }

      if (!message) return { verified, error: "reader ended before sentinel" };
      const data = message.data;
      if (legacy && data.id === Number.MAX_SAFE_INTEGER && Object.keys(data).length === 3 &&
          data.device === "roof" && data.reading === 21) {
        continue;
      }
      if (!verify(data, matches)) return { verified, error: "" };
      verified.push([data.id, Number(message.seq), now()]);
    }
  } finally {
    reader.close();
  }
}

async function main() {
  const binding = require(process.env.PLASMITE_NODE_BINDING);
  const [role, path, ready, output, ...args] = process.argv.slice(2);
  if (role === "--version") {
    console.log(`Node ${process.version} (V8 ${process.versions.v8})`);
    return;
  }
  const legacy = typeof binding.openPool !== "function";
  const client = legacy ? new binding.Client(dirname(path)) : null;
  let pool;
  try {
    pool = legacy ? client.openPool(path) : await binding.openPool(path);
    const durability = args[4] === "flush" ? binding.Durability.Flush : binding.Durability.Fast;
    const feed = legacy
      ? value => pool.append(value, undefined, durability)
      : value => pool.feed(value, { durability });
    if (role === "finish") {
      await feed({ end: true });
      return;
    }
    const { payload, matches } = fixture(process.env.PLASMITE_BENCH_FIXTURE ?? "small-json");
    const result = role === "write"
      ? await writeResults(feed, ready, args, payload)
      : await readResults(pool, legacy, binding.parseMessage, ready, matches);
    fs.writeFileSync(output, JSON.stringify(result));
  } finally {
    pool?.close();
    client?.close();
  }
}

if (isMainThread) {
  main().catch(error => {
    console.error(error);
    process.exitCode = 1;
  });
} else {
  parentPort.once("message", dispatch);
  parentPort.postMessage("ready");
}
