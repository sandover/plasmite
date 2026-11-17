// Experimental algorithms. These do not implement a Plasmite binding.
const assert = require('node:assert/strict');
const {types} = require('node:util');
const native = require('./build/validate.node');
const MIN = -(1n << 63n), MAX = (1n << 63n) - 1n;
const OMIT = Symbol('omitted');
const PRIVATE = Object.freeze(Object.create(null));
const pointer = (path) => path.map(k => '/' + String(k).replaceAll('~', '~0').replaceAll('/', '~1')).join('');

class Writer {
  constructor() { this.buffer = Buffer.allocUnsafe(1024); this.used = 0; }
  put(text) {
    const needed = Buffer.byteLength(text);
    if (this.used + needed > this.buffer.length) {
      const next = Buffer.allocUnsafe(Math.max(this.buffer.length * 2, this.used + needed + 256));
      this.buffer.copy(next, 0, 0, this.used); this.buffer = next;
    }
    this.used += this.buffer.write(text, this.used);
  }
  finish() { return this.buffer.subarray(0, this.used); }
}
function checkedString(value, key = false) {
  if (!value.isWellFormed() || (key && value.includes('\0'))) throw Error('invalid string');
  return value;
}
function numberText(value) {
  if (!Number.isFinite(value)) throw Error('nonfinite number');
  if (Object.is(value, -0)) return '-0.0';
  const text = String(value);
  // The existing native policy treats unsafe JS Numbers as binary64 values.
  return !Number.isSafeInteger(value) && !/[.eE]/.test(text) ? text + '.0' : text;
}
function capture(value, key) {
  // Native bytes precede generic toJSON. Hooks run on the source once.
  if (Buffer.isBuffer(value) || (types.isUint8Array(value) && Object.getPrototypeOf(value) === Uint8Array.prototype)) return value;
  if (JSON.isRawJSON(value)) throw Error('raw JSON needs explicit input');
  if (value !== null && ['object', 'function', 'bigint'].includes(typeof value)) {
    const hook = value.toJSON;
    if (typeof hook === 'function') value = Reflect.apply(hook, value, [String(key)]);
  }
  if (types.isNumberObject(value)) return +value;
  if (types.isStringObject(value)) return String(value);
  if (types.isBooleanObject(value)) return Boolean.prototype.valueOf.call(value);
  if (types.isBigIntObject(value)) return BigInt.prototype.valueOf.call(value);
  return value;
}
function prepare(data, mode, sample, tags = []) {
  const fast = mode !== 'normalize';
  const byteTypes = Object.create(fast ? PRIVATE : null), ancestors = new Set(), writer = mode === 'emit' ? new Writer() : null;
  let largeScalarCharacters = 0, visits = 0;
  function visit(value, key, path, depth, array = false, root = false) {
    visits++;
    value = capture(value, key);
    const type = typeof value;
    if (root && (value === null || type !== 'object' || Array.isArray(value) || types.isUint8Array(value))) throw Error('object root required');
    let encoded;
    if (value === null) encoded = 'null';
    else if (type === 'undefined' || type === 'symbol' || type === 'function') {
      if (!array) return OMIT;
      encoded = 'null'; value = null;
    } else if (type === 'string') { checkedString(value); if(value.length>=4096)largeScalarCharacters+=value.length; encoded = writer ? JSON.stringify(value) : ''; }
    else if (type === 'boolean') encoded = value ? 'true' : 'false';
    else if (type === 'number') {
      if (!Number.isFinite(value)) throw Error('nonfinite number');
      encoded = writer || Object.is(value, -0) || !Number.isSafeInteger(value) ? numberText(value) : '';
      if (!writer && (Object.is(value, -0) || !Number.isSafeInteger(value))) value = JSON.rawJSON(encoded);
    } else if (type === 'bigint') {
      if (value < MIN || value > MAX) throw Error('integer range');
      encoded = String(value); if (!writer) value = JSON.rawJSON(encoded);
    } else if (types.isUint8Array(value)) {
      if (types.isSharedArrayBuffer(value.buffer)) throw Error('shared bytes');
      value = Buffer.from(value.buffer, value.byteOffset, value.byteLength).toString('base64');
      if(value.length>=4096)largeScalarCharacters+=value.length;
      byteTypes[pointer(path)] = 'bytes/base64'; encoded = writer ? JSON.stringify(value) : '';
    }
    if (encoded !== undefined) { if (writer) writer.put(encoded); return value; }
    if (depth >= 32 || ancestors.has(value)) throw Error('depth/cycle');
    ancestors.add(value);
    const isArray = Array.isArray(value);
    const result = writer ? null : isArray ? Object.setPrototypeOf([],PRIVATE) : Object.create(fast ? PRIVATE : null);
    const keys = isArray ? null : Object.keys(value), length = isArray ? value.length : keys.length;
    if (writer) writer.put(isArray ? '[' : '{');
    let count = 0;
    for (let i=0;i<length;i++) {
      const childKey = isArray ? i : keys[i];
      const item = value[childKey]; // Exactly one source Get.
      if (!isArray) checkedString(childKey, true);
      path.push(childKey);
      if (writer) {
        // Defer punctuation until omission is known, without running hooks twice.
        const before = writer.used;
        if (count) writer.put(',');
        if (!isArray) { writer.put(JSON.stringify(childKey)); writer.put(':'); }
        const prefixEnd = writer.used;
        const child = visit(item, childKey, path, depth + 1, isArray);
        if (child === OMIT) writer.used = before;
        else { assert(writer.used >= prefixEnd); count++; }
      } else {
        const child = visit(item, childKey, path, depth + 1, isArray);
        if (child !== OMIT) { if(childKey === "__proto__") Object.defineProperty(result,childKey,{value:child,enumerable:true,configurable:true,writable:true}); else result[childKey] = child; }
      }
      path.pop();
    }
    if (writer) writer.put(isArray ? ']' : '}');
    ancestors.delete(value);
    return result;
  }
  const value = visit(data, '', ['data'], 1, false, true);
  for (const tag of tags) checkedString(tag);
  const meta = {__proto__:PRIVATE,tags:Object.setPrototypeOf(Array.from(tags),PRIVATE)}; if (Object.keys(byteTypes).length) meta.types = byteTypes;
  const adaptiveEmit=largeScalarCharacters>=Math.max(4096,512*visits);
  if (sample) sample({...process.memoryUsage(),emission_strategy:mode==='emit'||mode==='normalize-emit'||(mode==='adaptive'&&adaptiveEmit)?'buffer':'stringify',visits,largeScalarCharacters});
  if (!writer) {
    const body={__proto__:PRIVATE,meta,data:value};
    if (mode === 'normalize-emit' || (mode === 'adaptive' && adaptiveEmit)) {
      const output=new Writer();writeCaptured(body,output);return output.finish();
    }
    return Buffer.from(JSON.stringify(body));
  }
  const prefix = Buffer.from('{"meta":' + JSON.stringify(meta) + ',"data":');
  return Buffer.concat([prefix, writer.finish(), Buffer.from('}')]);
}
// Only private captured values reach this emitter. It never revisits source
// properties, performs user conversion, or rechecks the native graph.
function writeCaptured(value,output) {
  if (JSON.isRawJSON(value)) {output.put(value.rawJSON);return;}
  if (value===null || typeof value!=='object') {output.put(JSON.stringify(value));return;}
  const array=Array.isArray(value),keys=array?null:Object.keys(value),length=array?value.length:keys.length;
  output.put(array?'[':'{');
  for(let i=0;i<length;i++){
    if(i)output.put(',');const key=array?i:keys[i];
    if(!array){output.put(JSON.stringify(key));output.put(':');}
    writeCaptured(value[key],output);
  }
  output.put(array?']':'}');
}

function stringEnd(text, start) {
  let end = text.indexOf('"', start + 1);
  for (;;) {
    if (end < 0) throw Error('unterminated string');
    let back = end - 1; while (text[back] === '\\') back--;
    if ((end - back) % 2) return end + 1;
    end = text.indexOf('"', end + 1);
  }
}
function skip(text, start) {
  const c = text[start];
  if (c === '"') return stringEnd(text, start);
  if (c !== '{' && c !== '[') {
    let end = start; while (end < text.length && !/[\s,\]}]/.test(text[end])) end++;
    return end;
  }
  let depth = 1, pos = start + 1;
  const structural = /["{}\[\]]/g;
  while (depth) {
    structural.lastIndex = pos; const match = structural.exec(text);
    if (!match) throw Error('unterminated container');
    pos = match.index + 1;
    if (match[0] === '"') pos = stringEnd(text, match.index);
    else if (match[0] === '{' || match[0] === '[') depth++;
    else depth--;
  }
  return pos;
}
function space(text, at) { while (/\s/.test(text[at] || 'x')) at++; return at; }
function project(text, path, start = space(text, 0), end = text.length) {
  if (!path.length) return [start, end];
  const isObject = text[start] === '{', isArray = text[start] === '[';
  if (!isObject && !isArray) return null;
  let at = start + 1, ordinal = 0, found = null;
  while ((at = space(text, at)) < end && text[at] !== '}' && text[at] !== ']') {
    let key;
    if (isObject) {
      const keyEnd = stringEnd(text, at); key = JSON.parse(text.slice(at, keyEnd));
      at = space(text, keyEnd) + 1;
    } else key = String(ordinal++);
    at = space(text, at); const next = skip(text, at);
    if (key === path[0]) found = project(text, path.slice(1), at, next);
    at = space(text, next); if (text[at] === ',') at++;
  }
  return found;
}
function scalar(text) {
  return JSON.parse(text, (_, value, context) => typeof value === 'number' && /^-?\d+$/.test(context.source) && !Number.isSafeInteger(value) ? BigInt(context.source) : value);
}
function unpointer(path) {
  if (!path.startsWith('/data/') || /~(?![01])/u.test(path)) throw Error('invalid byte pointer');
  return path.slice(1).split('/').map(k => k.replaceAll('~1', '/').replaceAll('~0', '~'));
}
function base64OK(text) {
  if (text.length % 4) return false;
  const firstPad = text.indexOf('='), end = firstPad < 0 ? text.length : firstPad;
  const padding = text.length - end;
  if (padding > 2 || (padding && text.slice(end) !== '='.repeat(padding)) || /[^A-Za-z0-9+/]/.test(text.slice(0,end))) return false;
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  return text.endsWith('==') ? (alphabet.indexOf(text.at(-3)) & 15) === 0 : text.endsWith('=') ? (alphabet.indexOf(text.at(-2)) & 3) === 0 : true;
}
function envelope(text) {
  const m = project(text, ['meta']), d = project(text, ['data']), t = project(text, ['meta','tags']);
  if (!m || !d || !t || text[m[0]] !== '{' || text[d[0]] !== '{' || text[t[0]] !== '[') throw Error('envelope');
  const tags = JSON.parse(text.slice(...t)); if (!tags.every(v => typeof v === 'string')) throw Error('tags');
  const typesSpan = project(text, ['meta','types']);
  const markers = typesSpan ? JSON.parse(text.slice(...typesSpan)) : {};
  if (typesSpan && (markers === null || Array.isArray(markers) || typeof markers !== 'object')) throw Error('types');
  for (const [path, kind] of Object.entries(markers)) {
    const target = project(text, unpointer(path));
    if (kind !== 'bytes/base64' || !target || text[target[0]] !== '"') throw Error('byte target');
    if (!base64OK(JSON.parse(text.slice(...target)))) throw Error('base64');
  }
  return markers;
}
function checked(buffer) {
  native.validate(buffer);
  const text = buffer.toString('utf8'); envelope(text); return text;
}
function nativeResult(text, markers, wide = true) {
  const value = wide ? scalar(text) : JSON.parse(text);
  for (const path of Object.keys(markers)) {
    const keys = unpointer(path); let parent = value;
    for (const key of keys.slice(0,-1)) parent = parent[key];
    parent[keys.at(-1)] = Buffer.from(parent[keys.at(-1)], 'base64');
  }
  return value;
}
const metaPaths=[['meta'],['data'],['meta','tags'],['meta','types']];
function compile(paths){return native.plan(metaPaths.concat(paths));}
function acquire(raw,plan) {
  const result=native.project(raw,plan),[m,d,t,ty]=result.spans;
  if(!m||!d||!t||raw[m[0]]!==123||raw[d[0]]!==123||raw[t[0]]!==91)throw Error('envelope');
  const tags=JSON.parse(raw.subarray(...t).toString());if(!tags.every(x=>typeof x==='string'))throw Error('tags');
  const markers=ty?JSON.parse(raw.subarray(...ty).toString()):{};
  if(markers===null||Array.isArray(markers)||typeof markers!=='object')throw Error('types');
  const entries=Object.entries(markers);
  if(entries.length){
    const paths=entries.map(([p,kind])=>{if(kind!=='bytes/base64')throw Error('marker');return unpointer(p);});
    const targets=native.project(raw,native.plan(paths)).spans;
    entries.forEach((_,i)=>{if(!targets[i]||raw[targets[i][0]]!==34||!base64OK(JSON.parse(raw.subarray(...targets[i]).toString())))throw Error('base64');});
  }
  return {...result,markers};
}
module.exports = {prepare, checked, envelope, project, scalar, nativeResult, native, skip, base64OK,compile,acquire};
