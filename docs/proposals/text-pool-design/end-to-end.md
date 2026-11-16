# What happens when a language user sends a message

Each language should accept familiar values and let readers choose native values,
a view, or JSON text. Plasmite would keep one UTF-8 JSON representation across
storage and transport. A view would help readers find fields without constructing
a full native object tree.

This document describes the proposed behavior and its costs. The required text
writers and readers still need implementation and measurement. Ordinary CLI
workflows would stay the same; API changes would aim to simplify use and remove
Lite3-specific operations. We plan a hard cutover if we adopt the design.

## Follow a JavaScript object to a Go reader

Suppose a JavaScript producer sends this value to a pool on another machine:

```javascript
const event = {sensor: "kitchen", reading: 21.5};
```

A Go consumer follows that pool and reads `reading`. The JavaScript variable name
stays in its process. Plasmite sends the referenced value. A direct remote append
needs no sender-side pool.

```mermaid
sequenceDiagram
    participant J as JavaScript producer
    participant A as JavaScript adapter
    participant S as Remote server
    participant P as Remote pool
    participant G as Go consumer
    J->>A: Send event value
    A->>A: Serialize, encode UTF-8, check message
    A->>S: Send bytes and requested durability
    S->>S: Check received message
    S->>P: Write and publish under writer lock
    P-->>S: Return identity after requested completion
    S-->>A: Send receipt
    A-->>J: Return requested result
    G->>P: Acquire next message
    P-->>G: Copy an independent snapshot
    G->>G: Check snapshot, then read reading
```

| Step | Who computes? | Who owns the memory, and what moves? |
|---|---|---|
| Visit the source value | Sender's JS runtime runs getters and `toJSON` hooks under the adapter's rules | The caller owns the source object; traversal creates an independent representation |
| Produce text | Sender's JS adapter | The first candidate constructs a JSON string, then encodes UTF-8 into a private Buffer; each step allocates and traverses |
| Check preparation | Sender's shared validator | Check the complete JSON and calculate its body checksum. A native addon can borrow the Buffer synchronously; a Wasm backend may need a copy into its memory |
| Send | Sender's client and operating system | Keep the bytes alive until sending finishes. Protocol headers, kernel buffers, and TLS add backend-specific work |
| Receive and check | Remote server | Own bounded receive buffers and validate the complete incoming message. Trust in the sender's local checks does not cross this boundary |
| Publish | Remote pool core | Copy the prepared body into the mapped record, update metadata, and perform the requested OS flush. Release the writer lock before notifying readers |
| Return a receipt | Server and sender's adapter | An identity receipt contains only sequence and time. A full native receipt also requires conversion into JS values |
| Acquire in Go | Go adapter and remote machine's local pool core | Copy the message directly into Go-owned storage under the read lock, then release the lock and check the snapshot |
| Read `reading` | Go adapter | Navigate to the field and return its scalar value. Requested strings and native containers require their own allocations |

The main payload movements include JS string construction, UTF-8 encoding,
network buffering, a pool write, and a Go-owned snapshot. Native strings and
backend boundaries can add copies. We must instrument the built path to count
kernel, TLS, and Wasm copies; this table supplies no fixed total for them.

The server can keep its receive buffer as the prepared message when ownership
and immutability permit. Otherwise it must copy to isolate the message. A relay
through a sender-side pool adds that pool's write and snapshot before transmission.
It can forward checked text without decoding and reencoding the application value.
A remote Go client uses a network receive path; it cannot map another machine's
pool directly.

## Give each component one responsibility

| Component | Responsibility |
|---|---|
| Language adapter | Visit native values, run hooks, manage language lifetimes and threads, and create the requested result |
| Shared core | Check JSON and value rules, own bytes, find fields when requested, assign identity, and operate storage |
| Local pool | Serialize writers, reclaim space, publish messages, and provide independent reader snapshots |
| Client and server | Authenticate, frame requests, bound buffers, correlate replies, and honor cancellation |
| Remote core | Apply the same pool rules on the receiving machine |
| Operating system | Manage mappings, page cache, locks, scheduling, network buffers, and file flush operations |

Process pointers and virtual addresses never belong in the file or application
protocol. Storage addresses count file bytes. Field positions point within an
owned message; they serve a different purpose from the message directory.

## Prepare once before locking

Accept native values and an explicit JSON-source input operation. A native string
keeps its string meaning. The shared value domain includes object-root payloads,
arrays, strings, null, booleans, signed 64-bit integers, finite binary64 numbers,
and negative zero. Metadata marks native bytes explicitly. The
[technical design](technical-design.md#values-and-encoding) defines the exact rules.

Preparation produces independent compact UTF-8. User hooks, encoding errors,
complete JSON checks, and the body checksum happen before the writer takes the
pool lock. Caller mutation after preparation cannot change the message.

Visit each occurrence of a value once and run its applicable getter or hook once.
Growing the output buffer must not rerun user code. A shared object at two source
paths can receive two visits. Cycles fail before publication. Traversal captures
values as it visits them; it does not freeze a mutable object graph all at once.

The first candidate serializes and then validates the full result. The body
checksum adds another pass unless the implementation combines it with validation.
A checked writer can combine passes later if it preserves the same behavior.
Count each pass until the built implementation removes it.

C callers can lend input only for the synchronous preparation call. Preparation
must own the result. A checked immutable message owner can supply its existing
text for forwarding.

## Acquire a stable message, then do the requested work

Under the shared read lock, check bounds, identity, and the record header, then
copy the selected payload. Release the lock before checking the copied body's
checksum and complete JSON. Even a reader that wants one field must check every
value before exposing the snapshot.

A view can build a table of field positions during that check. A native-only or
JSON-only result need not retain the table. Combining validation, checksums, and
position building efficiently remains implementation work.

Children keep the snapshot alive after pool, stream, or root-wrapper closure.
Ring overwrite cannot invalidate them. A small retained child can keep the whole
message in memory. Mutable exports own separate copies.

| Requested result | Required work |
|---|---|
| Sequence/time receipt | Construct the small exact identity; skip payload conversion |
| Full native receipt | Convert the committed prepared value into an independent native result |
| JSON text or bytes | Return an explicit owner-retaining borrow or an owned copy, according to the language API |
| View | Keep checked UTF-8 and field positions; decode values as the caller reads them |
| Typed value or subtree | Visit and allocate the requested conversion; retain the owner for borrowed spans |

An append view can share the producer's preparation and attach the assigned
identity. It need not read the pool back. A full native receipt still pays for
its independent native result. Keep familiar primary append/get/tail operations
and explicit view, JSON, and small-receipt choices. Exact new API spellings remain
open. Removing Lite3-specific constructors, exports, and alignment requirements
should simplify the interface without adding a codec selector.

## Apply the same meaning in each language

Each adapter follows the shared JSON rules and the following native-input policy.
These rules describe the candidate; they do not claim that unrelated serializers
will produce identical bytes.

| Language | Native input policy |
|---|---|
| Python | Accept strings, booleans, None, checked integers/floats, exact dicts with string keys, lists/tuples, dataclass fields, and bytes-like values. Preserve declared dataclass field order; turn tuples into arrays. Reject unsupported custom classes and containers. Snapshot mutable byte buffers before releasing caller control |
| Rust | Invoke Serde `Serialize` once per occurrence, including explicit bytes. Reject non-string map keys, out-of-range integers, and nonfinite numbers. Check custom serializer output like any other input |
| Go | Follow exported fields, `json` tags, omission rules, and standard hook ordering. Run `MarshalJSON`/`MarshalText` once per occurrence and check their output. Nil maps, slices, pointers, and interfaces become null; a null root fails the object-root rule. Non-nil `[]byte` means bytes; nil `[]byte` means null. Reject invalid UTF-8 strings |
| Node and browser JS | Follow `JSON.stringify`-style getters and `toJSON` for ordinary objects and arrays. Recognize Buffer/Uint8Array before `toJSON` erases their byte type. Require BigInt to fit signed 64 bits; reject nonfinite numbers and unpaired surrogates; preserve negative zero. Omit undefined/function/symbol object members; turn array holes and those array entries into null. Reject unsupported roots and cycles |
| C | Require explicit builder kinds and lengths. Keep absent, null, empty string, and empty bytes distinct. A null pointer with length zero can mean empty bytes when the kind says bytes; a nonzero length requires readable data. Serialize no arbitrary pointers implicitly |

A caller can use the explicit JSON-source operation when another serializer
supplies the desired input. Plasmite still checks that source against its rules.

## Account for ownership, copies, and waits

A foreign function interface (FFI) crosses between a language adapter and the
shared native core. Every adapter must keep borrowed memory alive for that call.

| Adapter | Preparation and pool write | Independent read and selected values | Full result and scheduling |
|---|---|---|---|
| Python | Target a private UTF-8 builder buffer from native traversal, without cloning a dict first. The core borrows it and copies once into the pool | Keep one owned snapshot in the extension. Construct requested Python scalars and strings; children retain the owner | Convert requested dict/list data. JSON bytes normally copy; an explicit read-only owning buffer can avoid that copy. Retain handles before releasing the GIL for blocking work |
| Rust | Own preparation in a Vec; lend it to the core for one pool copy | Acquire one owned byte snapshot. Tie borrowed strings and slices to its lifetime; decode escaped strings into storage when necessary | Deserialize the requested type or Value. Borrow checked JSON where the API permits; copy owned exports. Schedule blocking work outside async executor threads |
| Go | Build Go-owned UTF-8, pin only for synchronous cgo use, and copy once into the pool | Fill a Go-owned destination directly under the read lock. Avoid a C buffer followed by `GoBytes`. Copy requested strings into Go strings; keep positions in Go-managed storage | Decode into the requested map or struct. Ordinary messages need no Close/finalizer. Keep C from retaining Go pointers; support context cancellation and lifetime rules |
| C | Build core-owned UTF-8 or isolate an input span; lend it for one pool copy | Allocate one owner and copy the payload. Return tagged scalars or borrowed spans tied to that owner; offer coarse reads and iteration | Return owned buffers with explicit free operations. Retain/release handles around active calls; keep user callbacks outside pool locks |
| Node native | Construct a private JS string and UTF-8 Buffer. Retain the Buffer while a worker borrows it for one pool copy | Keep one native snapshot behind a JS owner. Property reads use memory synchronously and copy requested JS strings | Native results allocate an object graph and need exact-number parsing. JSON string export decodes UTF-8. Workers handle blocking storage and waits; the event loop runs callbacks |
| Node portable/browser | Own JS preparation and UTF-8 request bytes. A remote server performs the pool copy | Own received bytes. Wasm-backed views add an explicit boundary copy when required; coarse extraction avoids a crossing per field | Use JS-native parsing when no Wasm result needs that copy. Browsers use a remote client and manage JS/Wasm lifetimes explicitly |

Python, Go, and C still need the proposed direct text writers. A standard
serializer can serve a fast path only when it preserves these value and hook
rules. Its input-classification work counts. Current binding reports describe
constraints such as Go-managed owners, Node workers, Python fallbacks, and Wasm
copies; one C timing cannot stand in for those paths.

Go view construction needs particular care. One proposal lets the validator fill
a Go-owned, pointer-free table of positions. When capacity runs out, it returns
a continuation state; Go grows the table and resumes without rescanning the whole
payload. This needs native-interface work and checks on continuation state.
Compare it with a Go-native reader before choosing. The earlier two-pass sizing
approach supplies a useful comparison and pays for both passes.

## Cover the common operations

| Operation | Work and behavior |
|---|---|
| Append native values or explicit JSON | Prepare and check before locking. Hold the writer lock for placement and publication. Return the chosen result after its required completion point |
| Follow newest | Use the newest address or saved next position. Recheck availability after notifications and bounded polling. Acquire and check each message once |
| Filter | Detect missing history first. Evaluate tags/predicates on the snapshot and discard rejected messages without full native conversion where possible |
| Replay, resume, or seek | Find the start with a checkpoint, then follow lengths. Apply the same result and expiration rules as live reading |
| Read a nested field or subtree | Acquire the stable message once. Use field positions and convert only requested values; count full checking and index construction |
| Read arrays | Iterate sequentially or extract a group of values. Avoid repeated searches and an FFI call for every element |
| Export JSON or native values | Reuse checked text where the requested ownership permits. Count the traversal and allocations for native conversion |
| Forward unchanged | Reuse local checked text and copy into the destination. Give the destination a fresh identity; revalidate at the remote boundary |
| Edit or retag | Build and publish a new preparation; copy unchanged spans where legal. Preserve the source owner |
| Carry bytes | Store base64 plus explicit type metadata. Decode when the caller asks for native bytes; count expansion and conversion |

Tiny messages do not define the whole workload. Complete web JSON bundles and
byte-heavy messages remain necessary evaluation cases. Source examples supply
no basis for invented overall task weights.

## Define ordering and completion consistently

Local and HTTP streams preserve order. A strict missing-history request reports
the missing range before filters hide it. Continue mode resumes from available
history. Cancellation ends waits and preserves the documented completed count.
Notifications tell readers to recheck state; bounded polling also discovers
commits. Slow readers cannot block ring reuse.

A remote append returns identity after the receiving pool reaches the requested
completion point. A timeout or disconnect can leave the outcome unknown. Clients
must not infer rollback or retry automatically. HTTP streams need explicit
status/errors and bounded buffering. Servers must bound per-subscriber copies.
UDP keeps its best-effort arrival, duplicate, and skip/progress rules.

Application messages and control envelopes use text. OS, TLS, HTTP/WebSocket,
and UDP framing retain their own representations and limits.

Fast completes after in-memory publication. Flush also requests the operating
system's file flush and reports its result. Both use the same publication and
validation rules. This design keeps the per-append choice and adds no pool-level
mode, companion journal, or power-loss protection.

Every language reports corruption consistently. Check the metadata and message
needed for the operation, return a clear error when they fail, and preserve the
file. Use a valid checkpoint fallback where the format already permits one.
The [corruption rules](technical-design.md#handle-a-corrupted-pool) distinguish
that behavior from normal expiration and missing fields.

## What adoption requires

Build complete paths, then measure the user's requested task. Exercise hooks,
value meanings, corruption errors, ownership, cancellation, and scheduling in every binding,
including portable Node and Go-owned acquisition. The research defines the
behavior we want and the costs we must count; implementation must supply the
measurements.
