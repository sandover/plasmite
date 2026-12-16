/*
Purpose: Provide an HTTP RemoteClient for the Node binding.
Key Exports: RemoteClient, RemotePool.
Role: JavaScript client for Plasmite HTTP API 2.0.
Invariants: Uses the JSON streams defined in spec/v2.
Invariants: Base URL must be http(s) without a path.
Invariants: Readers expose async iteration and propagate terminal records.
*/

const { PlasmiteError } = require("./errors");
const { parseMessageJson, normalizeMessageSeq, exactUint64, timeText, parseTimeNs, parsePoolInfo } = require("./message");
const { feedBytes, snapshotTags, InputShapeError, validateSource } = require("./input");
const { messageReference } = require("./views");
const { ERROR_KIND_VALUES, mapDurability, mapErrorKind } = require("./mappings");
const { readStart, timeoutMillis } = require("./follow");
const DEFAULT_POOL_SIZE_BYTES = 4 * 1024 * 1024;
const MAX_FRAME_BYTES = 256 * 1024 * 1024;
const decoder = new TextDecoder("utf-8", { fatal: true });

function remoteError(payload, status) {
  const error = payload?.error ?? payload;
  return new PlasmiteError(error?.message || `Remote error ${status}`, {
    status,
    kind: mapErrorKind(error?.kind, ERROR_KIND_VALUES.Io),
    hint: error?.hint,
    path: error?.path,
    seq: error?.seq === undefined ? undefined : normalizeMessageSeq(error.seq),
    offset: error?.offset === undefined ? undefined : exactUint64(error.offset),
    missing: error?.missing === undefined ? undefined : normalizeMessageSeq(error.missing),
    nextSeq: error?.next_seq === undefined ? undefined : normalizeMessageSeq(error.next_seq),
  });
}

class RemoteClient {
  /**
   * Create a remote client bound to a base URL.
   * @param {string} baseUrl
   * @param {{token?: string}} [options]
   * @returns {RemoteClient}
   */
  constructor(baseUrl, options = {}) {
    this.baseUrl = normalizeBaseUrl(baseUrl);
    this.token = options.token || null;
  }

  /**
   * Set bearer token and return the same client.
   * @param {string} token
   * @returns {RemoteClient}
   */
  withToken(token) {
    this.token = token;
    return this;
  }

  /**
   * Create a pool on the remote server.
   * @param {string} pool
   * @param {number|bigint} sizeBytes
   * @returns {Promise<unknown>}
   */
  async createPool(pool, options = DEFAULT_POOL_SIZE_BYTES) {
    const { sizeBytes = DEFAULT_POOL_SIZE_BYTES, about, example } =
      options !== null && typeof options === "object" ? options : { sizeBytes: options };
    const payload = { pool, size_bytes: Number(sizeBytes), about, example };
    const url = buildUrl(this.baseUrl, ["pools"]);
    await this._requestJson("POST", url, payload, parsePoolInfo);
    return new RemotePool(this, pool);
  }

  /**
   * Open a remote pool handle.
   * @param {string} pool
   * @returns {Promise<RemotePool>}
   */
  async openPool(pool, { create = false, source, token } = {}) {
    try { validateSource(source); } catch (err) {
      throw remoteError({ kind: "Usage", message: err.message }, 400);
    }
    const client = token === undefined ? this : new RemoteClient(this.baseUrl.href, { token });
    const url = buildUrl(client.baseUrl, ["pools", pool]);
    await client._requestJson(create ? "PUT" : "GET", url, null, parsePoolInfo);
    return new RemotePool(client, pool, source);
  }

  /**
   * Fetch pool metadata.
   * @param {string} pool
   * @returns {Promise<unknown>}
   */
  async poolInfo(pool) {
    const url = buildUrl(this.baseUrl, ["pools", pool]);
    const data = await this._requestJson("GET", url, null, parsePoolInfo);
    return data.pool;
  }

  /**
   * List pools on the remote server.
   * @returns {Promise<unknown[]>}
   */
  async listPools() {
    const url = buildUrl(this.baseUrl, ["pools"]);
    const data = await this._requestJson("GET", url, null, parsePoolInfo);
    return data.pools;
  }

  /**
   * Delete a pool by name.
   * @param {string} pool
   * @returns {Promise<void>}
   */
  async deletePool(pool) {
    const url = buildUrl(this.baseUrl, ["pools", pool]);
    await this._requestJson("DELETE", url, null);
  }

  async _setPoolDescription(pool, { about, example } = {}) {
    const url = buildUrl(this.baseUrl, ["pools", pool, "description"]);
    await this._requestJson("PUT", url, { about, example }, parsePoolInfo);
  }

  async _requestJson(method, url, body, decode = text => parseMessageJson(text, "message")) {
    let payload;
    let contentType;
    if (body !== null) {
      contentType = "application/json";
      payload = JSON.stringify(body);
    }
    const response = await this._request(method, url, { body: payload, contentType });
    if (response.status === 204) {
      return null;
    }
    return decode(await response.text());
  }

  async _request(method, url, { body, contentType, accept = "application/json", signal } = {}) {
    assertSafeTransport(url, this.token);
    const headers = { Accept: accept };
    if (contentType) headers["Content-Type"] = contentType;
    if (this.token) {
      headers.Authorization = `Bearer ${this.token}`;
    }

    let response;
    try {
      response = await fetch(url.toString(), {
        method,
        headers,
        body,
        signal,
        redirect: "manual",
      });
    } catch (cause) {
      if (signal?.aborted) throw cause;
      const error = remoteError({ kind: "Io", message: cause?.message }, 0);
      error.cause = cause;
      throw error;
    }
    rejectRedirect(response);

    if (!response.ok) {
      if (response.status === 404 &&
          (url.pathname === "/pools" || url.pathname.startsWith("/pools/")) &&
          response.headers.get("plasmite-version") !== "2") {
        await response.body?.cancel().catch(() => {});
        throw remoteError({ kind: "Usage", message: "Server requires upgrade to Plasmite 2" }, 404);
      }
      throw await parseRemoteError(response);
    }

    return response;
  }

  async _requestStream(url, controller, accept = "application/json") {
    return this._request("GET", url, { accept, signal: controller.signal });
  }
}

class RemotePool {
  #source;
  /**
   * @param {RemoteClient} client
   * @param {string} pool
   * @returns {RemotePool}
   */
  constructor(client, pool, source) {
    this.client = client;
    this.pool = pool;
    this.#source = source;
  }

  /**
   * Return pool reference string.
   * @returns {string}
   */
  poolRef() {
    return this.pool;
  }

  info() {
    return this.client.poolInfo(this.pool);
  }

  setDescription(description) {
    return this.client._setPoolDescription(this.pool, description);
  }

  async feed(data, { tags, durability = "fast", format } = {}) {
    let bytes;
    try { bytes = feedBytes(data, format); } catch (err) {
      throw remoteError({ kind: "Usage", message: err.message }, 400);
    }
    if (bytes && bytes.length > MAX_FRAME_BYTES) throw new RangeError("request exceeds maximum frame size");
    const forwarded = messageReference(data);
    if (forwarded && tags !== undefined) {
      throw remoteError({ kind: "Usage", message: "cannot supply tags when forwarding a message" }, 400);
    }
    let policy;
    try { policy = mapDurability(durability); }
    catch (err) { throw remoteError({ kind: "Usage", message: err.message }, 400); }
    const url = buildUrl(this.client.baseUrl, ["pools", this.pool, "feed"]);
    let body;

    try {
      if (format === "json") {
        // Keep the original number tokens so the server can validate their range.
        const json = decoder.decode(bytes);
        const parsed = JSON.parse(json);
        if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
          throw new InputShapeError("feed requires an object");
        }
        body = JSON.stringify({ tags: snapshotTags(tags), durability: policy, source: this.#source }).slice(0, -1)
          + ',"data":' + json + '}';
      } else if (forwarded) {
        const { meta, data: payload } = data.toJSON();
        body = JSON.stringify({ data: payload, tags: meta.tags, source: meta.source, meta: { types: meta.types }, durability: policy });
      } else {
        const json = require("./portable").encodeFeed(data, tags, this.#source);
        body = json.slice(0, -1) + ',"durability":' + JSON.stringify(policy) + '}';
      }
    } catch (err) {
      if (format !== "json" && !(err instanceof InputShapeError)) throw err;
      throw remoteError({ kind: "Usage", message: err.message }, 400);
    }
    if (Buffer.byteLength(body) > MAX_FRAME_BYTES) throw new RangeError("request exceeds maximum frame size");
    const response = await this.client._request("POST", url, { body, contentType: "application/json" });
    const receipt = parseMessageJson(decoder.decode(await readBody(response)));
    return { seq: normalizeMessageSeq(receipt.seq), time: parseTimeNs(receipt.time) };
  }

  async feedMany(values, { tags, durability = "fast" } = {}) {
    if (!Array.isArray(values)) {
      throw remoteError({ kind: "Usage", message: "batch values must be an array" }, 400);
    }
    const backend = require("./portable");
    let messages, policy;
    try {
      const labels = snapshotTags(tags);
      policy = mapDurability(durability);
      messages = Array.from(values, value => {
        if (messageReference(value)) throw new InputShapeError("batch values must be data objects");
        return backend.encodeFeed(value, labels, this.#source);
      });
    } catch (error) {
      throw remoteError({ kind: "Usage", message: error.message }, 400);
    }
    if (messages.length === 0) return [];
    const url = buildUrl(this.client.baseUrl, ["pools", this.pool, "feed-many"]);
    const body = '{"messages":[' + messages.join(",") + '],"durability":' + JSON.stringify(policy) + '}';
    const response = await this.client._request("POST", url, { body, contentType: "application/json" });
    const result = JSON.parse(await response.text(), (key, value, context) =>
      key === "seq" && typeof value === "number" ? normalizeMessageSeq(context.source) : value);
    if (!Array.isArray(result?.receipts) || result.receipts.length !== messages.length) {
      throw remoteError({ kind: "Io", message: "batch response has the wrong number of receipts" }, 0);
    }
    return result.receipts.map(({ seq, time }) => ({ seq, time: parseTimeNs(time) }));
  }

  follow(options = {}) {
    return openV2Reader(this, true, options);
  }

  fetch(options = {}) {
    return openV2Reader(this, false, options);
  }

  async [Symbol.asyncDispose]() {}
}

async function openV2Reader(pool, live, options = {}) {
  const { since, last, after, tags, signal, ...extra } = options;
  if (Object.keys(extra).length) {
    throw remoteError({ kind: "Usage", message: "read options are since, after, last, tags and signal" }, 400);
  }
  let kind, value;
  try { [kind, value] = readStart(since, last, after); } catch (err) {
    throw remoteError({ kind: "Usage", message: err.message }, 400);
  }
  const route = live ? "follow" : "fetch";
  const base = buildUrl(pool.client.baseUrl, ["pools", pool.pool, route]);
  for (const tag of tags ?? []) base.searchParams.append("tag", tag);

  const initial = new URL(base);
  switch (kind) {
    case 1: initial.searchParams.set("since", "oldest"); break;
    case 2: initial.searchParams.set("since", value.toString()); break;
    case 3: initial.searchParams.set("since", timeText(value)); break;
    case 4: initial.searchParams.set("since", `${value}ns`); break;
    case 5: initial.searchParams.set("last", value.toString()); break;
    case 6: initial.searchParams.set("after", value.toString()); break;
  }
  const request = requestController(signal);
  const accept = "application/jsonl";
  const open = url => pool.client._requestStream(url, request.controller, accept);
  let response;
  try {
    response = await open(initial);
  } catch (err) {
    request.dispose();
    throw err;
  }

  const invalid = message => remoteError({ kind: "Io", message }, 0);
  const incarnation = response.headers.get("plasmite-incarnation");
  const read = async function* () {
    let lastMessage;
    let continuation;
    while (!request.controller.signal.aborted) {
      if (!response.body) throw invalid("read response has no body");
      let cutoff;
      for await (const record of responseRecords(response.body, invalid)) {
        if (record.type === "complete") {
          if (live) throw invalid("unexpected completion of live read");
          return;
        }
        if (record.type === "error") throw remoteError(record, response.status);
        if (record.type === "cutoff") {
          if (live || record.until === undefined) throw invalid("invalid stream cutoff");
          cutoff = record;
          break;
        }
        if (lastMessage !== undefined && record.seq <= lastMessage) throw invalid("read sequence did not advance");
        lastMessage = record.seq;
        yield record;
      }
      if (!cutoff) throw invalid("read response ended without a control record");
      const next = normalizeMessageSeq(cutoff.next_seq);
      const until = normalizeMessageSeq(cutoff.until);
      if (next === 0 || (lastMessage !== undefined && next <= lastMessage)
          || next > until
          || (continuation && (until !== continuation.until || next < continuation.next))) {
        throw invalid("invalid stream cutoff");
      }
      if (incarnation === null) throw invalid("missing pool identity on stream continuation");
      continuation = { next, until };
      const resumed = new URL(base);
      resumed.searchParams.set("since", next.toString());
      resumed.searchParams.set("until", until.toString());
      resumed.searchParams.set("incarnation", incarnation);
      response = await open(resumed);
      const current = response.headers.get("plasmite-incarnation");
      if (current === null) throw invalid("missing pool identity on stream continuation");
      if (current !== incarnation) {
        throw remoteError({ kind: "NotFound", message: "pool was replaced during the read" }, 404);
      }
    }
  };

  const iterator = read();
  let pending;
  // An idle stream can outlive many per-call deadlines. Attach handlers once
  // per iterator pull and keep only the current caller's wakeup.
  function startPull() {
    const item = {};
    function settle(outcome) {
      item.outcome = outcome;
      item.wake?.(outcome);
    }
    iterator.next().then(result => settle({ result }), error => settle({ error }));
    return item;
  }
  let reading = false;
  let failure;
  let shutdown;
  const finish = { done: true, value: undefined };
  const close = () => {
    if (shutdown) return shutdown;
    request.dispose();
    const cancelBody = response.body?.locked ? undefined : response.body?.cancel();
    shutdown = Promise.allSettled([cancelBody, iterator.return()]);
    return shutdown;
  };
  async function pull(wait) {
    if (failure) throw failure;
    if (shutdown || request.controller.signal.aborted) {
      await close();
      return finish;
    }
    if (wait !== undefined) {
      try { wait = timeoutMillis(wait); } catch (err) {
        throw remoteError({ kind: "Usage", message: err.message }, 400);
      }
    }
    const item = pending ??= startPull();
    let timer;
    try {
      const outcome = item.outcome ?? await new Promise(resolve => {
        item.wake = resolve;
        if (wait !== undefined) timer = setTimeout(resolve, wait, null);
      });
      if (outcome === null) return { done: false, value: undefined };
      pending = undefined;
      if ("error" in outcome) throw outcome.error;
      const { result } = outcome;
      if (result.done) await close();
      return result;
    } catch (err) {
      const aborted = request.controller.signal.aborted;
      await close();
      if (aborted) return finish;
      if (err instanceof PlasmiteError) throw err;
      throw invalid(err.message);
    } finally {
      item.wake = undefined;
      clearTimeout(timer);
    }
  }
  async function readLocked(action) {
    if (reading) throw remoteError({ kind: "Busy", message: "stream already has an active reader" }, 0);
    reading = true;
    try { return await action(); }
    finally { reading = false; }
  }
  return {
    next() { return readLocked(() => pull()); },
    async read({ timeoutMs } = {}) {
      return readLocked(async () => (await pull(timeoutMs)).value ?? null);
    },
    async readMany({ max, timeoutMs } = {}) {
      if (!Number.isInteger(max) || max < 1 || max > 0xffffffff) {
        throw remoteError({ kind: "Usage", message: "batch size must be a positive 32-bit integer" }, 0);
      }
      return readLocked(async () => {
        const messages = [];
        while (messages.length < max) {
          try {
            const { done, value } = await pull(messages.length === 0 ? timeoutMs : 0);
            if (value === undefined) return messages.length || done ? messages : null;
            messages.push(value);
          } catch (error) {
            if (messages.length === 0) throw error;
            failure = error;
            break;
          }
        }
        return messages;
      });
    },
    close() { void close(); },
    async return() { await close(); return finish; },
    async [Symbol.asyncDispose]() { await close(); },
    [Symbol.asyncIterator]() { return this; },
  };
}

async function* responseRecords(body, invalid) {
  const input = body.getReader();
  let parts = [];
  let length = 0;
  const { decodeJsonMessage } = require("./portable");
  try {
    for (;;) {
      const { done, value } = await input.read();
      if (done) {
        if (length) throw invalid("truncated JSON stream record");
        return;
      }
      const chunk = Buffer.from(value.buffer, value.byteOffset, value.byteLength);
      let offset = 0;
      while (offset < chunk.length) {
        const end = chunk.indexOf(0x0a, offset);
        const part = chunk.subarray(offset, end < 0 ? chunk.length : end);
        length += part.length;
        if (length > MAX_FRAME_BYTES) throw invalid("JSON stream record exceeds maximum size");
        if (end < 0) {
          parts.push(part);
          break;
        }
        const line = parts.length ? Buffer.concat([...parts, part], length) : part;
        parts = [];
        length = 0;
        offset = end + 1;
        const message = decodeJsonMessage(line);
        yield message ?? parseMessageJson(decoder.decode(line));
      }
    }
  } finally {
    await input.cancel().catch(() => {});
    input.releaseLock();
  }
}

function requestController(signal) {
  const controller = new AbortController();
  const abort = () => controller.abort(signal.reason);
  signal?.addEventListener("abort", abort, { once: true });
  if (signal?.aborted) abort();
  return { controller, dispose() { signal?.removeEventListener("abort", abort); controller.abort(); } };
}

async function readBody(response) {
  const declared = response.headers.get("content-length");
  if (declared !== null && Number(declared) > MAX_FRAME_BYTES) {
    await response.body?.cancel();
    throw new Error("response exceeds maximum frame size");
  }
  if (!response.body) return Buffer.alloc(0);
  const reader = response.body.getReader();
  let output = Buffer.alloc(0);
  let borrowed = true;
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value.byteLength === 0) continue;
      const next = size + value.byteLength;
      if (next > MAX_FRAME_BYTES) throw new Error("response exceeds maximum frame size");
      const chunk = Buffer.from(value.buffer, value.byteOffset, value.byteLength);
      if (size === 0) {
        output = chunk;
      } else {
        if (borrowed || next > output.length) {
          const capacity = Math.min(MAX_FRAME_BYTES, Math.max(next, Number(declared) || 0, size * 2));
          const grown = Buffer.allocUnsafe(capacity);
          output.copy(grown, 0, 0, size);
          output = grown;
          borrowed = false;
        }
        chunk.copy(output, size);
      }
      size = next;
    }
    return output.subarray(0, size);
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

function normalizeBaseUrl(raw) {
  const url = new URL(raw);
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    throw new Error("remote base URL must use http or https");
  }
  if (url.pathname && url.pathname !== "/") {
    throw new Error("remote base URL must not include a path");
  }
  url.pathname = "/";
  url.search = "";
  url.hash = "";
  return url;
}

function assertSafeTransport(rawUrl, token) {
  if (!token) return;

  const url = new URL(rawUrl.toString());
  if (url.protocol === "http:" && !isLoopbackHost(url.hostname)) {
    throw new Error("remote bearer tokens require HTTPS outside loopback");
  }
}

function isLoopbackHost(hostname) {
  const host = hostname.toLowerCase();
  return host === "localhost" || host === "[::1]" || /^127(?:\.\d{1,3}){3}$/.test(host);
}

function rejectRedirect(response) {
  if ([301, 302, 303, 307, 308].includes(response.status)) {
    throw new Error(`remote server redirected the request (HTTP ${response.status}); redirects are not followed`);
  }
}

function buildUrl(baseUrl, segments) {
  const url = new URL(baseUrl.toString());
  url.pathname = `/${segments.map((segment) => encodeURIComponent(segment)).join("/")}`;
  return url;
}

async function parseRemoteError(response) {
  let payload = null;
  try {
    payload = parseMessageJson(await response.text(), "error");
  } catch (err) {
    if (!(err instanceof SyntaxError)) throw err;
  }
  return remoteError(payload, response.status);
}

module.exports = {
  DEFAULT_POOL_SIZE_BYTES,
  RemoteClient,
  RemotePool,
  remoteError,
};
