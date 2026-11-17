# Text-pool format and behavior

This chapter defines the proposed file and the rules every implementation must share.
The [message journey](end-to-end.md) explains who owns and copies data; the [worked
example](worked-example.md) shows how to find one record. This chapter supplies the
exact bytes, field meanings, and error behavior.

The reference files use identity `plasmite-text-1`. Adoption remains open. The current
scope covers ordinary publication and graceful handling of damaged files. Protection
against power failures belongs to the OS and user.

## Read bytes consistently

Use valid UTF-8 for file and application-protocol text, without a byte order mark. Use
LF (`0x0a`) line endings on every platform. Open files in byte-preserving mode on
Windows so newline translation cannot change addresses.

Every address and length counts bytes. Addresses start at file byte zero unless a field
explicitly declares a relative position. `雪` takes three UTF-8 bytes; character counts
and JavaScript string indices do not give file positions.

Preserve Unicode without normalization. Reject invalid UTF-8 and unpaired surrogate
escapes. Reject NUL object keys, but allow NUL inside string values through JSON
escapes. Fill unused space with ASCII spaces and LF, never NUL holes. Complete regions
contain JSON objects separated by whitespace. Physical order can wrap; sequence numbers
establish chronological order. An interrupted write can leave an incomplete unpublished
fragment elsewhere in the ring. Retained-record reads follow validated controls and
lengths; a whole-file JSON parser may stop at that fragment. A later successful append
need not clean unrelated unpublished bytes.

## Message values

Each record carries a compact JSON body with metadata and an object-root payload:

```json
{"meta":{"tags":[]},"data":{"sensor":"kitchen","reading":21.5}}
```

`meta.tags` contains strings. `data` contains the application object. Native strings
mean strings; callers identify JSON source explicitly. Adapters use the [native-input
rules](end-to-end.md#apply-the-shared-meaning-in-each-language).

Remove whitespace outside strings before publication. When compacting explicit JSON,
preserve source key order and duplicate occurrences. Check every value, including
duplicate values that lookup later ignores. Lookup, enumeration, and native conversion
use the last occurrence of a key. Missing fields, null values, and wrong types have
different meanings.

Count depth from the complete message body's root object, at depth zero. The `meta` and
`data` objects sit at depth one; the `tags` array sits at depth two. Accept containers
at depths 0–31 and scalar leaves at depth 32. Reject a container at depth 32. The outer
record wrapper does not count toward this limit.

For example, start with `data={}` and wrap it in `{"next": data}` 30 times. Once inside
the message body, its deepest object sits at depth 31 and passes. A 31st wrap puts that
object at depth 32 and fails. Every native adapter must account for the enclosing body
before accepting its input depth.

Support objects, arrays, strings, booleans, null, and the numeric domain below.

### Preserve numeric meaning

Accept integer tokens within signed 64-bit range. Accept decimal or exponent tokens only
when they represent finite 64-bit floating-point values (binary64). Reject infinity and
NaN. Reject integer tokens outside signed 64-bit range. Preserve negative zero as
`-0.0`.

JavaScript's ordinary parser can round large integers. A Plasmite JS adapter must use a
source-aware exact-number parser and return BigInt beyond the safe integer range. An
application can use plain JSON.parse when its numbers fit that parser's native meaning.

Message identities and file addresses need a different representation from payload
numbers. Store counters, addresses, sequences, and nanosecond timestamps as **20 ASCII
decimal digits inside JSON strings**, representing exact unsigned 64-bit values. For
example, sequence 151 appears as `"00000000000000000151"`.

The ordinary CLI keeps its public JSON schema, including numeric sequence and RFC3339
time. Its presenter converts exact internal identity without floating-point rounding.
This internal representation does not change ordinary command syntax, JSON/YAML output
schemas, filtering, or exits. Adoption permits removing Lite3-specific modes.

### Distinguish bytes from strings

Reserve `meta.types` for a map from JSON pointers under `/data` to `bytes/base64`:

```json
{"meta":{"tags":[],"types":{"/data/blob":"bytes/base64"}},"data":{"blob":"AP8="}}
```

A JSON pointer names a location: `/data/blob` means key `blob` inside `data`. Follow RFC
6901 escaping: replace `~` with `~0` and `/` with `~1` inside a segment. Require a valid
target and canonical padded base64. Reject unknown markers, invalid alphabet or padding,
and nonzero padding bits such as `AB==`.

In this example, the marked value represents bytes 0 and 255. Native conversion decodes
marked values into bytes. JSON output keeps the string and marker. Without a marker,
`"AP8="` means a string. Check the convention even when the reader requests one field.
Applications can add other JSON metadata but cannot redefine reserved fields. The format
adds no implicit date or object types.

## Divide the file into five regions

The file begins with its guide, followed by two control copies, a wake hint, a checkpoint
directory, and the message ring. The guide describes the layout; controls identify
retained history; the hint helps readers wait; checkpoints record addresses; records
hold messages. The [focused experiments](preflight-results.md) selected this layout.

The reference uses these constants:

| Symbol | Meaning | Bytes or count |
|---|---|---:|
| D | Guide region | 8192 |
| C | Each control copy | 256 |
| W | Wake-hint record | 64 |
| H | Guide, controls, and wake hint | 8768 |
| E | Each checkpoint | 128 |
| K | Messages between checkpoints | 32 |
| P | Message prefix | 180 |
| M | Smallest allocated record | 256 |

For requested file size F, calculate directory capacity N, ring start, and ring size R:

```text
N = ceil((F-H)/(K*M+E)) + 1
index_start = H
ring_start = H + N*E
R = 64 * floor((F-ring_start)/64)
```

Accept `16384 <= F <= 2^63-1`, then apply actual filesystem, mapping, address-space, and
allocation limits. Reject N<2 or R<M. Keep final bytes after ring_start+R as whitespace.
Each complete record must fit R and stay entirely on one side of the physical ring end.
Large acquired messages still require memory for a snapshot. Report resource failures
clearly.

| Region | Absolute byte interval |
|---|---|
| Guide | [0,8192) |
| Control A | [8192,8448) |
| Control B | [8448,8704) |
| Wake hint | [8704,8768) |
| Checkpoints | [8768,ring_start) |
| Message ring | [ring_start,ring_start+R) |

For F=32,768, F-H=24,000 and K*M+E=8,320. Rounding their quotient up gives 3; the extra
entry makes N=4. Then ring_start=9,280 and R=23,488. The [index
chapter](index-research.md#reserve-enough-slots-for-every-retained-checkpoint) derives
why this directory can cover every retained checkpoint.

### Carry the reading instructions in the guide

The first LF-terminated JSON object records the layout in these fields. Sizes, counts,
and addresses use the 20-digit strings defined above.

| Guide field | Meaning or value |
|---|---|
| `format` | `plasmite-text-1` |
| `file_bytes`, `description_bytes`, `control_bytes` | F, D, and C respectively |
| `wake_at`, `wake_bytes`, `wake_word` | 8704, W, and 8728 respectively |
| `index_start`, `index_entries`, `entry_bytes` | H, N, and E respectively |
| `checkpoint_stride` | K |
| `prefix_bytes`, `minimum_record_bytes` | P and M respectively |
| `ring_start`, `ring_bytes` | Calculated ring address and R |
| `encoding` | `UTF-8` |
| `offset_unit`, `offset_origin` | `byte` and `file-start` |
| `newline` | `LF; no BOM` |
| `readme` | Embedded guide text |

The guide must explain enough for another programmer to write a reader: field meanings,
logical order, checksums, navigation, publication, wake hints, the byte convention, and
extraction. The embedded text supplies the full checksum rules.

The object must fit D. Pad the region with ASCII spaces and end with LF. Creation writes
the guide once; appends leave it alone. A website, application description, unit, or
schema link can add context, but cannot replace the embedded instructions. The guide
contains data and runs no executable preamble.

## Check accidental damage

Use Castagnoli CRC32C with reflected polynomial `0x82f63b78`, initial value
`0xffffffff`, and final xor `0xffffffff`. Store eight lowercase hexadecimal digits. The
bytes `123456789` produce `e3069283`.

For a control or checkpoint, checksum the complete fixed-width record, including padding
and LF, after replacing its own eight checksum digits with `00000000`. The message
prefix and body use the rules in the record section below.

CRC detects accidental damage with its usual error-detection limits. It supplies no
replacement contents or adversarial protection. Assume no atomic write for a JSON line
or a 20-digit field. Bounds, identity, syntax, and value checks remain necessary
alongside checksums.

## Read the retained range from controls

Each control is one padded JSON object occupying C bytes:

| Field | Meaning |
|---|---|
| `kind` | `control` |
| `generation` | Increases on each control publication, including retirement alone |
| `oldest` | First retained sequence; zero means empty |
| `newest` | Highest published sequence counter, even when no records remain |
| `head` | Absolute next-write position |
| `tail` | Absolute oldest-record address; zero when empty |
| `last` | Absolute newest-record address; zero when empty |
| `crc32c` | Control checksum |

Use 20-digit strings for counters and addresses. An empty pool has oldest=0 and
tail=last=0 while head remains a valid ring position. A nonempty pool retains every
integer sequence from oldest through newest. Increase sequence only when publishing a
new message. Fail explicitly on sequence or generation exhaustion.

Under a shared file lock, check both controls and their geometry. Choose the valid one
with the greatest generation. One valid copy suffices. Equal generations must describe
the same state; conflicting states mean Corrupt. If neither copy validates, return
Corrupt. An unrecognized file identity means unsupported format. Never infer
authoritative bounds from plausible-looking records.

### Initialize a new pool

Write the guide and initialize unused ring space as whitespace. Set each empty
checkpoint's seq and at to zero and calculate its checksum. Initialize both controls
with generation=0, oldest=newest=tail=last=0, head=ring_start, and valid checksums.
Initialize the wake hint to the ASCII value `AAAAAAAA`.
Finish initialization before returning the created pool to callers. The first append
assigns sequence 1. Subsequent sequences use the checked increment of the published
newest counter, even after all retained records expire.

## Wake readers through a text hint

The 64-byte record at wake_at contains this object, then spaces and LF:

```json
{"kind":"wake","value":"AAAAAAAA"}
```

Its value starts at wake_word=8728, an eight-byte-aligned address. Encode the low 48
bits of the published control generation as eight characters from the URL-safe base64
alphabet, most-significant six-bit group first, without padding. This opaque hint
changes during normal publication. It has no authority over retained history and
needs no checksum. Keep the rest of the record fixed after creation.

Writers use an aligned atomic eight-byte store after publishing controls and before
unlocking. They wake waiters after unlocking. Readers atomically capture the hint
**before** checking their cursor under the read lock. After an empty check and unlock,
they compare-and-wait on the captured value. This ordering covers publication between
the state check and wait registration.

macOS 14.4 and later use the shared-address eight-byte wait and wake-all operations.
Linux uses process-shared futex wait/wake-all on four bytes at wake_word+4; those four
characters carry the low 24 counter bits. The kernel performs that subword comparison;
user code loads and stores the eight-byte atomic rather than aliasing it through
another C atomic type. Windows and unavailable backends retain polling with requested
wait/sleep intervals of at most 50 ms. OS scheduling can extend observed elapsed time.
The initial Windows path has no measured fast broadcast path.

Hints can repeat, fail, or remain unchanged after a process stops. Even an available
backend therefore uses bounded waits and rechecks controls. A repeated low-bit hint can
delay a recheck until timeout; it cannot change which messages the cursor delivers.
Malformed hints fall back to polling. Retain the mapping for an active wait independently
of the pool handle. Add no waiter registry, delivery acknowledgement, or busy-wait loop.

## Interpret a record

A record starts with this exact 180-byte prefix, including key order and spacing:

```text
{"kind":"message","seq":"<20>","time_ns":"<20>","body_bytes":"<20>","body_crc32c":"<8>","header_crc32c":"<8>",  "message":
```

`<20>` and `<8>` stand for required digit strings. The two spaces before `"message"`
make the prefix 180 bytes. The publishing pool assigns time_ns as an unsigned 64-bit
Unix-epoch nanosecond timestamp. body_bytes counts only the compact JSON body.

Write the body after the prefix, followed by enough ASCII spaces, the wrapper's closing
`}`, and LF. Allocate:

```text
record_bytes = 64 * ceil((180 + body_bytes + 2) / 64)
```

The body's own closing brace belongs to the body. The final `}` closes the record
wrapper. The smallest valid body fits the minimum 256-byte record.

body_crc32c covers the body alone. header_crc32c covers all 180 prefix bytes after
zeroing its own checksum digits. Keep body_crc32c's digits
unchanged during that calculation. Prepare and checksum the body before the writer lock;
calculate the small header checksum inside it if useful. Count separate passes until an
implementation combines them correctly.

The controls publish a complete record by including its sequence in the retained
range. A record beyond newest remains unpublished even when all its bytes and checksums
validate. The format needs no per-record state flag: retirement removes every old
reference before reuse, and publication follows the complete replacement write.

## Place a record and handle wrap

Let S=ring_start and T=S+R, the excluded ring-end address. Let L be the new record's
allocated width. Reject L>R before changing the pool. The current head always lies in
[S,T).

- If head+L<=T, place the record at head.
- Otherwise place it at S and treat [head,T) as a skipped suffix.

The writer must free both the new record's span and any skipped suffix. Retire the
chronological prefix through the newest retained record that overlaps either span. Leave
the remaining records unchanged. This rule describes which records expire; an
implementation can use end positions and the headers of records it retires instead of
scanning every payload.

Before publishing, clear retired bytes and skipped-suffix bytes outside the new record
to JSON whitespace. Write the new record completely, including padding; it replaces the
remaining expired bytes. This produces the same final contents without clearing bytes
that the new record immediately overwrites. The skipped suffix can be larger than a
header. Set the new head to the record's end, or S when that end equals T.

For example, a 16 KiB file has S=9,024 and R=7,360. If head is 4,096 bytes into the
ring, only 3,264 bytes remain at its end. A 5,120-byte record at S overlaps 1,024 of
those bytes. The writer clears the 2,240 uncovered bytes and writes the new record.
The next head is S+5,120=14,144, leaving 2,240 bytes of whitespace at the physical end.
The write span and skipped suffix
together cover the ring, so this case retires all prior records.

## Checkpoints and forward navigation

A checkpoint occupies E=128 bytes. It contains kind `checkpoint`, 20-digit seq, 20-digit
absolute at, and an eight-digit crc32c. An empty entry has seq=at=0 and a valid
checksum. Store checkpoints for positive sequence multiples of 32. Checkpoint c uses:

```text
slot = (c/32) % N
address = index_start + slot*128
```

For requested sequence q:

1. Check the retained range. Reject q outside it. For newest, use last directly.
2. Calculate c=`32*floor(q/32)`. If c<oldest, start at tail and sequence oldest.
3. Otherwise validate checkpoint c and verify that its target record identifies c.
4. Follow record lengths to q, checking positions and identities along the way.

A valid file needs at most 31 earlier headers. For q=151 and c=128, headers 128–150
precede the target: 23 skips. For oldest=108 and q=115, start at 108 and skip seven.

A bad or stale checkpoint never authorizes a different sequence. Fall back to verified
traversal from tail, or return Corrupt when required retained data fails. The normal
lookup bound does not cover damaged hints. Bound traversal and reject impossible
progression instead of retrying forever.

At ring_start+R, wrap to ring_start. When advancing to a known retained sequence, a
reader can also encounter the whitespace suffix left by a wrapped write. Wrap there
regardless of the suffix's size, then verify the expected sequence at the ring start.
Never interpret padding as a record.

During one seek or fallback traversal of an observed retained range, examine at most
floor(R/M) record headers and cross the physical ring end at most once. Repeated
positions, impossible sequence progression, or failure to reach the requested retained
message within that bound mean Corrupt. A continuing follower rechecks bounds and
expected sequence under each new lock; the traversal bound does not limit how many
future messages it can follow.

To obtain newest n messages, seek once to `max(oldest,newest-n+1)` and walk forward.
These operations need no backward pointer in each record.

## Publish a new message

All cooperating writers take the exclusive pool lock. Readers use shared locks for state
observation and acquisition. Coordinate threads sharing a handle too: one thread must
not release a file lock while another still depends on it. Reuse the existing per-handle
snapshot guard and exclusive-writer ownership, or an equivalent local coordination rule.
The pinned implementation explains the reason in `src/core/pool.rs` near `read_lock`:
file locks can belong to the open file description rather than an individual thread.

Follow the host memory model for shared updates. The writer's sequence is:

1. Before locking, run input hooks, encode the body, enforce all value rules, and
   calculate the body checksum. A checked writer can enforce the rules during encoding;
   raw fragments still need validation. Keep independent prepared bytes.
2. Under the lock, calculate the next sequence and placement using the wrap rule
   above. Check required metadata before changing the file.
3. If space requires retirement, update the reduced retained range in both
   in-memory controls with increasing generations. Finish one copy before starting
   the other, and finish both before reusing retired bytes. If no records remain,
   set oldest=tail=last=0 and keep the newest counter. Add no retirement flush.
4. Clear expired bytes outside the new record to JSON whitespace. Write the complete
   new record: prefix, body, padding, record suffix, and checksums.
   Update a checkpoint for a multiple of 32.
5. Publish an alternate control with the new positions, bounds, and generation.
6. Atomically store the new wake hint. For Flush, request the documented OS flush for changed ranges and report its
   result. Release the lock before notifying readers or returning to user code.

Fast completes after coherent in-memory publication. Flush includes the OS request;
neither adds a power-loss guarantee. A flush error can follow publication. Report an
unknown outcome and avoid automatic retries. An interrupted append can expire old
history before publishing a replacement.

The control-update order lets a process interruption during retirement leave an earlier
range over intact data or a complete reduced range. It supplies ordinary
process-publication behavior. It introduces no disk barriers or power-loss claim.

## Acquire and follow messages

Under the read lock, check current bounds, header identity and checksum,
declared lengths, and suffix. Copy the body into an independent snapshot. Release the
lock, then check the copied body's checksum, UTF-8, and complete JSON before exposing
any field. Keep the owner alive for children and borrowed spans.

Validation may also return requested byte spans and useful facts, such as whether all
integer tokens fit JavaScript's exact Number range. These facts describe the immutable
snapshot; they do not add fields to the file. A binding can use the fact to choose an
ordinary native parser or exact-number conversion without scanning the message again.
Any mutable export owns separate bytes.

A snapshot survives ring overwrite and pool or stream closure. A follower keeps its
expected sequence. For a follower with an established expected sequence, check for
expired history before any filter using the observed controls:

| Observed pool state | Missing range |
|---|---|
| Nonempty and expected<oldest | expected..oldest-1 |
| Empty and expected<=newest | expected..newest |
| Expected is beyond newest | None; wait for the requested sequence |

When a missing range exists, Error reports it and stops the follower without returning a
message. Continue advances to the oldest retained sequence, or to newest+1 when the pool
is empty, then reads or waits. For example, empty controls with newest=180 mean an
existing follower expecting 151 has lost 151–180. Report that gap immediately; waiting
for a later append would only delay a known result.

Without an explicit starting sequence, a new follower starts at the oldest retained
message it first observes. It remains unanchored while empty and invents no earlier gap.
After it observes a message, including one a filter rejects, it expects the next
sequence. Use checked sequence arithmetic; when no larger sequence exists, finish the
follow instead of wrapping to zero.

Notifications tell readers to check availability. Bounded polling must also find
commits. Cancellation ends waits and preserves already reported progress. Slow readers
never prevent ring reuse.

## Handle a corrupted pool

A file can already contain damage when Plasmite opens it. Check the metadata needed for
the operation and return a clear error if required bytes fail. Preserve the source. The
cause of the damage does not change that responsibility.

Check lengths and bounds before following addresses or allocating memory. Opening a pool
need not scan every payload; reads check the messages they acquire. Expose no values
from a message that fails its header, body, encoding, or value checks.

| Condition | Required behavior |
|---|---|
| Malformed guide or missing required fields | Return Corrupt |
| Unrecognized format identity | Report unsupported format |
| Invalid geometry, address, or length | Return Corrupt before using that value |
| One invalid control | Use the other only if its fields, checksum, and geometry validate |
| No valid control, or conflicting equal generations | Return Corrupt without guessing retained history |
| Bad or stale checkpoint | Use verified traversal from the valid oldest address, or return Corrupt on invalid required data |
| Bad message checksum, UTF-8, or JSON | Return Corrupt for that operation and expose no message value |
| Bad metadata needed to plan a write | Return Corrupt before changing the file |

Include pool path and, when known, sequence, address, and failed check in the error. For
example: `message 151 at byte 12288: body checksum mismatch`. Keep that meaning
consistent across languages. Corruption differs from normal expiration, a missing field,
or an unsupported format.

An ordinary read must not silently skip damage, reset the pool, or repair the file.
Valid metadata can still permit access to an unaffected message. A caller can preserve
the file, attempt explicit export on a copy, or choose a fresh pool. Any partial export
must identify omissions. If controls cannot establish retention, readable records alone
do not establish retained history.

Add no automatic repair subsystem, recovery journal, storage redundancy, special control
spacing, or power-loss tests. Test graceful handling with small damaged copies: a bad
control checksum, impossible length, damaged payload, and stale checkpoint. Check
errors, valid fallbacks, bounded traversal, and unchanged input.

## Apply the same contract across machines

Linux, macOS, and Windows must agree on bytes, values, identities, and errors. Use each
host's documented locks, mappings, and flush calls. A flush error supplies no rollback
claim. Network filesystems need separate evidence for cooperating lock and mapping
behavior.

For remote append, send UTF-8 and the explicit completion request. The receiving core
checks its boundary and returns identity after reaching that point. A lost reply can
leave the outcome unknown. Reliable streams carry errors and gaps explicitly; UDP keeps
its best-effort rules. Browser clients use remote operation. Application data and
controls use text; transport framing retains its own format.

## Extract messages from a stopped file

Parse the guide and controls, verify checksums, and choose the greatest valid
generation. Keep complete valid messages inside that control's retained range. Sort by
sequence and extract message. Fixed-width decimal strings sort in numeric order. Check
header/body checksums and lengths before claiming a valid export. `jq` can inspect and
sort records, but does not perform every integrity check.

For an intact file containing only complete objects and whitespace, generic JSON tools
can parse the whole file. A stopped file can still contain corruption or an incomplete
unpublished fragment from an earlier interrupted write. A later, shorter append can
leave part of that fragment outside its own record. Stopping the writer does not restore
whole-file JSON syntax.

A format-aware extractor uses validated controls and retained-record addresses rather
than parsing unrelated bytes as JSON. Keep damaged or unpublished bytes intact during
reads; add no automatic cleanup. Report failures within required retained records and
identify omissions in any explicit partial export.

A generic live read bypasses Plasmite's locks and has no consistency promise. External
edits can invalidate byte addresses.

## Checks required before implementation replaces the current format

Conformance must cover the shared rules:

- Encoding, LF, byte positions, escaped strings and NUL, invalid Unicode, integer
  precision, negative zero, duplicates, and byte markers.
- Initialization, minimum and large geometry, checkpoint reuse and lookup bounds,
  retained ranges, newest reads, large whitespace gaps, wrap retirement, and every
  checksum.
- Publication, overwrite, process interruption, OS flush errors, unknown outcomes,
  and corruption errors that preserve failed-read and invalid-metadata input.
- Missing history in nonempty and retirement-empty pools, snapshots and child
  lifetimes, shared-handle thread locking, cancellation, and the same meaning across
  language and platform adapters. Include the depth boundary and unpublished fragments
  outside retained history.

The [value cases](eval/value-conformance.json) specify expected Unicode, numeric, and
byte outcomes for implementation tests. The reference tools check byte examples and
navigation. A live implementation must establish concurrency, lifecycle, corruption
behavior, and actual performance. Before adoption, settle directory placement and
spacing, minimum size and guide overhead, binding conversion costs, and byte-heavy
workloads. We plan no migration or dual-format support.

## Provenance and sources

The saved v2 description in `eval/description-v2.md` supplied the successful Luna quiz.
Its geometry, record state, and extra retirement flushes describe an earlier draft.
The files under eval/ remain frozen historical evidence.

The [current artifact](../../../experiments/text-preflight/fixtures/current.pool) and
[worked example](worked-example.md) use the selected layout and guide. A Python model
checks its bytes and ordinary interruption states; an independent Go checker verifies
its record, control, and checkpoint CRCs. This current guide still needs the planned
blind comprehension evaluation and a live implementation. Supply the complete guide
object, including its layout fields and readme, when evaluating it.

Self-describing precedents include
[NRRD](https://teem.sourceforge.net/nrrd/format.html), [Data
Packages](https://datapackage.org/standard/data-package/),
[APE](https://justine.lol/ape.html), and [redbean](https://redbean.dev/2.2.html). Borrow
the reading context those artifacts carry. Plasmite needs no executable container
behavior. UTF-8 follows [JSON's interoperability
rule](https://www.rfc-editor.org/rfc/rfc8259.txt). This format uses LF-delimited JSON
objects and does not claim [RFC 7464's framing or media
type](https://www.rfc-editor.org/rfc/rfc7464.txt).
