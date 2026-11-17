# Decisions from the focused experiments

Use a shared checker that validates text and finds requested fields together. Let each
language construct the result its caller needs. Return a small append receipt by
default. Keep one contiguous message body, smaller file metadata, and a text wake hint.

These choices resolve the performance questions that blocked the contract task. They
define the initial implementation on `codex/text-pool-design`; adoption remains open.
The experiments use isolated capsules, rather than a production text backend. Their
times compare the named work within each capsule. They do not establish complete
Plasmite latency or combine into a platform speedup figure.

## Choose the work from the caller's result

| Caller asks for | Selected behavior |
|---|---|
| Append | Return sequence and time; release temporary preparation when no returned view needs it |
| Append and retain the committed payload | Return an explicit immutable view over prepared bytes; convert to native values on request |
| Acquire selected fields | Copy one snapshot; validate the whole body and collect the requested spans in the same checker call |
| Acquire a general view | Keep checked text; build direct-child positions for visited objects; use a forward array cursor, with rescan on rewind |
| Acquire native or typed data | Construct that result without a mandatory general-view table |
| Export JSON | Return the checked owner's borrow or final copy, as the language permits |
| Forward unchanged | Reuse body bytes and their checksum; assign fresh destination identity |
| Retag | Build one new contiguous body from checked spans, preserving payload and application metadata |

Native get/tail results stay the ordinary language default. Append's default changes to
the receipt. Callers that used its returned payload request the explicit view and
conversion. The CLI requests the result its existing output needs, so its ordinary
syntax and presentation stay unchanged.

A native result owns its native values. It need not retain original text and an index
as hidden caches. A view owns checked text; converting it creates independent native
values. Republishing native values derives byte markers from their current byte values.
An unchanged view forward preserves the original checked body. The contract task must
make these rules explicit in the public examples and reserved-metadata handling.

## JavaScript should capture once, then choose how to emit

Capture the source once into a private graph. Run getters and hooks during that visit,
check the value domain, and encode mutable bytes before later hooks can change them.
Use private object shapes that preserve efficient runtime stringification and prevent
inherited source hooks from running again on the captured graph. Capture the required
runtime primitives in the binding, as its current input code already does.

For ordinary objects and arrays, use native stringify and UTF-8 encoding. When large
scalar content dominates, emit the captured graph into a UTF-8 buffer. That second
emitter walks private values and runs no source hooks. It handles a much smaller problem
than a second native-input serializer.

The measured starting rule sums strings/base64 leaves of at least 4,096 JS code units.
Use buffer emission when that sum reaches both 4,096 and 512 times the visited source
value count. This internal cost rule keeps an object with many fields on native
stringify while helping a large string or byte payload. It adds no public codec mode.

Median preparation time, including source capture and UTF-8 output:

| Native input | Direct source emitter | Capture + native stringify | Selected capture/emission |
|---|---:|---:|---:|
| Small event | 1.07 µs | 0.61 µs | 0.62 µs |
| GitHub response, 123 KB | 634 µs | 376 µs | 377 µs |
| USGS response, 172 KB | 1,737 µs | 1,167 µs | 1,160 µs |
| 65,536 numbers | 5,854 µs | 3,988 µs | 4,024 µs |
| Native bytes, 1 MiB | 217 µs | 632 µs | 197 µs |
| String, 2 MiB | 363 µs | 956 µs | 303 µs |

The mixed controls matter. A 2,048-field object plus a 64 KiB string stays on stringify;
the same object with a 2 MiB string takes the buffer path. The Unicode control preserves
its value too. These runs support a small internal fast path; they do not justify a
generic encoder-selection framework.

Use JSON.rawJSON for checked primitive tokens that native stringify would otherwise
change or reject. On received input, the shared validator also records whether every
integer token fits JS's exact Number range. Use ordinary JSON.parse when it does;
otherwise use a source-aware reviver. This removes per-value reviver work from ordinary
messages without another classification scan. Apply byte markers after parsing.

Keep Node's declared minimum of 24 and verify that minimum in package tests. Browser
endpoints require the corresponding JSON facilities. Use the shared checker through
Wasm for received browser/portable input. For native results, release temporary Wasm
input after validation/conversion; a view retains the owner it uses. These new timing
capsules ran on Node 26, not Node 24 or a browser, and do not measure the proposed Wasm
path. The implementation tasks own those target checks.

## Go should cross the boundary with a complete request

The native path should validate and collect all requested spans in one coarse call.
Keep the snapshot and returned slots in Go memory. The caller knows how many result
slots its request needs; the parser's token count does not determine that allocation.
Add no resumable whole-document position-table ABI.

Median snapshot + complete domain/envelope checks + selected native fields:

| Input | Go fused checker/selection | Native check, then Go selection | Native combined check/selection |
|---|---:|---:|---:|
| Small event | 0.99 µs | 1.12 µs | 0.60 µs |
| GitHub response | 131 µs | 147 µs | 92 µs |
| USGS response | 351 µs | 319 µs | 205 µs |
| 65,536 numbers | 2,575 µs | 1,455 µs | 733 µs |
| 2 MiB string | 611 µs | 818 µs | 235 µs |

Both initial layered prototypes had avoidable costs. The Go walker allocated temporary
query storage per array element; the boundary split made the native path scan again
to find fields. The final controls remove that allocation, borrow jsontext input through
bytes.Buffer, return actual native scalars, and combine work where the interface permits.
The native checker uses vectorized string runs and still checks all UTF-8 and escapes.
The table compares those corrected paths.

Set the minimum Go toolchain to **1.27**. Its stable
[jsontext package](https://pkg.go.dev/encoding/json/jsontext) supplies the tokenizer
for Go-only paths without requiring another complete JSON grammar implementation.
Use that path when cgo is absent; use the shared checker and coarse selectors when the
native core is present. Explicitly preserve the chosen nil, hook, omission, duplicate,
numeric, and byte policies instead of inheriting library defaults.

For native input, retain the existing coarse descriptor traversal and shared checked
writer. Preparation may own temporary native text. The default receipt needs no copy
of that text back to Go. An explicit retained view copies it once into Go memory and
releases the temporary owner, preserving proof without another parse. Keep preparation
outside pool locks and keep Go pointers scoped/pinned for the foreign call. Ordinary
message owners need neither Close nor finalizers.

## Keep each language's simplest mature conversion path

| Language | Initial producer and consumer path |
|---|---|
| Rust | Checked Serde writer; one owned snapshot; adapt the existing typed deserializer to winning text entries; borrow unescaped/raw spans where valid |
| C | Checked builder and explicit spans; coarse field reads; caller-owned or explicitly owned storage for decoded bytes |
| Python | Existing native traversal into the shared checked writer; sparse native field helpers; json.loads plus marked-byte conversion for full native results |
| Go | Coarse native descriptors and checked writer; Go-owned snapshots/results; combined native checks/selectors, with jsontext for Go-only paths |
| Native Node | Checked source capture/emission; private UTF-8 owner across workers; native checker projections and integer facts; runtime parsing for full results |
| Portable Node/browser | Same source meaning; shared Wasm checks for received bytes; JS conversion for native results; retain Wasm storage only when the result uses it |

The new experiments measure C, Go, and Node paths. Rust/Python writer and lifetime
choices reuse the completed binding work; Python's full JSON decoder is the selected
simple baseline, not a newly measured winner over a custom materializer. A different
private materializer would change neither the file nor API. Packaged measurements can
justify it later. The [existing language results](../../performance/language-interfaces.md)
remain evidence for their recorded source and jobs.

Full validation alone does not make a typed decoder obey last-winner semantics. The
probes check duplicate scalars, duplicate ancestor objects, escaped duplicate names,
marked bytes beside identical strings, and decode hooks after checking. In Rust, retain
winning-member iteration before presenting entries to Serde. In Go, do not pass a raw
duplicate object to a standard typed decoder that would merge its members. Account for
any normalized hook input the typed adapter requires.

## Build indexes where the caller uses them

A full tape control needed about **1.05 MB** of token positions for the 382 KB numeric
array, before its text owner. Selected spans need no such table. The new Go control
also paid a capacity retry on every large full-tape case. Neither cost belongs in JSON
export or a two-field projection.

The retained-wide-object control reads the same 64 fields in each lane. Repeated scans
take about 17.3 ms; a visited-object index takes about 3 µs after construction. A native
object takes about 0.3 µs. With acquisition and construction included, the native result
wins this broad request: about 158 µs versus 378 µs for the JS position-index capsule.
These observations support separate results, rather than making every caller build a
view or native tree.

General views therefore index visited objects, preserve last winners, and avoid a dense
array index by default. Forward array access uses a cursor; rewind rescans. Broad or
repeated random array work should use explicit bulk/native conversion. This starting
strategy has a known random-access cost and adds no speculative trie or indexing menu.

## Shrink fixed file metadata and remove the redundant state flag

| Decision | Evidence and consequence |
|---|---|
| Controls occupy 256 bytes each | Their complete JSON uses 229 bytes including LF. Checking both controls takes about 36 ns versus 170 ns for 1,024-byte records in the hardware-CRC capsule |
| Prefix occupies 180 bytes and has no W/C state | Controls publish records; retirement removes old references before reuse. Removing the state member also removes state normalization from the header CRC |
| Wake hint occupies its own 64-byte text record | It preserves a fixed aligned wait address while controls alternate, without invalidating either control CRC |
| Keep an 8 KiB guide, front checkpoints every 32 messages, and a 16 KiB minimum | The minimum leaves 7,360 ring bytes and room for 28 minimum-width records; the sparse directory approaches 1.54% of large files |

For the 63-byte example body, the smaller prefix reduces allocation from 320 to 256
bytes. Alignment leaves many other body sizes unchanged. The new fixed front occupies
8,768 bytes including the wake hint, saving 1,472 bytes from the initial layout.

The state flag supplies no extra publication rule. Before reuse, both retirement
controls exclude the overwritten records. Before a new control includes a replacement,
the writer finishes its bytes and checksums. A reader therefore follows either intact
older history, the reduced range, or the complete new range. A valid-looking orphan
outside those controls remains unpublished.

The new [toy artifact and model](../../../experiments/text-preflight/toy.py) checks
2,311 byte-prefix interruption states with and without retirement. An independent Go
checker verifies the current controls, checkpoints, and all 73 retained records using
its standard CRC32C implementation. This supports the
ordering argument; it does not test real lock implementations, compiler ordering, or
power failures. The runtime task still owns actual cooperating-process interruption
checks. Frozen quiz files keep their earlier geometry and cannot validate this layout.

## Preserve fast broadcast with an aligned text hint

Choose an eight-character URL-safe base64 hint in a fixed JSON record. Writers atomically
store its new bits before unlocking, then wake all waiters. Readers capture it before
their empty-state check and use compare-and-wait afterward. Controls remain authoritative.

Median serialized broadcast latency across five trials. The writer waits for every
reader acknowledgement before its next publication; this tests wake delivery, rather
than loaded fairness or saturated throughput:

| Platform and readers | Binary word | Text hint | Existing semaphore-style fallback |
|---|---:|---:|---:|
| macOS, 1 | 2 µs | 2 µs | 6.2 ms |
| macOS, 16 | 16 µs | 16 µs | 43.9 ms |
| Debian ARM64 VM, 1 | 14 µs | 14 µs | 5.0 ms |
| Debian ARM64 VM, 16 | 23 µs | 23 µs | 50.5 ms |

The binary/text differences sit at this capsule's timing and scheduling scale. The
experiment supports retaining the address-wait mechanism while changing its bytes to
text. It does not predict complete consumer latency. Every reader received every
publication, including a forced hint wrap. The VM returned to its original stopped state.

macOS waits on eight bytes; Linux futex waits on the final four. The hint's full value
has 48 counter bits; the Linux comparison sees 24. Repeated hints or failed wakes can
delay a recheck until timeout. Request wait/poll timeouts of at most 50 ms; OS
scheduling can extend observed elapsed time.
The [technical contract](technical-design.md#wake-readers-through-a-text-hint) specifies
ordering, offsets, and fallback. Windows keeps its existing polling baseline for this
implementation. Its WaitOnAddress API supports same-process signalling, so it cannot
supply this cross-process path. [Microsoft documents that limit.](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitonaddress)
Windows fast-broadcast performance remains a target-specific follow-up. The selected
polling baseline permits the shared implementation to proceed, while packaged target
measurements must state its latency cost. Add no notification registry for this phase.

## Reduce ring work and keep available batches bounded

Clear only expired bytes outside the new record, then write the replacement completely.
The store capsule’s literal source algorithms specify 5,888 versus 13,312 bytes of
writes in its wrap case. Their compiled controls take about 43 ns versus 95 ns in hot
memory. The compiler can remove dead stores; those source counts do not measure
issued stores or hardware memory traffic. It uses the earlier geometry as a memory-work
fixture; it does not time the new pool. The current format's wrap example uses its new
addresses.

The small-append/large-expiry case takes about 7 µs either way: most of the old 1 MiB
still needs whitespace. Keep that cost visible in mixed-size tail latency. Removing
redundant stores does not remove the inspectability cost.

Reading sixteen already-available small bodies under one lock costs about 157 ns per
message versus 603 ns for individual lock/check/copy cycles in the capsule. Keep the
existing explicit batch behavior: wait for the first message, then take available
messages under count and byte bounds. Add no fill delay or unbounded prefetch queue.
Measure loaded fairness and latency in the real pool before tuning those bounds.

## Keep forwarding and HTTP framing straightforward

Reuse checked contiguous bodies for forwarding. For a requested complete HTTP reply,
use a straightforward contiguous envelope initially. Sending two spans and concatenating
them produced similar complete costs; that result does not justify a rope, checksum
combination layer, or another message representation.

The receipt decision matters more. In the loopback two-process capsule, the GitHub
case takes about 144 µs for a 63-byte identity reply and 373 µs for a complete native
reply of 122,715 bytes. With a 1 MiB native byte field, those results take about 1.9 ms
and 4.2 ms. These replies intentionally request different work; they explain why callers
should choose it, rather than establish a same-task format speedup. This capsule checks
received text but omits the pool append, TLS, and WAN.

Adopt receive buffers when their useful extent and lifetime make that sensible. Copy a
long-lived tiny slice out of a large allocation: 256 retained 63-byte slices pinned
16 MiB of receive buffers, while exact-size copies retained 16 KiB of known backing
storage. Keep short-lived append preparation cheap; introduce no global buffer pool.
Native byte conversion decodes into final language storage, and forwarding keeps base64
unchanged. The byte capsules contain extra metadata/projection work, so they do not
establish an optimized base64 floor.

## Evidence and remaining implementation work

The [capsules and reproduction instructions](../../../experiments/text-preflight/README.md)
retain source, raw runs, and hashes. Fixtures include intact GitHub, OpenLibrary, and
USGS responses from the existing pinned corpus; no invented traffic weights enter the
decision. Synthetic controls cover wide objects, arrays, Unicode, large strings, bytes,
and mixed object/string shapes.

The fresh checks include 1,039 independent projection answers, 185 JS assertions, 42
Go assertions, and 11 C checks under address/undefined-behavior sanitizers with a guard
page. Five trials support each JS/Go/HTTP comparison; seven cover metadata/store/batch
kernels. Five wake trials run on macOS and on the Debian VM. The host's desktop load
remains uncontrolled. These focused checks do not replace current-format conformance,
packaged binding tests, minimum-runtime checks, or complete producer–consumer measurements.

The implementation can proceed with these choices. It must preserve native semantics,
private immutable proof ownership, source hook behavior, and the selected layout. Its
final measurements still decide whether this candidate earns adoption.
