const unsupportedNode = require("./node-version");
if (unsupportedNode) throw new Error(unsupportedNode);

const { at, readStart, timeoutMillis } = require("./follow");
/*
Purpose: JavaScript entry point for the Plasmite Node binding.
Key Exports: Client, Pool, Message, Durability, ErrorKind.
Role: Thin wrapper around the native N-API addon.
Invariants: Exports align with native symbols and 2.0 API semantics.
Notes: Requires libplasmite to be discoverable at runtime.
*/

const { RemoteClient } = require("./remote");
const { PlasmiteError } = require("./errors");
const { parsePoolInfo, normalizeMessageSeq } = require("./message");
const { ERROR_KIND_VALUES, mapErrorKind, mapDurability } = require("./mappings");

const { Message, createNativeMessage, messageReference, valueReference } = require("./views");
const { snapshotTags, configureNativeInput, nativeOwner, captureNativeInput, feedBytes, InputShapeError, validateSource } = require("./input");

const path = require("node:path");
const os = require("node:os");
const { setImmediate: yieldToEventLoop } = require("node:timers/promises");

const PLATFORM_DIRS = Object.freeze({
  linux: Object.freeze({ x64: "linux-x64", arm64: "linux-arm64" }),
  darwin: Object.freeze({ x64: "darwin-x64", arm64: "darwin-arm64" }),
  win32: Object.freeze({ x64: "win32-x64", arm64: "win32-arm64" }),
});

function resolvePlatformDir() {
  const byArch = PLATFORM_DIRS[process.platform];
  if (!byArch) {
    return null;
  }
  return byArch[process.arch] ?? null;
}

function resolveNativeAddonPath() {
  const platformDir = resolvePlatformDir();
  if (!platformDir) {
    return null;
  }
  return path.join(__dirname, "native", platformDir, "index.node");
}

function defaultPoolDir() {
  let home;
  try {
    if (process.platform !== "win32" && process.env.HOME && path.isAbsolute(process.env.HOME)) {
      home = process.env.HOME;
    } else if (process.platform === "win32") {
      home = process.env.USERPROFILE;
      if (!home || !path.isAbsolute(home)) home = os.userInfo().homedir;
    } else {
      home = os.userInfo().homedir;
    }
  } catch (cause) {
    throw new Error("cannot determine the user home directory; supply an explicit pool directory", { cause });
  }
  if (!home || !path.isAbsolute(home)) {
    throw new Error("cannot determine the user home directory; supply an explicit pool directory");
  }
  return path.join(home, ".plasmite", "pools");
}

// An unavailable default must not prevent remote-only or explicit-directory use.
let DEFAULT_POOL_DIR;
try { DEFAULT_POOL_DIR = defaultPoolDir(); } catch {}
const DEFAULT_POOL_SIZE_BYTES = 1024 * 1024;
const UINT64_MAX = (1n << 64n) - 1n;
let native = null;
let nativeLoadError = null;
let nativeAddonPath = null;

try {
  nativeAddonPath = resolveNativeAddonPath();
  if (nativeAddonPath) {
    native = require(nativeAddonPath);
  } else {
    nativeLoadError = new Error(`unsupported platform: ${process.platform}-${process.arch}`);
  }
} catch (err) {
  nativeLoadError = err;
}
configureNativeInput(native?.nativeViewFromBytes, native?.NativeView);

// Give shared metadata its own tiny snapshot so retaining it never pins a user's payload.
let emptyMetadata;
function defaultMetadata() {
  return emptyMetadata ??= createNativeMessage(
    native.nativeViewFromBytes(Buffer.from('{"meta":{"tags":[]},"data":{}}')),
  ).meta;
}

function ownedMessage(owner) {
  return createNativeMessage(owner, defaultMetadata);
}

const Durability = native ? native.Durability : Object.freeze({ Fast: 0, Flush: 1 });
const ErrorKind = native ? native.ErrorKind : ERROR_KIND_VALUES;

function makeNativeUnavailableError() {
  const reason = nativeLoadError instanceof Error ? nativeLoadError.message : "unknown load error";
  return new Error(
    `plasmite native addon is unavailable for ${process.platform}-${process.arch} (${reason}). ` +
      `expected addon path: ${nativeAddonPath ?? "unsupported platform"}. ` +
      "RemoteClient remains supported without native artifacts.",
  );
}

function parseNativeError(err) {
  if (!(err instanceof Error) || !Object.hasOwn(err, "kind")) {
    return null;
  }
  return new PlasmiteError(err.message, {
    kind: mapErrorKind(err.kind, ErrorKind.Io),
    path: err.path,
    seq: err.seq === undefined ? undefined : normalizeMessageSeq(err.seq),
    offset: err.offset,
    missing: err.missing === undefined ? undefined : normalizeMessageSeq(err.missing),
    nextSeq: err.nextSeq === undefined ? undefined : normalizeMessageSeq(err.nextSeq),
  }, err);
}

function wrapNativeError(err) {
  return parseNativeError(err) ?? err;
}

class Client {
  /**
   * Create a local client bound to a pool directory.
   * @param {string} [poolDir]
   * @returns {Client}
   */
  constructor(poolDir = defaultPoolDir()) {
    if (!native) {
      throw makeNativeUnavailableError();
    }
    this._inner = new native.Client(poolDir);
  }

  /**
   * Create a new pool.
   * @param {string} poolRef
   * @param {number|bigint|object} [options]
   * @returns {Pool}
   */
  createPool(poolRef, options = DEFAULT_POOL_SIZE_BYTES) {
    const { sizeBytes = DEFAULT_POOL_SIZE_BYTES, about, example } =
      options !== null && typeof options === "object" ? options : { sizeBytes: options };
    let size;
    try { size = normalizeUint64(sizeBytes, "sizeBytes"); }
    catch (err) { throw usageError(err.message); }
    try {
      const description = about === undefined && example === undefined ? undefined
        : Buffer.from(JSON.stringify({ about, example }));
      return new Pool(this._inner.createPool(poolRef, size, description));
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  /**
   * Open an existing pool.
   * @param {string} poolRef
   * @returns {Pool}
   */
  async openPool(poolRef, options) {
    return openRemotePool(poolRef, options) ?? this._openNative(poolRef, options);
  }

  async _openNative(poolRef, { create = false, source } = {}) {
    try { validateSource(source); }
    catch (err) { throw usageError(err.message); }
    try {
      return new Pool(await this._inner.openPool(poolRef, create, source));
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  listPools() {
    try {
      return parsePoolInfo(this._inner.listPoolsJson());
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  deletePool(poolRef) {
    try {
      this._inner.deletePool(poolRef);
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  /**
   * Close the client handle.
   * @returns {void}
   */
  close() {
    this._inner.close();
  }

  [Symbol.dispose]() {
    this.close();
  }
}

class Pool {
  /**
   * @param {object} inner
   * @returns {Pool}
   */
  constructor(inner) {
    if (!native) {
      throw makeNativeUnavailableError();
    }
    this._inner = inner;
    this._inlineFeeds = 0;
  }

  // Keep the historical controls available to the boundary benchmarks.
  async _feedJsonReceipt(payload, { tags = [], durability = Durability.Fast } = {}) {
    try {
      return await this._inner.feedJsonReceipt(payload, tags, durability);
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  /**
   * Get raw message bytes by sequence.
   * @param {number|bigint} seq
   * @returns {Buffer}
   */
  _getJson(seq) {
    try {
      const stream = this._inner.openRead(true, 2, normalizeUint64(seq, "seq"), [], false);
      try { return stream.nextJson() ?? missingMessage(seq); } finally { stream.close(); }
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  async feed(data, options) {
    const pending = this._appendOwner(data, options, true);
    // Capture the caller's data and tags before giving timers and I/O a turn.
    const yieldTurn = this._inlineFeeds === 64;
    if (yieldTurn) this._inlineFeeds = 0;
    const receipt = await pending;
    if (yieldTurn) await yieldToEventLoop();
    return { seq: normalizeMessageSeq(receipt.seq), time: receipt.time };
  }

  async feedMany(values, { tags, durability = Durability.Fast } = {}) {
    if (!Array.isArray(values)) throw usageError("batch values must be an array");
    const labels = snapshotTags(tags);
    const policy = nativeDurability(durability);
    let target;
    try { target = this._inner.prepareAppend(policy, true, true); }
    catch (error) { throw wrapNativeError(error); }
    try {
      for (const value of values) {
        if (messageReference(value)) throw usageError("batch values must be data objects");
        captureNativeInput(target, value, labels);
      }
      const receipts = await target.commitBatch();
      return receipts.map(({ seq, time }) => ({ seq: normalizeMessageSeq(seq), time }));
    } catch (error) {
      throw error instanceof InputShapeError ? usageError(error.message) : wrapNativeError(error);
    } finally {
      target.discard();
    }
  }

  async _appendOwner(data, { tags, durability = Durability.Fast, format } = {}, receiptOnly = false) {
    const bytes = checkedFeedBytes(data, format);
    const message = messageReference(data);
    if (message && tags !== undefined) {
      throw usageError("cannot supply tags when forwarding a message");
    }
    let target;
    try { target = this._inner.prepareAppend(nativeDurability(durability), receiptOnly); }
    catch (error) { throw wrapNativeError(error); }
    // Keep the target alive when input hooks close the Pool.
    let pending;
    try {
      if (message) pending = target.forward(nativeOwner(message.backend));
      else if (format === "json") pending = target.json(bytes, snapshotTags(tags));
      else {
        const labels = snapshotTags(tags);
        const ref = valueReference(data);
        if (ref) pending = target.copy(nativeOwner(ref.backend), ref.node, labels);
        else pending = captureNativeInput(target, data, labels);
      }
    } catch (error) {
      target.discard();
      throw error instanceof InputShapeError ? usageError(error.message) : error;
    }
    if (receiptOnly) {
      this._inlineFeeds = pending.seq === undefined ? 0 : this._inlineFeeds + 1;
    }
    try { return await pending; }
    catch (error) { throw wrapNativeError(error); }
  }

  /** Acquire an immutable snapshot by sequence. */
  async _getView(seq) {
    try {
      const owner = await this._inner.getView(normalizeUint64(seq, "seq"));
      return ownedMessage(owner);
    } catch (err) { throw wrapNativeError(err); }
  }

  follow(options = {}) {
    return this._read(false, options);
  }

  fetch(options = {}) {
    return this._read(true, options);
  }

  async _read(finite, options = {}) {
    const { since, last, after, tags, signal, ...extra } = options;
    if (Object.keys(extra).length) throw usageError("read options are since, after, last, tags and signal");
    let start;
    try { start = readStart(since, last, after); } catch (err) { throw usageError(err.message); }
    const [kind, value] = start;
    if (signal?.aborted) throw abortError(signal);
    try {
      const labels = normalizeTagFilter(tags);
      const opening = this._inner.openRead(finite, kind, value, labels, true);
      const stream = opening instanceof Promise ? await opening : opening;
      if (signal?.aborted) {
        stream.close();
        throw abortError(signal);
      }
      return new Reader(stream, signal, finite && labels.length === 0);
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  info() {
    try {
      return parsePoolInfo(this._inner.infoJson());
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  setDescription({ about, example } = {}) {
    try {
      this._inner.setDescription(Buffer.from(JSON.stringify({ about, example })));
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  async _feedJson(payload, { tags = [], durability = Durability.Fast } = {}) {
    try {
      return await this._inner.feedJson(payload, tags, durability);
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  /**
   * Close the pool handle.
   * @returns {void}
   */
  close() {
    this._inner.close();
  }

  async [Symbol.asyncDispose]() {
    this.close();
  }
}

function missingMessage(seq) {
  throw new PlasmiteError("message not found", { kind: ErrorKind.NotFound, seq: BigInt(seq) });
}

function checkedFeedBytes(value, format) {
  try { return feedBytes(value, format); }
  catch (error) { throw usageError(error.message); }
}

function nativeDurability(durability) {
  try { return mapDurability(durability) === "fast" ? Durability.Fast : Durability.Flush; }
  catch (error) { throw usageError(error.message); }
}

function usageError(message) {
  return new PlasmiteError(message, { kind: ErrorKind.Usage });
}

class Reader {
  constructor(stream, signal, takeReadyBatch) {
    this._stream = stream;
    this._signal = signal;
    this._reading = false;
    this._inlineReads = 0;
    this._takeReadyBatch = takeReadyBatch;
    this._ready = undefined;
    this._abort = () => this.close();
    if (signal?.aborted) this.close();
    else signal?.addEventListener("abort", this._abort, { once: true });
  }

  next() {
    return this._next();
  }

  async read({ timeoutMs } = {}) {
    return (await this._next(timeoutMs)).value ?? null;
  }

  async readMany({ max, timeoutMs } = {}) {
    if (!Number.isInteger(max) || max < 1 || max > 0xffffffff) {
      throw usageError("batch size must be a positive 32-bit integer");
    }
    const { done, value } = await this._next(timeoutMs, max === 1 ? undefined : max);
    if (done) return [];
    if (value === undefined) return null;
    return max === 1 ? [value] : value;
  }

  async _next(timeoutMs, count) {
    const stream = this._stream;
    if (!stream) return { done: true, value: undefined };
    let waitMs;
    if (timeoutMs !== undefined) {
      try { waitMs = timeoutMillis(timeoutMs); } catch (err) { throw usageError(err.message); }
    }
    if (this._reading) {
      throw new PlasmiteError("stream already has an active reader", { kind: ErrorKind.Busy });
    }
    this._reading = true;
    try {
      const wait = timeoutMs === undefined ? UINT64_MAX : BigInt(waitMs);
      // Awaiting ready values only drains microtasks. Give timers and I/O a
      // turn during a long replay, before taking another record.
      if (this._inlineReads === 64) {
        this._inlineReads = 0;
        await yieldToEventLoop();
      }
      while (this._stream) {
        const ready = this._ready;
        if (ready?.length) {
          this._inlineReads++;
          // Keep the same cancellation point as the native ready read.
          await undefined;
          if (!this._stream) break;
          const value = count === undefined
            ? ownedMessage(ready.pop())
            : ready.splice(-count).reverse().map(ownedMessage);
          return { done: false, value };
        }
        const pending = count === undefined
          ? stream.nextJsonWait(wait, this._takeReadyBatch)
          : stream.nextManyWait(wait, count);
        this._inlineReads = pending.status === 1 ? this._inlineReads + 1 : 0;
        const result = await pending;
        if (!this._stream || result.status === 2 || result.status === 3) break;
        if (result.status === 1) {
          if (count === undefined && result.views) {
            this._ready = result.views.reverse();
            return { done: false, value: ownedMessage(this._ready.pop()) };
          }
          const value = count === undefined
            ? ownedMessage(result.view)
            : (result.views ?? [result.view]).map(ownedMessage);
          return { done: false, value };
        }
        if (timeoutMs !== undefined) return { done: false, value: undefined };
      }
    } catch (err) {
      this.close();
      throw wrapNativeError(err);
    } finally {
      this._reading = false;
    }
    return this.return();
  }

  close() {
    this._signal?.removeEventListener("abort", this._abort);
    const stream = this._stream;
    this._stream = null;
    this._ready = undefined;
    stream?.close();
  }

  async return() {
    this.close();
    return { done: true, value: undefined };
  }

  async [Symbol.asyncDispose]() {
    this.close();
  }

  [Symbol.asyncIterator]() {
    return this;
  }
}

function normalizeTagFilter(tags) {
  if (tags === undefined || tags === null) {
    return [];
  }
  return Array.isArray(tags) ? tags : [tags];
}

class UdpClient {
  constructor(endpoint) {
    if (!native) {
      throw makeNativeUnavailableError();
    }
    if (typeof endpoint !== "string" || !endpoint) {
      throw new TypeError("endpoint is required");
    }
    try {
      this._inner = new native.UdpClient(endpoint);
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  openPool(poolName, { source } = {}) {
    try { validateSource(source); }
    catch (err) { throw usageError(err.message); }
    try {
      return new UdpPool(this._inner.openPool(poolName, source));
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  close() {
    this._inner.close();
  }

  [Symbol.dispose]() {
    this.close();
  }
}

class UdpPool {
  constructor(inner) {
    this._inner = inner;
  }

  async feed(value, { tags, durability = Durability.Fast, format } = {}) {
    const bytes = checkedFeedBytes(value, format);
    const forwarded = messageReference(value);
    if (forwarded && tags !== undefined) {
      throw usageError("cannot supply tags when forwarding a message");
    }
    if (nativeDurability(durability) !== Durability.Fast) throw usageError("UDP feed only supports fast durability");
    try {
      if (format === "json") this._inner.feedJson(bytes, snapshotTags(tags), Durability.Fast);
      else {
        const owner = forwarded ? nativeOwner(forwarded.backend)
          : native.nativeViewFromBytes(require("./portable").encodeMessage(value, tags));
        this._inner.feedView(owner, !forwarded);
      }
    } catch (err) {
      throw err instanceof InputShapeError ? usageError(err.message) : wrapNativeError(err);
    }
    return null;
  }

  follow(options = {}) { return this._read(options, true); }

  fetch(options = {}) { return this._read(options, false); }

  async _read(options, live) {
    const { since, last, after, tags, signal, ...extra } = options;
    if (Object.keys(extra).length) throw usageError("read options are since, after, last, tags and signal");
    let start;
    try { start = readStart(since, last, after); } catch (err) { throw usageError(err.message); }
    const [kind, value] = start;
    if (signal?.aborted) throw abortError(signal);
    try {
      const reader = new UdpFollow(await this._inner.follow(kind, value, live,
        normalizeTagFilter(tags)), signal);
      if (signal?.aborted) {
        reader.close();
        throw abortError(signal);
      }
      return reader;
    } catch (err) {
      throw wrapNativeError(err);
    }
  }

  close() {
    this._inner.close();
  }

  async [Symbol.asyncDispose]() {
    this.close();
  }
}

class UdpFollow {
  constructor(inner, signal) {
    this._inner = inner;
    this._signal = signal;
    this._closed = false;
    this._abort = () => this.close();
    if (signal?.aborted) this.close();
    else signal?.addEventListener("abort", this._abort, { once: true });
  }

  async nextEvent(timeoutMs, options) {
    if (timeoutMs === undefined) return this._nextEvent(UINT64_MAX, options);
    if (typeof timeoutMs !== "number" || timeoutMs < 0 || !Number.isSafeInteger(Math.ceil(timeoutMs))) {
      throw usageError("timeout must be a non-negative duration in milliseconds");
    }
    return this._nextEvent(BigInt(Math.ceil(timeoutMs)), options);
  }

  async _nextEvent(timeout, { signal = this._signal } = {}) {
    if (signal?.aborted) throw abortError(signal);
    if (this._closed || this.finished) return null;
    const abort = () => this._inner.interruptRead();
    signal?.addEventListener("abort", abort, { once: true });
    try {
      const result = await this._inner.nextEventWait(timeout);
      if (signal?.aborted && result.status !== 1) throw abortError(signal);
      if (result.status !== 1) return null;
      if (result.view) {
        const message = ownedMessage(result.view);
        return Object.freeze({ kind: "frame", seq: message.seq, time: message.time, message });
      }
      return decorateUdpEvent(result.event);
    } catch (err) {
      if (err?.name === "AbortError") throw err;
      throw wrapNativeError(err);
    } finally {
      signal?.removeEventListener("abort", abort);
    }
  }

  get finished() {
    return this._closed || this._inner.isFinished;
  }

  next() {
    return this._next();
  }

  async read({ timeoutMs } = {}) {
    return (await this._next(timeoutMs)).value ?? null;
  }

  async _next(timeoutMs) {
    let waitMs;
    try { waitMs = timeoutMs === undefined ? undefined : timeoutMillis(timeoutMs); }
    catch (err) { throw usageError(err.message); }
    const deadline = waitMs === undefined ? undefined : performance.now() + waitMs;
    for (;;) {
      const timeout = deadline === undefined ? UINT64_MAX
        : BigInt(Math.max(0, Math.ceil(deadline - performance.now())));
      const event = await this._nextEvent(timeout);
      if (event?.kind === "frame") return { done: false, value: event.message };
      if (event?.kind === "skip" && event.reason === "retention") {
        throw new PlasmiteError("requested messages are no longer retained",
          { kind: ErrorKind.RetentionGap, missing: event.first, nextSeq: normalizeMessageSeq(BigInt(event.last) + 1n) });
      }
      if (this.finished || event === null) return { done: this.finished, value: undefined };
    }
  }

  events({ signal = this._signal } = {}) {
    const follow = this;
    let started = false;
    const iteratorSignal = signal === this._signal ? undefined : signal;
    const close = () => follow.close();
    async function* read() {
      started = true;
      iteratorSignal?.addEventListener("abort", close, { once: true });
      try {
        while (true) {
          const event = await follow.nextEvent(undefined, { signal });
          if (follow._closed) return;
          if (event) { yield event; continue; }
          if (follow.finished) return;
          await new Promise((resolve) => setImmediate(resolve));
        }
      } finally {
        iteratorSignal?.removeEventListener("abort", close);
        close();
      }
    }
    return cancelOnReturn(read(), () => { if (started) close(); });
  }

  [Symbol.asyncIterator]() { return this; }

  async return() {
    this.close();
    return { done: true, value: undefined };
  }

  cancel() {
    this.close();
  }

  close() {
    if (!this._closed) {
      this._closed = true;
      this._signal?.removeEventListener("abort", this._abort);
      this._inner.close();
    }
  }

  async [Symbol.asyncDispose]() {
    this.close();
  }
}

// Async generators queue return/throw behind a pending next(). Close the
// native read first so explicit iterator cleanup works on an idle stream.
function cancelOnReturn(iterator, cancel) {
  const end = iterator.return.bind(iterator), fail = iterator.throw.bind(iterator);
  iterator.return = value => { cancel(); return end(value); };
  iterator.throw = error => { cancel(); return fail(error); };
  return iterator;
}

function abortError(signal) {
  const reason = signal?.reason;
  if (reason instanceof Error) {
    return reason;
  }
  return new DOMException(
    reason === undefined ? "The operation was aborted" : String(reason),
    "AbortError",
  );
}

function decorateUdpEvent(event) {
  if (event.kind === "skip") {
    return Object.freeze({
      kind: "skip",
      first: normalizeMessageSeq(event.first),
      last: normalizeMessageSeq(event.last),
      reason: event.reason,
    });
  }
  return Object.freeze({
    kind: "progress",
    startSeq: normalizeMessageSeq(event.startSeq),
    nextSeq: normalizeMessageSeq(event.nextSeq),
    endSeq: event.endSeq == null ? null : normalizeMessageSeq(event.endSeq),
    terminal: Boolean(event.terminal),
  });
}

function normalizeUint64(value, name) {
  let integer;
  if (typeof value === "bigint") {
    integer = value;
  } else if (typeof value === "number" && Number.isSafeInteger(value)) {
    integer = BigInt(value);
  } else {
    throw new TypeError(`${name} must be a bigint or safe integer`);
  }
  if (integer < 0n || integer > UINT64_MAX) {
    throw new RangeError(`${name} must fit an unsigned 64-bit integer`);
  }
  return integer;
}

function withClient(action) {
  const client = new Client();
  try {
    return action(client);
  } finally {
    client.close();
  }
}

function openRemotePool(ref, { create = false, token, source } = {}) {
  if (typeof ref !== "string") throw usageError("pool reference must be a string");
  if (!ref.includes("://")) return null;
  let url;
  let pool;
  try {
    url = new URL(ref);
    const segments = url.pathname.slice(1).split("/");
    if (url.protocol === "udp:" && segments.length !== 1) throw new Error();
    if (segments.length === 3 && segments[0] === "v0" && segments[1] === "pools") segments.splice(0, 2);
    if (segments.length === 2 && ["pool", "pools"].includes(segments[0])) segments.shift();
    if (segments.length !== 1) throw new Error();
    pool = decodeURIComponent(segments[0]);
  } catch {
    throw usageError("invalid pool URL");
  }
  if (url.username || url.password || ref.includes("?") || ref.includes("#")
      || !pool || /[\\/\0]/.test(pool)) throw usageError("invalid pool URL");
  if (url.protocol === "http:" || url.protocol === "https:") {
    if (native && token === undefined) return null;
    return new RemoteClient(url.origin, { token }).openPool(pool, { create, source });
  }
  if (url.protocol !== "udp:" || !url.port || url.port === "0") {
    throw usageError("pool URL must use HTTP, HTTPS, or UDP with an explicit port");
  }
  if (create) throw usageError("UDP does not create pools");
  if (token !== undefined) throw usageError("UDP does not use access tokens");
  const client = new UdpClient(`udp://${url.host}`);
  try { return client.openPool(pool, { source }); }
  finally { client.close(); }
}

const createPool = (ref, size) => withClient(c => c.createPool(ref, size));
async function openPool(ref, options) {
  return openRemotePool(ref, options) ?? withClient(c => c._openNative(ref, options));
}
const listPools = () => withClient(c => c.listPools());
const deletePool = ref => withClient(c => c.deletePool(ref));

module.exports = {
  at, createPool, openPool, listPools, deletePool,
  Client,
  Pool,
  UdpClient,
  UdpPool,
  UdpFollow,
  Message,
  DEFAULT_POOL_DIR,
  DEFAULT_POOL_SIZE_BYTES,
  Durability,
  ErrorKind,
  PlasmiteError,
};
