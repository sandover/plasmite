# What happens to a value from caller to reader

**The candidate keeps one UTF-8 JSON message representation across storage and
transport. Language adapters choose the caller's requested result. A message's
storage address and its JSON field navigation remain separate concerns.**

This is a top-down proposed design, not implementation. The interface goal is
unchanged ordinary CLI workflows and small, simplifying API changes. Brandon
permits dropping Lite3 input/output modes if adoption proceeds. There is no
compatibility reader, conversion mode or migration project.

## Responsibilities

| Component | Responsibility |
|---|---|
| Language adapter | Native values/hooks, requested result, runtime lifetime, threading and errors |
| Shared core | Strict JSON/value validation, owned bytes, optional field positions, storage and message identity |
| Local pool | Serialize writers; allocate/retire records; publish complete messages; return independent snapshots |
| Client/server transport | Authenticate, frame and move messages; correlate replies; honor cancellation and transport delivery rules |
| Remote core | Perform the same publication/acquisition contract near its own pool |
| Operating system | Page cache, mappings, locks, scheduling, network buffering and durable flush operations |

The JavaScript variable name never travels. Its referenced value does. Neither a
C pointer nor a process's virtual address belongs in the file or wire protocol.

## Shared value and ownership behavior

Inputs are native values or explicitly identified JSON source. A native string
remains a string; it never implicitly requests parsing. Payload roots remain
objects. Candidate values support strings, arrays, objects, null, booleans,
exact i64 integers and finite binary64 numbers, including negative zero. Exact
u64 sequence/time identity lives in decimal strings outside ordinary payload
numbers. Bytes have a reserved metadata mapping; literal base64-looking strings
remain strings. `technical-design.md` defines the exact policy.

A prepared message owns independent, compact UTF-8. All user hooks and producer
errors happen before publication locks. Input getters/serializers run once,
not again when a destination buffer grows. Caller mutation after preparation
cannot change the message. A borrowed C input is legal only for the synchronous
call that creates that owned preparation; an explicitly checked immutable owner
can forward its existing text.

For the first candidate, preparation validates the complete encoded result once.
Native serialization and validation are separate passes. A later fused checked
writer may remove that pass only with equivalent checks and evidence. This
avoids claiming free validation from language serializers with differing rules.

Acquisition copies the selected payload under a shared pool lock, releases the
lock, then validates that independent snapshot once before exposing it. Frame
identity/bounds/header-checksum checks happen while the source is protected.
Body checksum and JSON validation follow the independent copy, outside the lock. The JSON
validator checks every value even when the reader later requests one field.
Corrupt bytes never become an ordinary user value. A view acquisition can build
byte-position entries during this pass; native/JSON-only requests need not retain
that index. Efficient fusion is implementation work still to measure.

Children retain the snapshot, so pool/stream/root closure and ring overwrite
cannot invalidate them. Mutable exports own copies. A retained child may retain
the whole message; document that cost. Checked-owner forwarding reuses validation
and UTF-8, then copies once into the destination pool. Native output creates only
the requested subtree; whole conversion walks the whole value.

## Anchor: a JavaScript object reaches Go on another machine

Assume direct remote publication to the receiver's pool, followed by a local Go
reader. A sender-side local pool is not required.

```mermaid
sequenceDiagram
    participant J as JavaScript caller
    participant A as JS adapter
    participant T as Network client and server
    participant P as Remote pool core
    participant G as Go reader
    J->>A: Publish referenced object
    A->>A: Traverse hooks; encode UTF-8; validate owned preparation
    A->>T: Message bytes and requested durability
    T->>P: Validate received request and prepare publication
    P->>P: Lock, retire as needed, write and commit, unlock
    P-->>T: Committed sequence and timestamp
    T-->>J: Requested receipt
    G->>P: Acquire sequence or follow position
    P-->>G: Independent checked snapshot
    G->>G: Read fields or decode requested Go result
```

| Stage | Computation and location | Ownership and copy cost |
|---|---|---|
| JS value traversal | JS runtime on sender; getters/toJSON/adapter policy | Native object remains caller-owned. Serialization makes an independent representation; no network variable lookup |
| String and encoding | JS adapter on sender | Initial candidate uses one lossless JSON string construction, then UTF-16-to-UTF-8 encoding into an owned byte buffer. Both are real allocations/passes |
| Preparation checks | Shared validator, sender native or portable core | One full validation pass. If the portable core needs Wasm memory, crossing into it copies bytes; a native addon may borrow a Buffer synchronously. Never hide this backend difference |
| Sending | Client and OS on sender | Retain preparation until send completes. Small protocol headers allocate separately. Kernel/TLS/network copies depend on backend; no zero-copy claim |
| Receiving | OS/server on remote host | Receive and framing buffers belong to server; enforce request bounds. Validate all newly received JSON once; sender proof does not cross a trust boundary |
| Publication | Remote core on server worker | Encode/validate outside writer lock. Copy prepared body once into mapped record; update storage metadata; flush if requested; unlock before notification |
| Reply | Remote server and JS adapter | Encode small exact identity receipt. A requested full receipt reuses checked prepared text but still creates its requested JS result |
| Go acquisition | Go adapter and local core on remote host | Copy payload into Go-owned storage under read lock, then check snapshot. Foreign calls borrow pinned Go bytes only synchronously; no retained Go pointer in C |
| Go result | Go adapter | Selected strings receive owned Go strings; scalars convert individually. Typed decode visits requested fields. Whole `map`/struct materialization allocates and traverses its requested data |

For a view-only Go consumer, the major payload movements are JS string creation,
UTF-8 encoding, backend-specific boundary copies, network receive buffering,
one pool write, and one Go snapshot. Requested native strings add their own
copies. Network/kernel/TLS counts remain backend-specific; instrument them in
implementation rather than turning this ledger into an invented fixed total.
The server can adopt its receive buffer as preparation if immutable lifetime and
validation permit it. Otherwise it pays a separate isolation copy.

A local-pool relay adds a sender pool write and an independent sender snapshot
before network transmission. It forwards checked JSON without decoding/reencoding
it. A remote Go client instead receives bytes through its own client/server path;
it must not pretend it has a direct mapping of the other machine's pool.

## Result control and small API changes

Keep each binding's primary append/get/tail spelling and familiar ordinary native
results. Keep existing explicit view, JSON and small-receipt operations where
they save work; eliminate Lite3-specific constructors/exports/alignment claims.
Do not add a codec selector. API spelling is a proposal for review, not a frozen
new surface. Stable-view APIs remain available where callers want selective work.

| Requested result | Work the adapter promises |
|---|---|
| Sequence/time receipt | Small exact identity only; no native payload tree |
| Complete native receipt | Materialize the committed prepared value; charge traversal/allocation |
| JSON bytes/text | Copy or owner-retaining borrow as that language explicitly supports; no full native tree |
| View | Checked immutable UTF-8 plus reader-local positions; values decode on access |
| Typed/subtree result | Traverse/allocate only requested conversion; borrowed Rust/C spans retain owner |

An append can return a view sharing the producer's preparation with the newly
assigned identity; it need not read the pool back. An ordinary independent native
receipt must remain isolated from the producer input. Default native receipts
have their real conversion cost; efficient identity-only receipts remain explicit.

## Language-by-operation ledger

Every row follows the same publication and snapshot contract. Foreign function
interface (FFI) means a call between the adapter and shared native core.

| Language | Native preparation | Local publication and waiting | Selected/typed result | Full native/JSON result |
|---|---|---|---|---|
| Python | Walk supported Python values under declared hooks; construct lossless JSON UTF-8; bytes map explicitly; validate | Synchronous FFI borrows preparation. Release GIL for blocking core I/O/waits only after retaining handles; cancel/close cannot free an active call | Views retain owner; return requested Python scalars/strings. Keep user conversions outside locks | Python dict/list conversion walks requested subtree. JSON output uses bytes or an explicit UTF-8 string conversion |
| Rust | Serde-style traversal with finite/exact-number checks; produce owned UTF-8; validate | Synchronous core call; retain preparation for receipt. Blocking I/O stays outside async executor threads unless explicitly scheduled | Borrowed `&str`/byte slices tie to snapshot; escaped strings require decoded storage; typed decode visits fields | Deserialize requested type or Value explicitly. JSON bytes can borrow checked owner; owned export copies |
| Go | Traverse values with declared tags/hooks; preserve i64, negative zero and bytes; UTF-8 preparation; validate | Go-owned buffers. Pin only across synchronous cgo calls; retain with runtime lifetime rules. Blocking/context-aware operations must support cancellation | Offset-only proof in managed storage; scoped C borrows. Strings copy to final Go strings; typed destination avoids intermediate map | Explicit Decode builds requested destination. JSON bytes can copy safely; no ordinary per-message Close requirement |
| C | Caller supplies explicit native builder/JSON span; core creates immutable UTF-8; validate | Retain/release handles; synchronous borrows with lengths; pool lock never encloses user callbacks | Tagged scalar/span reads; sequential/coarse APIs avoid allocating each child. Borrow ends with owner release | Owned output buffer and explicit free; raw JSON export avoids a native object tree |
| Node JS | Lossless encoder handles BigInt, -0, hooks, holes/undefined policy before mutation; UTF-8 Buffer; validate | Native addon schedules blocking storage/waits on workers; JS event loop handles callbacks. Retain Buffer/handle until completion | View property reads are synchronous against owned bytes; selected conversions copy JS strings; no storage I/O in property getters | JSON.parse requires exact-number reviver for large i64. Normal native result allocates object graph. JSON string export decodes UTF-8 |
| Portable/browser JS | Same semantics in JS + portable core; own JS and Wasm lifetimes | Browser uses remote client, not local mmap. Copy into/out of Wasm only when its parser/view backend requires it; measure each copy | Avoid per-field JS/Wasm copying by coarse extraction; retain underlying owned bytes | Native parsing can use JS directly after full checks; no mandatory Wasm roundtrip for unchanged forwarding |

These are proposed adapter responsibilities, not claims all optimized codecs
already exist. Current `bindings/{python,go,node}`, `src/view/`, and their pinned
performance reports establish implementation constraints. For example current
Go managed owners, Python native versus fallback behavior, Node worker waits and
portable Wasm copies cannot collapse into one generic C timing.

## Census coverage and retained work

| Operation | Preparation | Storage/transport | Consumption |
|---|---|---|---|
| Native/explicit JSON append | Serialize native once, or compact/validate explicit JSON; reject errors first | Writer lock covers placement, retirement and publication; receipt after requested durability | Identity, shared checked view or requested independent native receipt |
| Follow newest | None | Header/newest pointer or saved forward cursor; notification is hint plus bounded polling | Acquire/check once, tags then requested result; no lookup per next message |
| Filter accept/reject | None | Preserve acquire/check boundary even for rejected messages | Tags/predicate operate on snapshot; discard without whole native conversion when possible |
| Replay/resume/history | None | One checkpoint seek, then sequential lengths; defined expiration/gap behavior | Same requested-result path as live messages |
| Nested scalar/subtree | None | Acquire whole stable message once | Positions navigate; decode requested values. Index build and full validation count |
| Arrays | None | One owner | Sequential iteration and coarse extraction; avoid repeated key searches and FFI per element |
| Full JSON/native/typed | None | Independent owner as required | JSON reuse versus real conversion remain distinct measured jobs |
| Unchanged relay | Checked text proof reusable locally | One destination copy; network receiver revalidates | Fresh destination identity, unchanged application value |
| Edit/retag once | Construct new preparation, copying unchanged spans where legal | Publish a new message | Source owner remains unchanged |
| Binary | Encode bytes under explicit metadata mapping | Base64 text travels and occupies pool | Decode only when native bytes requested; account for large-byte overhead |

Native byte-heavy cases and complete web bundles remain first-class. Source
recipes do not justify synthetic overall weights or assuming every message tiny.

## Transport and scheduling behavior

Local and HTTP stream delivery remain ordered. Strict gap requests report missing
history before filters hide it; continue mode resumes from available history.
Cancellation releases worker waits and returns the documented completed count.
A notification wakes work but does not prove publication; readers recheck state.
No reader acknowledgement delays ring overwrite. Slow consumers can fall behind.

Remote publication returns identity only after the receiving pool commits and
performs requested Flush. A timeout/disconnect after publication is an unknown
outcome, not proof of rollback; never retry automatically without an explicit
application policy. HTTP streams require ordinary status/error frames and bounded
buffering. No server creates unbounded per-subscriber message copies. Existing
UDP remains best-effort with arrival order, duplicates and explicit skip/progress
rules; it cannot acquire reliable acknowledgements by switching to JSON text.
Application envelopes/control messages use text; OS, TLS, HTTP/WebSocket and UDP
framing keep their transport-specific representation and limits.

## Decisions and remaining proof

Chosen: native or explicit JSON input, result-driven adapters, independent owners,
one canonical textual payload, cooperating file locks, per-boundary checks, no
compatibility layer, ordinary CLI unchanged except removed Lite3 modes.
No code implements these proposed paths in this task. Adoption still requires
complete-path measurements and hooks/lifetime/cancellation/error conformance in
all supported bindings, including Node portable and Go managed acquisition.

## Mandatory local movements by language

This ledger counts whole-payload movements, not tiny descriptors or scalar
outputs. Allocator growth and implementation scratch space require measurement.

| Adapter | Preparation representation | Publication | Independent acquisition | Requested output |
|---|---|---|---|---|
| Python native | One private UTF-8 builder buffer from direct native traversal; no intermediate Python dict clone in the target writer | Core borrows that immutable buffer, one mapped-record copy | One owned snapshot; native extension retains it without a full Python bytes copy | Requested strings/native containers allocate; JSON bytes export copies unless an explicit owning readonly buffer suffices |
| Rust | Vec-backed UTF-8 preparation | Borrow Vec to core; one mapped-record copy | One owned byte snapshot | Borrowed spans tie to owner; owned strings/Vec/native values copy on request |
| Go | Go-owned UTF-8 preparation | Pin for synchronous call; one mapped-record copy | Fill a Go-owned destination directly under lock; no C buffer followed by GoBytes | Requested Go strings/native destination allocate; no C-owned ordinary owner/finalizer |
| C | Core-owned preparation from a builder or isolated input | Borrow owned bytes; one mapped-record copy | One owner allocation plus payload copy | Borrowed spans need no copy; mutable/full JSON output allocates |
| Node native | Private JS string plus owned UTF-8 Buffer for the initial candidate | Retain private Buffer over worker call; borrow it, one mapped-record copy | One native-owned snapshot retained by JS owner | JS strings/native results allocate; no binary decode step for raw text forwarding |
| Node portable | Private JS preparation; encode UTF-8 | Remote request owns bytes; server performs destination copy | Remote client owns receive snapshot | Wasm views add an explicit boundary copy; JS-native parse avoids that when no Wasm result is requested |

The direct Python/Go/C text writers are required new adapter work, not already
measured implementations. A strict Go writer must reject invalid UTF-8 before a
standard serializer can replace it; it must preserve declared tags/hooks once.
Node byte handling must inspect the native byte value before a generic toJSON
hook changes it. A fast path using standard serializers is valid only with the
same observable value/hook policy, and its classification work must count.

Go view construction needs a Go-owned, pointer-free position arena. A proposed
coarse validator/index call fills caller storage and can return a resumable
position/stack when capacity grows, without retaining Go pointers. Go grows only
the index and resumes; it does not rescan the full payload. This requires shared
core ABI work and validation of continuation state. If that complexity fails to
repay itself, compare a Go-native reader implementation of the same contract.
Do not substitute the earlier two-pass exact-sizing control and call its cost
free. Selection of this Go construction mechanism remains an implementation-risk
item for adoption, with no promised allocation count or current timing claim.

Preparation's body checksum adds a pass unless fused with validation. Acquisition
checks the copied body checksum and strict JSON; those passes also count unless
fused. The design intentionally exposes these costs. Claims of a single pass
must follow from the built implementation, not from grouping two operations in
one diagram box.

## Concrete native input policy

A traversal snapshots each value when it visits it; it does not promise an atomic
snapshot of a mutable application object graph. User code runs before the pool
lock. Invoke each applicable hook/getter once per occurrence in that traversal,
never again because the output buffer grows. A repeated reference can occur at
two paths and therefore be visited twice; cycles fail before publication.

| Adapter | Native input rule for this candidate |
|---|---|
| Python | Support str, bool, None, checked int/float, exact dict with string keys, list/tuple, dataclass fields, and bytes-like values. Dataclass fields follow declared order; tuples become arrays. Reject unsupported custom classes/containers instead of guessing iterator or repr behavior. Caller can supply explicit JSON for another serializer. Snapshot bytearray/memoryview contents before releasing caller control. |
| Rust | Respect Serde Serialize once per occurrence, including explicit byte serialization; reject non-string map keys, out-of-range integers and nonfinite reals. Custom serialization returns ordinary candidate values, not trusted prevalidated bytes. |
| Go | Respect exported fields, json tags, omission rules and MarshalJSON/MarshalText hooks with declared standard ordering; validate hook-produced JSON completely. Nil map/slice/pointer/interface becomes null (and fails if used as the required object root). Non-nil []byte is bytes, nil []byte is null. Reject invalid UTF-8 source strings instead of silently replacing them. |
| Node/browser JS | Support JSON.stringify-style toJSON/getter traversal for ordinary objects/arrays, except native Buffer/Uint8Array receive byte handling before toJSON erases that type. BigInt must fit i64. Reject nonfinite numbers; preserve -0. Undefined/function/symbol object members are omitted and array entries/holes become null; unsupported top-level payloads fail. Reject cycles and unpaired surrogate strings. |
| C | Builder values carry explicit kinds and lengths. Null, empty string, empty bytes and absent field stay distinct. A null byte pointer with length zero can represent empty bytes when the kind is bytes; nonzero length requires readable data. No implicit arbitrary pointer/object serialization exists. |

These policies preserve the shared value domain while respecting explicit
language hooks. They are proposed simplifications, not a promise of byte-for-byte
agreement between unrelated native serializers. Given the same candidate value,
all readers must agree on its meaning. Cross-platform conformance must exercise
this table before a backend implementation can replace current bindings.
