# Follow a message from JavaScript to Go

A JavaScript program sends a sensor reading to a pool on another machine. A Go program
reads new messages from that pool and uses the reading. Following that one message shows
where Plasmite creates text, copies memory, and converts values.

The producer begins with an ordinary object:

```javascript
const event = {sensor: "kitchen", reading: 21.5};
```

The consumer wants the number `21.5`. It can ask for that field without constructing a
Go map containing the whole message.

## 1. Turn the value into an independent message

Plasmite's JavaScript adapter visits the object once and captures checked values in a
private graph. This step runs getters and hooks, checks numbers and strings, and captures
bytes before a later hook can change them. It then emits UTF-8 using native stringify
for ordinary objects and a buffer writer when large scalar content dominates. Neither
emitter revisits the user's object. The [experiment decisions](preflight-results.md)
explain the measured rule and its cost.

Plasmite adds metadata around the application data. Its tags let callers label messages
for filtering; this example leaves the tag list empty:

```json
{"meta":{"tags":[]},"data":{"sensor":"kitchen","reading":21.5}}
```

It enforces the shared JSON rules and calculates a body checksum. A checked writer can
enforce the rules while encoding; raw JSON input needs a complete check. The semantic
requirement does not mandate parsing the writer's own output again. A checksum helps
detect accidental changes to the bytes later. The resulting
buffer is the **prepared message**: an independent version of what the producer intends
to send. Later changes to `event` cannot change it.

Preparation finishes before Plasmite changes the shared pool. An invalid input therefore
fails before the storage operation begins.

## 2. Send the message to the receiving machine

The client sends the prepared bytes and a request identifying the destination pool. The
server owns the received bytes, checks the incoming message, and calculates the body
checksum it will store with the message. Each receiving process performs its own checks.

The sender keeps its buffer alive until sending finishes. The client and OS can copy
additional buffers as they send and encrypt the data. The exact copies depend on the
transport implementation, so we must measure the built path to count them.

The receiving server can use its receive buffer as preparation when ownership and
immutability permit. Otherwise it copies the message into independent storage.

## 3. Add the message to the pool

Inside the pool file, each message occupies a **record**. Its header gives the identity,
length, and checksums needed to find and check the body that follows. The server's pool
code takes an exclusive writer lock. The lock lets one writer choose space, expire old
records if needed, and publish the new message without another writer changing the same
state. Readers use shared locks when they inspect the pool or copy a message. The lock
layer also coordinates threads using the same handle, so one thread cannot release a
file lock that another thread still needs.

The writer assigns a sequence number and timestamp, copies the body into a record, and
updates the metadata that makes the complete record available. That final step is
**publication**. It releases the lock before notifying readers.

Fast returns after in-memory publication. Flush also asks the OS to flush changed file
ranges and reports the result. These modes make no additional power-loss promise. A
flush error or lost network reply can follow publication, so the producer may not know
whether the append succeeded. It must not retry automatically.

The default append returns a small receipt with sequence and time. A producer that
needs the committed payload asks for a view and converts it to native values when
needed. A returned view can
share the prepared message; it need not read the pool back. Readers proceed
independently once the writer releases its lock.

## 4. Give the Go reader a stable copy

To keep reading as messages arrive, the Go reader remembers where to read next. When a
message becomes available, it checks the record header and bounds under the read lock,
then copies the body into Go-owned memory. It releases the lock before checking the
copied body's checksum and full JSON.

That independent copy is a **snapshot**. The pool can reuse its old storage while the Go
reader still uses the snapshot. Closing a pool or stream also leaves acquired snapshots
usable.

A reader that knows its paths can ask the shared checker to return those positions
during validation. A general view builds direct-child positions for containers it
visits, rather than a table for every token. An array cursor supports forward traversal
without a dense element table. JSON export and native results retain no general view
table. Even a reader that wants one field checks the complete acquired message before
exposing values.

The Go adapter finds `data.reading` and returns the number. Requested strings need their
own Go string storage. Converting the whole message into a map or struct requires the
visits and allocations for that result.

```mermaid
sequenceDiagram
    participant J as JavaScript program
    participant S as Receiving server
    participant P as Pool
    participant G as Go program
    J->>J: Create private UTF-8 message and check it
    J->>S: Send message
    S->>S: Check received bytes
    S->>P: Lock, copy record, publish, unlock
    P-->>S: Return sequence and time
    S-->>J: Return requested receipt
    G->>P: Lock and copy next message
    P-->>G: Return private snapshot and release lock
    G->>G: Check snapshot and read data.reading
```

## Choose the result before counting the work

Readers should pay for the result they request. A view, native object, and JSON export
need different work:

| Result | Work after acquiring the checked bytes |
|---|---|
| View | Keep field positions; decode values when the caller reads them |
| Selected scalar or subtree | Find the requested part and convert that part |
| Typed value | Decode into the requested language type |
| Full native value | Build the requested object, map, list, or struct |
| JSON bytes or text | Return an explicit owner-retaining borrow or a copy, as the language permits |

A child view keeps a reference to the snapshot's bytes. Holding one small child can
therefore retain the whole message. Mutable exports own separate copies. Rust and C can
borrow suitable spans while keeping the owner alive; escaped strings can require decoded
storage.

Keep familiar primary append/get/tail operations and explicit result choices. Append's
default receipt preserves sequence/time access; callers that used its payload request
the explicit view and conversion. Native get/tail results remain the ordinary default.
The CLI requests whatever result its existing presentation needs, keeping its behavior.
A native string means a string; a separate input operation identifies JSON source. Exact
API spellings remain open. Removing Lite3-specific constructors, exports, and alignment
requirements should simplify callers' work.

## Count the passes and copies honestly

For the example, the main steps that move the payload are JS string construction, UTF-8
encoding, network buffering, the pool write, and the Go snapshot. A relay through a
sender-side pool adds its own write and acquisition before sending. A remote Go client
adds its receive path instead of reading the destination machine's local mapping.

The producer serializes, enforces the value rules, and calculates a checksum. A checked
writer can combine the first two jobs. Count actual passes and buffer movement rather
than assuming each job needs a new traversal. The reader
likewise checks the snapshot's checksum and JSON, and may build field positions.
Grouping those operations in a diagram does not combine their costs.

Checked local owners can forward existing text without another local JSON check. The
destination still copies it into its pool, and a remote receiver checks its own
boundary. An unchanged forward receives fresh destination identity.

## Divide the work between components

The example crosses language code, shared storage code, a client/server pair, and the
OS. Keep their responsibilities clear:

| Component | Responsibility |
|---|---|
| Language adapter | Visit native inputs, manage language lifetimes and threads, and construct the requested result |
| Shared core | Check the common value rules, own prepared bytes and snapshots, find fields, assign identity, and operate the pool |
| Client and server | Authenticate requests, frame messages, bound buffers, match replies, and honor cancellation |
| Operating system | Manage mappings, page cache, file locks, scheduling, network buffers, and flush operations |

A foreign function interface, or FFI, connects a language adapter to native code. A
crossing can add a copy, scheduling work, or a lifetime rule. Each adapter must keep
borrowed memory alive for the call.

## Apply the shared meaning in each language

All adapters accept the same JSON value domain: object-root payloads containing objects,
arrays, strings, booleans, null, signed 64-bit integers, finite 64-bit floating-point
numbers, and negative zero. Exact message identity uses decimal strings outside payload
numbers. Explicit metadata distinguishes bytes from ordinary strings. The [format
contract](technical-design.md#message-values) supplies the exact rules.

During serialization, run each applicable getter or hook once per source occurrence.
Growing the output buffer must not rerun user code. A repeated reference at two paths
can receive two visits; cycles fail before publication. Traversal captures values as it
visits them, so callers must coordinate concurrent changes when they need an atomic
snapshot of an application object graph.

The following language sections follow preparation, pool write, acquisition, and result
conversion in that order. They also state which native inputs have a meaning under the
shared rules.

### Python

Accept strings, booleans, None, checked integers and floats, exact dicts with string
keys, lists and tuples, dataclass fields, and bytes-like values. Preserve declared field
order; turn tuples into arrays. Snapshot mutable byte buffers. Reject unsupported custom
classes and containers.

Target a private UTF-8 builder from native traversal, without cloning a dict first. The
core borrows the prepared buffer for one pool copy. On acquisition, the extension keeps
one owned snapshot and constructs only the requested Python values. Start full native
conversion with json.loads after complete checks, then materialize marked bytes. Reuse
native selected-field helpers for sparse reads. This baseline needs no new Python
tree builder; packaged measurements must judge its cost. JSON bytes normally
copy unless the API explicitly returns an owning read-only buffer.

Retain handles before releasing Python's global interpreter lock for blocking storage or
waits. Keep user conversions outside pool locks, and prevent concurrent close or
cancellation from freeing an active call's handles.

### Rust

Use Serde's Serialize interface once per source occurrence, including explicit bytes.
Reject non-string map keys, out-of-range integers, and nonfinite numbers. Check custom
serializer output like other input.

Own preparation in a Vec and lend it to the core for one pool copy. Acquire one byte
snapshot. Tie borrowed raw JSON and unescaped strings to its owner; escaped strings
need decoded storage. Native bytes need base64 decoding into owned storage. Adapt the
existing Serde deserializer to winning text spans when the caller asks for a typed
result; an ordinary derived struct can reject duplicate source fields. Build Value only
on request. Owned exports copy; an explicit checked JSON borrow can share the owner. Keep
blocking storage calls off async executor threads unless the caller schedules them
explicitly.

### Go

Follow exported fields, json tags, omission rules, and standard hook ordering. Run
MarshalJSON or MarshalText once per occurrence and check its output. Nil maps, slices,
pointers, and interfaces become null. Non-nil []byte means bytes; nil []byte means null.
Reject invalid UTF-8 strings before a serializer can replace them silently.

Keep the existing coarse native-input descriptors: Go captures values and hooks, then
the shared checked writer emits UTF-8 into a temporary native owner. Pin borrowed Go
input only during its synchronous foreign call. Prepare outside pool locks. Append
copies that body into the pool; the default receipt needs no payload copy back to Go.
An explicit returned view copies the checked body once into Go memory and releases the
temporary native owner. Copying preserves its proof.

On acquisition, fill a Go-owned snapshot directly under the read lock. After unlocking,
the shared checker returns requested scalar/span slots in a coarse call. The caller
knows the slot count; it needs no whole-document table or resumable parser ABI. Keep
private positions in Go storage. Requested strings copy into final Go strings; typed
decoding uses winning members without an intermediate native map. Ordinary message
owners need no Close or finalizer. C retains no Go pointer; calls support cancellation.

Set the minimum Go toolchain to 1.27. Use its jsontext facilities for Go-only paths,
with explicit Plasmite value rules rather than library defaults. The cgo path uses the
shared checker and coarse selectors. The [focused comparisons](preflight-results.md)
show the tradeoff, including the long-string case.

### C

Require explicit builder kinds and lengths. Keep absent, null, empty string, and empty
bytes distinct. A null pointer with zero length can mean empty bytes when the kind says
bytes; nonzero length requires readable data. Serialize no arbitrary pointers
implicitly.

Build core-owned preparation or isolate a caller's input span. A synchronous core call
borrows preparation for one pool copy. Acquire an owner containing one snapshot, then
return tagged scalars or borrowed spans tied to that owner. Offer iteration and coarse
reads so callers need no allocation or FFI call per child. Retain and release active
handles explicitly. Owned outputs need matching free operations; user callbacks stay
outside pool locks.

### Node with a native addon

Follow JSON.stringify-style getters and toJSON for ordinary objects and arrays.
Recognize Buffer and Uint8Array before toJSON erases their byte type. Require BigInt to
fit signed 64 bits; preserve negative zero; reject nonfinite numbers and unpaired
surrogates. Omit undefined, function, and symbol object members. Turn array holes and
those array entries into null. Reject unsupported roots and cycles.

Create independent UTF-8 bytes using the selected checked producer path, then retain
their private owner while a worker borrows them for one pool copy. Run source getters
and hooks on the calling JS thread. Keep an acquired native snapshot behind a JS owner. Field
getters read its memory synchronously without storage I/O. The checker records whether
every integer token fits the exact Number range. Full native conversion can use plain
JSON.parse when that fact holds, and a source-aware reviver otherwise. Both paths apply
byte markers. Requested JS strings and object graphs allocate. JSON string export
decodes UTF-8. Workers handle blocking storage and waits; the event loop runs JS
callbacks.

### Portable Node and browsers

Use the same JavaScript input meaning. Own preparation and UTF-8 request bytes; a remote
server writes its pool. The client owns received message bytes. Browsers use the remote
path because they cannot map the server's file.

Use the shared checker through WebAssembly (Wasm) for received input, then choose the
requested result. A view can require an input copy into Wasm memory; retain only the
owners it uses and extract groups of fields. For full native output, use the checker's
facts and the JS parser, then release temporary Wasm input after conversion. Keep its
copy cost visible. This selects one common value checker; it adds no second browser
JSON-policy implementation. The current probes do not measure this new Wasm path.

Keep Node's existing minimum of 24; the browser endpoint requires JSON.rawJSON and
source-aware parse revivers. Verify the selected minimum runtimes in package checks.

The checked text writers still need implementation. A standard serializer
can serve a fast path only when it preserves the common value and hook rules. Count
input classification as work. Null roots fail the object-root requirement; custom hooks
and explicit JSON source still need complete checks. The same value must mean the same
thing to every reader, even when serializers produce different bytes.

## Apply the journey to other operations

| Operation | What changes from the example? |
|---|---|
| Local append | Skip the network. Prepare, lock, copy, publish, and return the requested result |
| Follow and filter | Keep the next position. Check missing history before filtering, acquire once, and avoid full native conversion for rejected messages |
| Replay or resume | Find the starting sequence once, then follow record lengths |
| Read an array | Iterate sequentially or extract several elements in one call |
| Edit or retag | Build and publish a new prepared message while preserving the original snapshot |
| Forward unchanged | Reuse checked local text and assign fresh destination identity |
| Carry bytes | Encode base64 plus type metadata; decode when the caller asks for native bytes |

An interrupted append can leave an empty pool after retiring its previous history. A
reader that already expected one of those messages reports the missing range immediately
under Error, or waits beyond the last published sequence under Continue. A new reader
without a requested start invents no earlier gap.

Notifications prompt a state check; bounded polling also discovers messages.
Cancellation ends waits and preserves documented completed progress. Readers can fall
behind, but they never prevent ring reuse. Every adapter must report corruption
consistently and preserve damaged source bytes.

Local and HTTP streams preserve order. HTTP needs explicit errors and bounded per-reader
buffering. UDP keeps its best-effort arrival, duplicate, and progress rules. Application
data and controls use text. Transport Layer Security (TLS), the OS, and network
protocols retain their own framing and representations.

## What the implementation must establish

Measure complete paths in all bindings, including portable Node and Go-owned
acquisition. Include tiny events, web bundles, large messages, and native bytes. Check
hooks, numeric meaning, ownership, cancellation, corruption errors, and thread
scheduling. Current binding reports identify constraints; they do not supply
measurements for the proposed text paths.
