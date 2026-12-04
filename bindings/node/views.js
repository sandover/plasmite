const { timeText, normalizeMessageSeq } = require("./message");
// Immutable language views. Backends own checked JSON snapshots and return node
// descriptors for containers/bytes; scalars cross directly and undefined means absent.
const refs = new WeakMap();
const messages = new WeakMap();
const readonly = () => { throw new TypeError("Plasmite views are read-only"); };
const indexOf = key => typeof key === "string" && /^(0|[1-9][0-9]*)$/.test(key)
  && Number(key) < 0xffffffff ? Number(key) : -1;
const validKey = key => typeof key === "string" && !key.includes("\0") && key.isWellFormed();

class Message {
  constructor() { throw new TypeError("Messages come from a Plasmite pool"); }
  get json() { return JSON.stringify(this.toJSON()); }
  toJSON() { return messageEnvelope(this); }
  toString() { return this.json; }
  field(key) {
    const value = field(this, key);
    return value === undefined ? undefined : toNative(value);
  }
}

class ViewHandler {
  constructor(message, { kind, node, count }) {
    this.message = message;
    this.backend = message.backend;
    this.node = node;
    this.count = count;
    this.array = kind === "array";
    this.indexed = this.array || kind === "bytes";
  }

  lookup(key) {
    if (this.indexed) {
      const index = indexOf(key);
      return index >= 0 && index < this.count ? this.backend.at(this.node, index) : undefined;
    }
    return validKey(key) ? this.backend.lookup(this.node, key) : undefined;
  }

  value(key) {
    return this.message.wrap(this.lookup(key));
  }

  get(target, key, receiver) {
    if (this.indexed && key === "length") return this.count;
    if (this.indexed && key === Symbol.iterator) {
      return this.count === 0 ? emptyIterator : (this.iterator ??= this.iterate.bind(this));
    }
    const item = this.value(key);
    if (item !== undefined) return item;
    return this.array ? Reflect.get(target, key, receiver) : undefined;
  }

  *iterate() {
    if (this.count === 1) {
      yield this.message.wrap(this.backend.at(this.node, 0));
      return;
    }
    for (const item of this.backend.iterate(this.node)) yield this.message.wrap(item);
  }

  has(target, key) {
    if (this.indexed) {
      const index = indexOf(key);
      return (index >= 0 && index < this.count) || Reflect.has(target, key);
    }
    return (validKey(key) && this.backend.has(this.node, key)) || Reflect.has(target, key);
  }

  ownKeys() {
    if (this.indexed) return [...Array.from({ length: this.count }, (_, i) => String(i)), "length"];
    const keys = this.backend.keys(this.node);
    return [...keys.filter(k => indexOf(k) >= 0).sort((a, b) => Number(a) - Number(b)),
      ...keys.filter(k => indexOf(k) < 0)];
  }

  getOwnPropertyDescriptor(target, key) {
    const actual = Reflect.getOwnPropertyDescriptor(target, key);
    if (actual) return actual;
    const item = this.value(key);
    return item === undefined ? undefined : {
      value: item, enumerable: true, writable: false, configurable: true,
    };
  }
}

const readonlyTraps = {
  set: readonly, defineProperty: readonly, deleteProperty: readonly,
  setPrototypeOf: readonly, preventExtensions: readonly,
};
Object.assign(ViewHandler.prototype, readonlyTraps);

class MetadataHandler extends ViewHandler {
  constructor(message, descriptor) {
    super(message, descriptor);
    this.tagDescriptor = descriptor.tags;
  }

  value(key) {
    // Every metadata object owns one tag array. Its view needs no node-to-view map.
    if (key === "tags") {
      if (this.tags === undefined) {
        const tags = this.tagDescriptor ?? this.lookup(key);
        const Handler = this.backend instanceof NativeBackend && tags.count > 1
          ? NativeTagsHandler : ViewHandler;
        this.tags = this.message.createView(tags, Handler);
      }
      return this.tags;
    }
    return super.value(key);
  }
}

class NativeTagsHandler extends ViewHandler {
  iterate() { return this.backend.iterate(this.node, true); }
}

// These two containers already have their values in JS. Keep the same
// property descriptors and mutation errors as the lazy native views.
const readonlyFields = {
  ...readonlyTraps,
  getOwnPropertyDescriptor(target, key) {
    const descriptor = Reflect.getOwnPropertyDescriptor(target, key);
    if (descriptor) descriptor.writable = false;
    return descriptor;
  },
};

function* singleTagIterator(tag) { yield tag; }
function* tagIterator(target) { yield* target; }

class TagArrayHandler {
  get(target, key, receiver) {
    if (key === Symbol.iterator) return this.iterator ??= singleTagIterator.bind(undefined, target[0]);
    return Reflect.get(target, key, receiver);
  }
}
Object.assign(TagArrayHandler.prototype, readonlyFields);

function* emptyIterator() {}

class MessageReference {
  constructor(backend) {
    this.backend = backend;
    this.cache = undefined;
    this.root = undefined;
    this.dataNode = undefined;
    this.meta = undefined;
    this.decoded = undefined;
  }

  wrap(value) {
    if (value === null || typeof value !== "object") return value;
    this.cache ??= new Map();
    const prior = this.cache.get(value.node)?.deref();
    if (prior) return prior;
    const proxy = this.createView(value);
    this.cache.set(value.node, new WeakRef(proxy));
    return proxy;
  }

  createView(value, Handler = ViewHandler) {
    const handler = new Handler(this, value);
    const target = handler.array ? [] : Object.create(null);
    if (handler.indexed) Object.defineProperty(target, "length", { value: handler.count, writable: false });
    const proxy = new Proxy(target, handler);
    refs.set(proxy, handler);
    return proxy;
  }

  lookupRoot(key) {
    this.root ??= this.backend.root();
    return this.backend.lookup(this.root.node, key);
  }

  data() {
    return this.dataNode ??= this.backend.dataNode ? { node: this.backend.dataNode() } : this.lookupRoot("data");
  }

  materializeData() {
    return this.backend.materializeData
      ? this.backend.materializeData()
      : this.backend.materialize(this.data().node);
  }
}

const messageProperties = {
  data: {
    enumerable: true,
    get() {
      const ref = messages.get(this);
      return ref.decoded ??= ref.materializeData();
    },
  },
  meta: {
    enumerable: true,
    get() {
      const ref = messages.get(this);
      return ref.meta ??= ref.backend.metadataView
        ? ref.backend.metadataView(ref)
        : ref.createView(ref.lookupRoot("meta"), MetadataHandler);
    },
  },
};

function createMessageView(backend, seq, timestampNs) {
  const message = {
    __proto__: Message.prototype,
    seq: normalizeMessageSeq(seq),
    time: timestampNs,
  };
  Object.defineProperty(message, "data", messageProperties.data);
  Object.defineProperty(message, "meta", messageProperties.meta);
  messages.set(message, new MessageReference(backend));
  return Object.freeze(message);
}

function field(message, key) {
  const ref = messages.get(message);
  if (!ref) throw new TypeError("expected a Plasmite message");
  return validKey(key) ? ref.wrap(ref.backend.lookup(ref.data().node, key)) : undefined;
}

function toNative(value) {
  const message = messages.get(value);
  if (message) {
    const meta = { tags: toNative(value.meta.tags) };
    if (value.meta.sender !== undefined) meta.sender = value.meta.sender;
    if (value.meta.source !== undefined) meta.source = value.meta.source;
    return { seq: value.seq, time: value.time, meta, data: message.materializeData() };
  }
  const ref = refs.get(value);
  if (ref) return ref.backend.materialize(ref.node);
  if (value === null || ["string", "number", "bigint", "boolean"].includes(typeof value)) return value;
  if (Buffer.isBuffer(value)) return Buffer.from(value);
  if (Array.isArray(value)) return value.map(toNative);
  if (value && typeof value === "object" && Object.getPrototypeOf(value) === Object.prototype) {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, toNative(item)]));
  }
  throw new TypeError("expected a Plasmite view or scalar");
}

function markBytes(backend, value, path, types) {
  if (value === null || typeof value !== "object") return;
  if (value.kind === "bytes") {
    types[path] = "bytes/base64";
  } else if (value.kind === "array") {
    let index = 0;
    for (const item of backend.iterate(value.node)) {
      markBytes(backend, item, path + "/" + index++, types);
    }
  } else {
    for (const key of backend.keys(value.node)) {
      const segment = key.replace(/~/g, "~0").replace(/\//g, "~1");
      markBytes(backend, backend.lookup(value.node, key), path + "/" + segment, types);
    }
  }
}

function messageEnvelope(value) {
  const ref = messages.get(value);
  const { backend } = ref;
  const tags = refs.get(value.meta.tags);
  const meta = { tags: JSON.parse(tags.backend.json(tags.node)) };
  if (value.meta.sender !== undefined) meta.sender = value.meta.sender;
  if (value.meta.source !== undefined) meta.source = value.meta.source;
  const types = Object.create(null);
  const node = ref.data().node;
  markBytes(backend, { kind: "object", node }, "/data", types);
  if (Object.keys(types).length) meta.types = types;
  const payload = JSON.parse(backend.json(node), (_, item, context) => {
    if (typeof item === "number" && JSON.stringify(item) !== context.source) {
      return JSON.rawJSON(context.source);
    }
    return item;
  });
  return { seq: value.seq, time: timeText(value.time), meta, data: payload };
}

function toJson(value) {
  if (messages.has(value)) return value.json;
  const ref = refs.get(value);
  if (ref) return ref.backend.json(ref.node);
  if (typeof value === "bigint") return value.toString();
  if (typeof value === "number" && !Number.isFinite(value)) throw new RangeError("JSON requires a finite number");
  if (typeof value === "number" && Object.is(value, -0)) return "-0.0";
  if (value === null || ["string", "number", "boolean"].includes(typeof value)) return JSON.stringify(value);
  if (Buffer.isBuffer(value)) return JSON.stringify(value.toString("base64"));
  if (Array.isArray(value)) return `[${value.map(toJson).join(",")}]`;
  if (value && typeof value === "object" && Object.getPrototypeOf(value) === Object.prototype) {
    return `{${Object.entries(value).map(([key, item]) => JSON.stringify(key) + ":" + toJson(item)).join(",")}}`;
  }
  throw new TypeError("expected a Plasmite view or scalar");
}

const parseJson = JSON.parse;
// Reuse a small backing array when consecutive messages carry the same tags.
// Each view still has its own proxy and reference to its message's snapshot.
let lastInlineTags;
function inlineTagArray(encoded) {
  if (lastInlineTags?.encoded !== encoded) {
    const target = Object.defineProperty(parseJson(encoded).tags, "length", { writable: false });
    const handler = new TagArrayHandler();
    handler.iterator = tagIterator.bind(undefined, target);
    lastInlineTags = { encoded, target, handler };
  }
  return new Proxy(lastInlineTags.target, lastInlineTags.handler);
}

class NativeBackend {
  constructor(owner, defaultMetadata) {
    this.owner = owner;
    this.defaultMetadata = defaultMetadata;
  }
  dataNode() { return this.owner.dataNode(); }
  metadataView(message) {
    const descriptor = this.owner.metadata(this.defaultMetadata !== undefined);
    if (descriptor === null) return this.defaultMetadata();
    if (Array.isArray(descriptor)) {
      const [node, tagsNode, tag, encoded] = descriptor;
      if (typeof tag === "number" && encoded === undefined) {
        const tags = { kind: "array", node: tagsNode, count: tag };
        return message.createView({ kind: "object", node, tags }, MetadataHandler);
      }
      const tags = encoded === undefined
        ? new Proxy(Object.defineProperty([tag], "length", { writable: false }), new TagArrayHandler())
        : inlineTagArray(encoded);
      const meta = new Proxy({ __proto__: null, tags }, readonlyFields);
      refs.set(tags, { backend: this, node: tagsNode });
      refs.set(meta, { backend: this, node });
      return meta;
    }
    return message.createView(descriptor, MetadataHandler);
  }
  lookup(node, key) { return this.owner.lookup(node, key); }
  at(node, index) { return this.owner.at(node, index); }
  has(node, key) { return this.owner.has(node, key); }
  keys(node) { return this.owner.keys(node); }
  materialize(node) { return this.owner.materialize(node, parseJson); }
  materializeData() { return this.materialize(undefined); }
  json(node) { return this.owner.json(node); }
  *iterate(node, tags = false) {
    const cursor = tags ? this.owner.tagCursor(node) : this.owner.cursor(node);
    if (typeof cursor === "string") {
      const values = parseJson(cursor).tags;
      for (let i = 0; i < values.length; i++) yield values[i];
      return;
    }
    for (let value = cursor.nextValue(); value !== undefined; value = cursor.nextValue()) yield value;
  }
}

function createNativeMessage(owner, defaultMetadata) {
  return createMessageView(new NativeBackend(owner, defaultMetadata), owner.seq, owner.time);
}

const valueReference = value => refs.get(value);
const messageReference = value => messages.get(value);
module.exports = { Message, createMessageView, createNativeMessage, field, toNative, toJson, valueReference, messageReference };
