# Make the complete message journey fast

Plasmite should do the work that gets the caller's value to the reader's requested
result, and keep that work out of the shared pool lock whenever possible. Text makes
several useful shortcuts possible: checked writers, direct JSON forwarding, selective
decoding, and native runtime parsers. The design must choose those paths before it
commits to one representation inside every adapter.

This study records the reasoning that led to the focused experiments. The
[experiment decisions](preflight-results.md) now settle those choices, and the
[technical design](technical-design.md) defines the selected file format. Comparisons
and candidate language below explain what we tested; they do not leave those decisions
open. The work changes no production runtime. Adoption remains open.

## Follow the value and the requested result

Suppose JavaScript sends `{sensor: "kitchen", reading: 21.5}` to a remote pool, and
a local Go reader wants `reading`. The useful work follows this route:

```text
JavaScript object
    → independent, checked UTF-8 message
    → network request
    → receiving server's checked message
    → pool record
    → Go-owned snapshot
    → number 21.5
```

Each arrow raises two questions: who owns these bytes, and what new work does the next
component require? A module boundary alone gives us no reason to parse, copy, or
rebuild the value. The network introduces a new input boundary that needs checking.
The pool introduces shared, reusable memory that needs a stable snapshot. Finding one
number requires neither a Go map nor a complete tree of positions.

Start with the result the caller requests:

| User's task | Recommended path | Work to avoid |
|---|---|---|
| Create an event and receive its identity | Check while encoding; append; return sequence and time | Convert the payload back into native values or read it from the pool again |
| Read two fields from a web response | Copy and check the whole message; retain selected positions and decode those fields | Build every container or a hash table for every object |
| Convert the whole message into a language object | Acquire checked bytes; use the best complete decoder for that language | Build a generic view index that the decoder immediately discards |
| Export JSON | Acquire checked bytes; return a suitable borrow or final copy | Parse into native values and stringify them again |
| Forward unchanged | Reuse the immutable checked body and its body checksum | Decode, encode, and locally validate the same owner again |
| Follow a stream | Save the next record position; park while empty | Search the directory on every message or occupy a worker while idle |
| Resume by sequence | Find one checkpoint, then walk forward | Repeat historical lookup after reaching the requested position |
| Sum a numeric array | Decode or traverse the array in one loop or coarse call | Cross a language boundary for each element |
| Retag a large message | Rebuild changed metadata and reuse unchanged data spans where worthwhile | Construct a native copy of the data |
| Carry bytes | Encode base64 once; decode only for a native byte result | Decode and re-encode during forwarding or validation |

These tasks come from the [producer–consumer census](/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md)
and [usage anatomy](/Users/brandonharvey/src/lite3/docs/usage-anatomy.md). They define useful
cases, not production percentages. Tiny events, nested web bundles, wide objects,
array-heavy documents, and large byte payloads need separate results.

## Distinguish necessary work from an implementation choice

A producer starting with a native object must visit its values and emit bytes. A
producer starting with JSON must check those bytes against Plasmite's rules. When
native values pass through a checked writer, the writer can enforce syntax, types,
depth, and numeric limits as it emits them. It need not parse its own output again.

Raw fragments from hooks still need checking. A Rust raw JSON value or a Go
`MarshalJSON` result can contain syntactically valid JSON that exceeds Plasmite's
integer or depth limits. Checking that fragment during insertion preserves the proof
for the complete message. Resizing the output must never rerun a getter or hook.

The proof belongs to the immutable owner. Passing that owner from an adapter to the
core does not create new uncertainty about its contents. Receiving bytes over HTTP,
reading a pool snapshot, or accepting a mutable caller buffer does. Keep this distinction
internal; a public "trust me" flag cannot establish it.

A pool write copies the body into shared storage. A stable local snapshot copies it
out before the ring can overwrite it. Under the current contract, every acquisition
then checks the complete body before exposing values, including values in unrequested
fields and discarded duplicate occurrences. Selective reading saves allocations and
conversion; it does not eliminate that full scan. Filtering out a message does not
silently relax the checking rule.

Network stacks, TLS, and language strings add their own movement and encoding. We
should count each actual copy rather than claim zero copy for the whole system.
Compare whole-task time, CPU across participants, allocations, retained memory, and
tail latency. Fewer passes can still lose to a faster built-in parser.

## Choose how much indexing each result needs

An index records where values lie in the text. It need not contain native strings,
numbers, maps, or lists. Even so, constructing an index for every token costs time and
memory, especially for large numeric arrays.

For a known set of paths, the validator can retain only the matching spans while it
checks the whole message. It must continue through later duplicate names and retain the
last winning value. It must also apply type metadata to the final result. Group path
requests so one scan can resolve several fields in the same object.

A general view serves callers whose future paths we do not know. Start by comparing
a compact structural position table with scanning checked text on demand. Sequential
iteration should advance through the text or positions once. Repeated object lookup
may justify an object-local accelerator, but an eager hash table on every object needs
evidence. Persistent tries and B-trees contribute little to an immutable snapshot that
we create once, read a few times, and discard.

For full native results, skip the general view table. A direct typed decoder can avoid
an intermediate generic map. A runtime's native parser may still beat a custom decoder,
even with a separate validation pass. User decoding hooks require special care: no
hook should observe a value from a message whose later bytes fail validation. A private
built-in materializer can sometimes construct a tentative result and discard it on
failure; invoking arbitrary user code changes that reasoning.

Validation alone does not make a standard decoder produce our result semantics.
For example, `{"options":{"x":1},"options":{"y":2}}` means that the winning
`options` object contains only `y`. A typed decoder that merges both objects, or rejects
the duplicate outright, needs an adapter. Go's
[Unmarshal contract](https://pkg.go.dev/encoding/json#Unmarshal) explicitly permits
merging later duplicate values into earlier ones for some destination types. Compare
the full last-winner path, including any duplicate-position metadata or selected-span
decoding it needs. Do not strip duplicates without checking discarded values first.

Likewise, an ordinary JSON parser returns a base64 string where `meta.types` requires
native bytes. Count locating the marked values and decoding them. Exact integers,
negative zero, duplicate winners, and marked bytes belong in every decoder comparison;
a fast syntax-only or string-only result cannot stand in for that job.

[simdjson's On-Demand API](https://github.com/simdjson/simdjson/blob/master/doc/basics.md)
offers useful examples of forward traversal, raw spans, and grouped field selection.
Its lazy operations do not all validate unused values; minification alone also does not
validate JSON. Using its techniques or implementation would still require Plasmite's
complete value checks.

## Rust: write and decode the requested type directly

Use one Serde traversal into an owned UTF-8 buffer. Enforce the common rules in the
writer, including the enclosing message's depth. Record byte-type metadata as bytes
arrive. A prepared message can lend that buffer to append and reuse it for a returned
view or unchanged forward.

On reading, own one snapshot. Borrow unescaped strings and raw subtrees when the
requested Rust type permits; allocate decoded storage for escaped strings. Decode
directly into the requested type rather than through `serde_json::Value`. Build a
`Value` only when the caller asks for one.

Serde JSON's [RawValue](https://docs.rs/serde_json/latest/serde_json/value/struct.RawValue.html)
demonstrates borrowing and forwarding a JSON span without a native tree. Its syntax
guarantee does not establish Plasmite's full value policy. Reuse the technique after
the appropriate checks.

The important comparison is direct typed decoding versus validation followed by
`serde_json` plus the required duplicate-winner and byte-type handling. A derived
Serde struct can reject duplicate fields, so merely passing checked raw text to it
does not implement our contract. Serde's [generated struct decoder](https://github.com/serde-rs/serde/blob/master/serde_derive/src/de/struct_.rs)
shows that check. Plasmite's existing custom deserializer instead resolves winners
before presenting entries to Serde. A custom deserializer adds maintenance obligations;
one fewer scan alone does not justify it. Keep blocking pool calls off async executor
threads and count any executor handoff in complete remote or async jobs.

## Go: minimize crossings without surrendering Go ownership

Keep prepared and acquired bytes in the Go heap. Let the core fill an acquired buffer
during a synchronous cgo call, Go's bridge to C, then release the pool lock before validation and
conversion. Native code must retain no Go pointer. Ordinary messages need neither
`Close` nor finalizers.

The existing [Go measurements](../../performance/language-boundary-results/owned-views/go/README.md#sizing-and-copy-controls)
show why copy counts alone mislead. Reading into an initial 1 KiB buffer took 844 ns
for a small message. Querying the exact size first took 1,292 ns while saving 448 Go
bytes. Those results describe Lite3 paths on the recorded host. They establish a useful
question for text: does an extra call save enough memory to justify its latency?

Start with a small initial buffer and a non-consuming capacity retry. Measure slack
retained by many small messages as well as occasional large-message growth. Return
small native metadata by value where that avoids escaping Go output variables. Use
one call for several selectors or an array, rather than one cgo call per value.

Before designing a resumable position-table ABI, compare a Go-native text reader with
a native reader filling a Go-owned table. The latter needs rules for table growth and
parser state. The former avoids those foreign calls and can directly assign typed Go
fields. Neither should first construct a generic map for a partial struct.

Go now offers a relevant standard-library candidate: `encoding/json/jsontext` separates
token processing from Go value mapping, and `encoding/json/v2` supports streaming hooks.
The Go project [announced stable availability in Go 1.27](https://go.dev/blog/jsonv2).
This repo declares Go 1.22. Choose the minimum toolchain explicitly before relying on
the new packages. Their defaults for duplicates, nil containers, and omission differ
from the proposed contract; adopting the library does not choose those semantics.

Keep ordinary extracted strings independent initially. A string borrowing an immutable
Go buffer could save a copy, but it would retain the whole message and require a
careful no-mutable-alias rule. That tradeoff needs a concrete workload before an unsafe
string conversion or an additional public ownership mode earns its place.

## Python: keep native traversal coarse and use its result once

A native extension can walk exact dicts, lists, tuples, declared dataclass fields,
strings, and bytes directly. It can borrow a string's cached UTF-8 representation
while the source stays alive, append escaped output to one private buffer, and enforce
the contract as it writes. Snapshot mutable bytes-like inputs. Avoid cloning a dict or
calling Python/ctypes once per emitted token.

Keep Python's global interpreter lock while visiting Python values and running any
allowed Python behavior. Retain the relevant owners before releasing it for storage,
network waits, or reader waits. Moving native traversal to a worker without accounting
for the lock does not make it parallel.

For sparse views, return several scalars or final strings from one native call. For
full native results, compare direct object construction in native code with checked text followed by
`json.loads`. The standard decoder has optimized machinery, but its ordinary accepted
domain differs from ours; the [Python JSON documentation](https://docs.python.org/3/library/json.html)
describes nonfinite values, large integers, and Unicode behavior. Full validation and
explicit byte conversion remain part of the complete task.

An ordinary Python `bytes` export normally needs a final copy from a foreign owner.
An owning read-only buffer can avoid that copy for callers who use the buffer protocol.
Do not label the ordinary export zero copy or force a memoryview on callers for a
benchmark win. Avoid temporary child wrappers when the user requests a whole native
list or dict.

## JavaScript: preserve meaning before chasing stringify speed

The obvious path is `JSON.stringify`, UTF-8 encoding, append, then `JSON.parse` at the
reader. Native runtimes optimize this path heavily. V8's
[stringifier work](https://v8.dev/blog/json-stringify) uses specialized paths, different
internal string representations, and fast escaping. A hand-written JavaScript encoder
must beat that complete path, including any classification work it needs.

Our input contract adds constraints that ordinary stringify cannot establish:

| Source value | Ordinary stringify behavior | Plasmite requirement |
|---|---|---|
| Negative zero | Emits `0` | Preserve its sign |
| Nonfinite number | Emits `null` | Reject it |
| BigInt | Throws without custom handling | Accept signed 64-bit values |
| Buffer | Its `toJSON` can produce an ordinary object | Recognize native bytes first |
| Unpaired surrogate | Can emit an escape | Reject it |

Validating the output cannot recover a fact the stringifier already erased. A prewalk
can also double traversal or run getters twice. A replacer runs after applicable
`toJSON` behavior, so it does not automatically solve the byte case. Re-reading the
parent property can invoke a getter again.

Newer JavaScript facilities make the native-runtime candidate more useful. The
[ECMAScript JSON specification](https://tc39.es/ecma262/multipage/structured-data.html#sec-json.rawjson)
defines `JSON.rawJSON` for emitting an exact primitive token and gives parse revivers
access to a primitive's original `context.source`. A normalizer could use raw tokens
for signed BigInts and negative zero. A reader could recover an exact integer from its
source text. Both still need our full checks and byte handling.

A tiny semantic probe on this host's Node v26.13.0 confirmed this output:

```javascript
JSON.stringify({n: JSON.rawJSON("9007199254740993"), z: JSON.rawJSON("-0.0")})
// {"n":9007199254740993,"z":-0.0}
```

A source-aware reviver recovered the exact BigInt and negative zero. This probe checks
two primitive behaviors, not a producer implementation or its speed. Verify the
selected Node/browser minimums explicitly. Include reviver callbacks, source tracking,
raw-token wrappers, and normalized-graph memory in the comparison. Do not assume the
stringifier's fastest path handles every added feature equally well.

Compare two honest native-input candidates: a checked emitter that visits source
occurrences once, and a once-only normalization step followed by the native stringifier.
Count the normalized graph, string allocation, UTF-8 encoding, hooks, and byte handling.
Also measure explicit JSON input separately. Do not introduce a relaxed mode that
quietly changes source meaning to make the numbers look better.

Run getters and hooks on the calling JavaScript thread. A worker cannot borrow an
ordinary JS object as an immutable native graph. Structured cloning adds work and can
change behavior. Finish an independent UTF-8 message before scheduling blocking local
append on a worker. Retain its private owner until the call finishes.

At the reader, sparse native-addon views can avoid decoding the entire UTF-8 message
into a JavaScript string. Whole-object results should compare native parsing against
custom conversion. Ordinary `JSON.parse` alone rounds integers outside its exact Number
range; exact integer handling remains necessary, including in the browser UI. Extract
numeric arrays in groups rather than making one addon call per element.

Portable Node and browsers need the same meanings. They need not take a detour through
WebAssembly when the caller only wants a native JS result. A Wasm view must justify its
input copy and retained memory with the work it saves. Avoid retaining both complete
JS and Wasm representations when only one serves the requested result.

## C: make lifetime and bulk work explicit

Use explicit builder kinds and lengths. A checked builder can create valid text as it
accepts tokens; a raw caller span needs checking and independent ownership before an
asynchronous operation can outlive the call.

Acquired messages own one snapshot. Tagged scalars and borrowed spans refer to that
owner. Provide sequential iteration and coarse selection so a caller can read several
fields or an array without allocating a child handle for every value. Escaped strings
and decoded bytes need storage somewhere; borrowed raw JSON spans do not remove that
cost. Keep retain/release and matching free operations clear at the public interface.

## Keep transports and replies on the same direct path

An HTTP receiver should own the request bytes and validate their body spans. Parsing
into a generic server object and serializing it again wastes the advantage of text.
Reuse a checked received buffer when its lifetime and size make that sensible. Copying
a 63-byte body out of a much larger receive allocation can save retained memory.

Reuse HTTP connections for steady streams and count cold connection/TLS setup
separately. Measure remote paths with representative network delay as well as on
localhost: a saved parser microsecond has a different value when a network round trip
dominates. Measure one-shot CLI startup separately from an already-running producer.

The server's append returns identity plus access to its prepared owner. A reply can
emit a small identity envelope around existing metadata and data spans. It needs no
pool readback. A sender asking only for identity should receive a small result.

The API's default append result deserves an explicit decision. Returning a full native
message can force the producer's object through object → text → object even when it
only needs the sequence. Preserve useful explicit result choices and compare familiar
default behavior with a small receipt before freezing the API. Avoid a hidden lazy
cache that keeps a mutable native object and immutable text with unclear authority.

Retagging changes metadata while preserving the payload. Begin with a straightforward
new body built from checked spans. If large-payload retagging matters, compare a small
fixed number of source spans that append copies directly into the destination record.
Count checksum work and buffer lifetimes. A general rope, scatter/gather framework,
or checksum-combination layer needs evidence beyond saving one illustrative copy.

HTTP buffering must remain bounded per reader. UDP still obeys its datagram size and
best-effort delivery rules; text and base64 can reach that limit sooner. Do not hide a
transport-limit change behind a codec comparison. JSON/YAML CLI presentation, pipe
flushing, and exact-number formatting belong in measured end-to-end jobs too.

## Make the shared storage work proportional to the job

### Keep lock time short and account for handoffs

Prepare, validate, compute body checksums, and run user code outside the writer lock.
On reading, copy under the shared lock and validate afterward. Fusing checksum and
copy sounds attractive, but it can lengthen the lock or lose to an optimized memory
copy. Measure the complete competing producer–consumer pair before choosing it.

The existing [Python investigation](../../performance/language-boundary-results/owned-views/python/README.md)
found that a faster producer could reduce small-message throughput. A tiny diagnostic
delay outside the lock improved throughput by changing lock handoffs. That result
argues for measuring scheduling and contention; it does not recommend production sleeps.

Use existing explicit batches to amortize calls and lock acquisition. Wait for the
first message, then take available messages up to count and byte limits; do not wait
to fill a batch. Check fairness and 99th-percentile latency alongside throughput. Every additional
reader adds snapshot copying and checking, so test several independent readers.

Idle followers must park without exhausting workers. The
[existing Node results](../../performance/language-interfaces.md) show large latency
improvements from removing idle waits from shared workers. Preserve that property in
the text cutover, including cancellation and unrelated filesystem/DNS activity.

### Reduce fixed metadata before adding caches

The initial candidate checked two 1,024-byte controls when reading state. That is
2 KiB of checksummed metadata before a 63-byte event. Direct parsing of fixed ASCII
fields can avoid a temporary JSON tree, and smaller records can reduce the scan itself.

The control's current fields fit in 228 compact JSON bytes, or 229 with LF. A 256-byte
control therefore merits an early comparison with the 1,024-byte baseline. It keeps
the same fields and checks. Changing it also changes geometry and example addresses,
so make that decision before regenerating the guide and conformance fixtures.

The message header offers another candidate. Its 12-byte `,"state":"C"` member helps
inspection, but publication already requires valid controls, bounds, and checksums.
Explore whether those rules also suffice during ordinary process interruption without
the state byte. For the example body:

```text
Body:   {"meta":{"tags":[]},"data":{"sensor":"kitchen","reading":21.5}}
Length: 63 UTF-8 bytes

Initial 192-byte prefix: round_up_64(192 + 63 + 2) = 320 bytes
Selected 180-byte prefix: round_up_64(180 + 63 + 2) = 256 bytes
```

That candidate saves 20% of this record's allocation. Arithmetic establishes the space
difference, not a speedup or a correctness proof. Keep the state rule until an explicit
contract review establishes ordinary interruption behavior and the guide remains clear.
The focused review and interruption model now support that removal; the selected
contract uses the state-free prefix.
Do not add recovery machinery to make the smaller header possible.

### Clear only the expired bytes the new record leaves behind

The earlier baseline clears every retired record, clears a skipped suffix on wrap, then writes
the new record. Those spans can overlap substantially. The final file only requires
whitespace in expired bytes that the new record does not replace.

Let D contain the retired spans and skipped suffix, and N contain the new record.
Clear D outside N, then write all of N, including its padding. Retire the required
history before modifying those bytes, as the publication rules already require.

In the original 16 KiB wrap example used by the memory-store capsule,
the ring holds 5,888 bytes and the new record needs 4,096. A literal implementation
could clear 5,888 bytes of retired records, clear the 3,328-byte suffix again, then
write 4,096 bytes: 13,312 bytes of stores. Clearing the 1,792 uncovered bytes and
writing the new record takes 5,888. Both produce the same final contents. A few
interval calculations suffice; no allocator or background process needs to change.

A small message replacing a very large old one still has to clear the uncovered old
contents to keep normal whole-file JSON inspection usable. Measure that mixed-size
case explicitly. Average event throughput can hide its worst append latency.

### Preserve prompt wakeups without hidden binary metadata

Removing the mapped binary progress word can lose an existing fast wakeup path. A
correct polling fallback alone does not preserve its latency or CPU cost. Resolve
notification behavior before freezing the text layout and thread model.

Compare existing suitable OS notifications with a small, aligned ASCII wake hint if
the platform supports shared address waits. A machine word can contain ASCII digits;
the kernel compares bits rather than interpreting the file's data format. Such a hint
would prompt a control check and carry no authority over retained history.

This idea still needs an ordinary concurrency proof: atomic updates, alignment,
compare-before-wait, broadcast behavior, wrap, and no bulk write racing with the atomic
word. Waiting on whichever alternate control happens to be current does not establish
that protocol. Linux [futex](https://man7.org/linux/man-pages/man2/futex.2.html) uses an
aligned 32-bit word and supports process-shared mappings. Windows
[WaitOnAddress](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitonaddress)
only supplies same-process wakeups; it cannot substitute for that cross-process path.
The current macOS bridge uses a shared-address wait. Count platform differences rather
than treating a named primitive as a portable solution.

Choose the simplest measured mechanism. Add no reader registry, acknowledgement
protocol, or busy-wait loop. Keep polling as a correctness fallback and report its
actual empty-wait latency. This study proposes an investigation, not an additional
concurrency subsystem.

## Account for large messages and bytes throughout

Base64 needs `4 * ceil(n/3)` bytes. Emit it directly into the prepared body and record
the marker. Validate its canonical spelling without decoding and re-encoding it.
Decode once when native bytes are requested. Unchanged forwarding keeps the encoded
form. Reject an impossible-to-fit known byte length before building its huge encoding.

Track peak memory: source bytes, encoded body, network buffers, pool pages, snapshot,
index, and native result can coexist. A retained child keeps the entire snapshot alive;
a buffer's spare capacity can cost more than its useful bytes. Runtime allocation
counters alone omit foreign allocations and mappings.

For large pools, measure both data already in memory and first access that makes the
OS bring pages into memory. Sequential copying, page faults,
memory bandwidth, and multiple readers can dominate parser improvements. Keep historical
index experiments tied to actual lookup frequency and pool size. The saved-position
follow path should not pay for a larger directory or extra pointer chasing on each event.

## Resolve the consequential choices before implementation

The [focused experiment report](preflight-results.md) records the completed comparisons
and selected initial paths. The table below preserves the questions this study posed.

The strongest initial decisions need no new framework: checked writers, immutable
proof ownership, result-specific decoding, prepared-owner replies, coarse language
calls, short locks, saved read positions, and clearing only uncovered expired bytes.
Implementers should carry these through the whole journey rather than optimize each
module in isolation.

Run small discriminating experiments for the remaining choices before the contract
task freezes APIs and layout:

| Question | Smallest useful comparison | Decision it informs |
|---|---|---|
| How should JS create a checked message? | Once-only checked emitter versus normalization plus native stringify, including hooks, exact numbers, Unicode, and bytes | Producer algorithm and its ownership cost |
| How should Go validate and select? | Go-native text reader versus coarse native calls; include small-buffer growth | Minimum Go version and the need for any table-growth ABI |
| What should readers build? | Same checked input → selected spans, general positions, or direct native/typed result; include a large numeric array | Result paths and default index extent |
| What should append return by default? | Producer needs identity versus complete returned message; include native → append → selected read | API result shape and unnecessary producer conversion |
| How much fixed file metadata pays for itself? | 256/1,024-byte controls; review state-bearing/state-free headers under the same publication contract | Selected constants and record fields |
| How should empty readers wait? | Cross-process wake latency and CPU under many idle followers, on supported platforms | Notification mechanism and worker use |
| Does ring work dominate? | Normal append, wrap, and a small record expiring a large record, including an active reader | Clearing strategy, lock time, and mixed-size latency |
| Does forwarding retain too much? | HTTP receipt and unchanged large forward with actual owners; count copies and live capacity | Whether a copy or an owner transfer wins |

Use the smallest fixtures that expose each decision, then verify the choice on a
realistic web bundle and a large/byte-heavy case. A prototype may answer a question;
it does not become a second production backend. Keep independent dimensions separate
rather than build a factorial benchmark program. Reuse existing valid evidence where
it resolves the same question.

For decoder comparisons, include duplicate scalars and duplicate ancestor objects,
marked bytes beside identical unmarked strings, and user decode hooks. Count any
winner selection, byte conversion, or rewritten input a standard decoder needs.

Record inputs, outputs, validation rules, copies, crossings, lock scope, and participant
CPU for each comparison. Report time and memory separately. Establish thresholds from
the cost the proposed complexity must remove; do not invent production workload weights.
The final packaged-candidate benchmark still measures complete user tasks across all
languages. Early experiments choose the design; final measurements judge the result.
An unresolved consequential choice blocks the contract task until the decision record
selects a path. Keeping the baseline counts as a decision when the record explains
the remaining uncertainty and why that baseline permits useful implementation work.
