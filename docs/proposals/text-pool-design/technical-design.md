# Candidate text-pool contract

This document explains the exact reference format and the choices we still need
to make before implementation. The reference files use `plasmite-text-1`.
We have not adopted that format.

The [saved v2 description](eval/description-v2.md) supplied the successful Luna
quiz. This rewrite preserves the reference bytes and value rules, explains them
in a new order, and adds the [journal recommendation](#durability-recommendation-for-review)
for review. The quiz result applies to the saved description.

## Understand one file

A bounded pool keeps recent messages and reuses space as old messages expire.
The reference file contains a guide, two controls, a checkpoint directory, and a
message ring:

```text
Guide: how to read this file
Controls: which messages exist, where they start, where the next write goes
Checkpoints: addresses of every 32nd message
Ring: message records, with whitespace in unused space
```

Each part uses JSON objects and whitespace. The guide explains fields, encoding,
checksums, navigation, publication, and extraction without a website or source
code. Creation writes it once. A URL, application description, units, or schema
link can add context, but the file must carry its own reading instructions.
The guide contains data and instructions for humans; it runs no shell or Python.

The physical ring can wrap, so messages do not always appear in time order in
the file. Sequence numbers establish their order. External reformatting or newline
conversion changes byte addresses. Cooperating Plasmite processes obey file locks;
generic tools can inspect a stopped pool or a coordinated copy. The design makes
no consistency promise for generic tools reading or editing a live pool.

## Values and encoding

Use valid UTF-8 throughout file and application-protocol text. Omit the byte order
mark. Use one-byte LF (`0x0a`) line endings and byte-preserving file access on
Windows. Count every address and length in **bytes**, starting at file byte zero
unless a field explicitly declares a relative position. For example, `雪` occupies
three UTF-8 bytes; a character count or JavaScript string index is no substitute.

Preserve Unicode without normalization. Reject invalid UTF-8, unpaired surrogate
escapes, and NUL object keys. Allow NUL in string values through JSON escapes.
Native strings keep their string meaning; callers must identify JSON source
explicitly. Language adapters follow the [native-input rules](end-to-end.md#apply-the-same-meaning-in-each-language).

A message body has this shape:

```json
{"meta":{"tags":["sample"]},"data":{"sensor":"kitchen","reading":21.5}}
```

`data` must contain an object. Remove whitespace outside strings before
publication. When compacting explicit JSON, preserve key order and duplicate
occurrences. Check every value, including duplicate values that lookup later
ignores. Lookup, enumeration, and native conversion use the last occurrence.
Keep missing fields, null values, and wrong types distinct.

Count the root at depth zero; reject containers at depth 32. Accept integer tokens
within signed 64-bit range and decimal/exponent tokens that represent finite
binary64 values. Reject integer tokens outside that range. Preserve negative
zero as `-0.0`.

Store counters and addresses as **20 ASCII decimal digits in JSON strings**.
They hold exact unsigned 64-bit values. Payload numbers follow the separate
signed-integer/binary64 rules. JavaScript adapters need a source-aware parser to
return BigInt for payload integers beyond the safe integer range. Plain
`JSON.parse` suffices only when the application's numbers fit its native meaning.

The ordinary CLI keeps its public JSON schema, including numeric sequence and
RFC3339 `time`. Its presenter must convert exact internal identity without
floating-point rounding. Internal string fields do not change that public schema.
Ordinary command syntax, JSON/YAML output schemas, filtering, and exits stay the
same. Adoption permits removing Lite3-specific modes.

### Carry native bytes explicitly

Reserve `meta.types` for a map from JSON pointers under `/data` to `bytes/base64`:

```json
{"meta":{"tags":[],"types":{"/data/blob":"bytes/base64"}},"data":{"blob":"AP8="}}
```

Follow RFC 6901 pointer escaping: `~` becomes `~0`, and `/` becomes `~1` within a
segment. Require canonical padded base64, valid targets, and known markers.
Reject unknown markers. Native conversion decodes marked values into bytes;
JSON output keeps the strings and markers. Without the marker, `"AP8="` means
a string. Check the byte convention even when the caller requests one field.
Applications can add other JSON metadata but cannot redefine reserved fields.
The format adds no implicit date or object types.

## Lay out the reference file

The reference geometry accepts requested file size F from 16,384 through `2^63-1`
bytes, subject to filesystem, mapping, address-space, and allocation limits.
Report resource failures clearly. Large owned messages still need enough memory.

| Symbol | Meaning | Bytes or count |
|---|---|---:|
| D | Guide region | 8192 |
| C | Each control slot | 1024 |
| H | Guide plus two controls | 10240 |
| E | Each checkpoint | 128 |
| K | Messages between checkpoints | 32 |
| P | Message prefix | 192 |
| M | Smallest allocated message record | 256 |

Calculate:

```text
N = ceil((F-H)/(K*M+E)) + 1
index_start = H
ring_start = H + N*E
R = 64 * floor((F-ring_start)/64)
record_bytes = 64 * ceil((P+body_bytes+2)/64)
```

Reject N<2 or R<M. Each record must fit R and stay entirely on one side of the
physical ring end. Fill any final bytes after `ring_start+R` with whitespace.
The formula budgets for the most minimum-size records the ring can hold; it
makes no average-message assumption.

For F=32,768, subtract H to get 22,528. Divide by K*M+E=8,320 and round up to 3.
Add the extra checkpoint slot to get N=4. Then ring_start=10,752 and R=22,016.
The guide and controls together already occupy H; count them once.

| Region | Absolute byte interval |
|---|---|
| Guide | [0,8192) |
| Control A | [8192,9216) |
| Control B | [9216,10240) |
| Checkpoints | [10240,ring_start) |
| Message ring | [ring_start,ring_start+R) |

The first LF-terminated JSON object names the format, F, region starts and widths,
N, K, encoding, and `offset_origin:"file-start"`. Its embedded guide must fit D.
Pad unused bytes with ASCII spaces and end the region with LF. Use spaces and LF
in unused areas throughout the file; never leave NUL-filled holes.

This geometry describes the reference files. A journal or different control
placement could change the layout and minimum size. The
[index research](index-research.md#size-the-directory-from-a-worst-case) derives the
checkpoint capacity guarantee.

## Read controls and check integrity

Each control occupies one fixed-width padded JSON record with these fields:

| Field | Meaning |
|---|---|
| `kind` | `control` |
| `generation` | Increases on every control publication, including retirement alone |
| `oldest` | First retained sequence; zero means empty |
| `newest` | Highest published sequence counter, including when retirement leaves no records |
| `head` | Absolute next-write position |
| `tail` | Absolute address of the oldest retained record; zero when empty |
| `last` | Absolute address of the newest retained record; zero when empty |
| `crc32c` | Eight lowercase hexadecimal checksum digits |

Use the 20-digit string representation for all counters and addresses. In an empty
pool, head remains a valid ring position. In a nonempty pool, every integer from
oldest through newest identifies a retained record. Increase sequence only when
publishing a new message. Fail explicitly on sequence or generation exhaustion.

Under a shared file lock, validate both controls and their geometry. Choose the
valid control with the greatest generation. One valid copy suffices. Equal
generations must describe the same state; conflicting states mean Corrupt.
If neither control validates, return Corrupt. Reject an unknown format identity
as unsupported. Never infer authoritative retained bounds from plausible rows.

Use Castagnoli CRC32C with reflected polynomial `0x82f63b78`, initial value
`0xffffffff`, and final xor `0xffffffff`. The bytes `123456789` produce `e3069283`.
For a control or checkpoint, checksum the complete fixed-width record, including
padding and LF, after replacing its own eight checksum digits with `00000000`.
A checksum detects accidental damage with its normal error-detection limits;
it provides no adversarial protection or replacement contents. Neither a JSON
line nor a 20-digit field has an assumed atomic write.

## Find a message

A checkpoint occupies 128 bytes and contains `kind:"checkpoint"`, a 20-digit
`seq`, a 20-digit absolute `at`, and eight checksum digits. An empty checkpoint
has seq=at=0 and a valid checksum. Store checkpoints only for positive sequence
multiples of 32. Checkpoint c occupies:

```text
slot = (c/32) % N
address = index_start + slot*128
```

Controls and records determine retention. Checkpoints help readers navigate.

For requested sequence q:

1. Reject q outside the retained range. For newest, use `last` directly.
2. Calculate c=`32*floor(q/32)`. If c<oldest, start at `tail` and sequence oldest.
3. Otherwise validate checkpoint c and check that its target record identifies c.
4. Follow complete record lengths until q. Verify each position and identity.

A valid file requires at most 31 earlier headers. For q=151 and c=128, skip
headers 128 through 150 inclusive: 23 earlier messages. Header 151 belongs to the
target. For oldest=108 and q=115, start at 108 and skip seven.

A missing, stale, or corrupt checkpoint never authorizes a different sequence.
Fall back to verified traversal from tail, or report Corrupt when a retained
record fails validation. Damaged hints fall outside the normal lookup bound.
Bound retries.

A record's length gives the next position. At `ring_start+R`, wrap to ring_start.
Wrap likewise when a short trailing gap contains whitespace instead of a header.
A follower keeps its next position, then checks current bounds and expected
sequence under the next lock. Reused storage must not masquerade as the old
message. To obtain newest n messages, seek once to `max(oldest,newest-n+1)` and
walk forward. These operations need no per-record backward pointer.

## Interpret a message record

The first 192 bytes use this exact key order and spacing:

```text
{"kind":"message","state":"C","seq":"<20>","time_ns":"<20>","body_bytes":"<20>","body_crc32c":"<8>","header_crc32c":"<8>",  "message":
```

`<20>` and `<8>` stand for the required digit strings. The two spaces before
`"message"` make the prefix exactly 192 bytes. The publishing pool assigns
time_ns as unsigned 64-bit Unix-epoch nanoseconds. body_bytes counts only the
compact message body.

After the prefix, write body_bytes UTF-8 bytes, enough ASCII spaces for alignment,
then the wrapper's closing `}` and LF. The allocated width is a multiple of 64.
The body's closing brace belongs to the body, separate from the wrapper suffix.

body_crc32c covers the body alone. header_crc32c covers all 192 prefix bytes with
its own checksum digits zeroed and state normalized to C. Leave body_crc32c's
digits unchanged during that calculation. Prepare and check the body outside the
writer lock; calculating the small header checksum can happen inside it. Count
separate checking passes until an implementation combines them correctly.

State W means unfinished; C means complete contents. Publication also requires
the controls to include the sequence. A complete record beyond newest remains
unpublished.

Under the read lock, check the header, sequence, lengths, bounds, and suffix,
then copy the payload. Release the lock before checking the snapshot's body
checksum and full JSON. Expose no value before those checks finish. Keep the
owner alive for children and borrowed spans.

## Understand the reference publication sequence

The saved description proposes this sequence. It supplies a design to review;
the fixture generator does not implement or test live publication or recovery.

Writers hold the exclusive pool lock from placement planning through publication.
They run hooks, encode, validate, and checksum the body before locking. Readers
hold shared locks for state observation and acquisition. Notify readers after
unlocking. Every memory update must also follow the host memory model.

The writer calculates placement and the next sequence. When it needs space, it
retires the oldest records or ring-end gap. Before reusing retired bytes, it
publishes the reduced range in both controls with increasing generations. Flush
mode waits for both retirement controls to persist before reuse. If all records
expire, oldest=tail=last=0; newest keeps its sequence counter.

The writer then clears retired records to JSON whitespace, writes the W prefix,
body, padding, suffix, and checksums, and changes state to C. It updates a
checkpoint when the new sequence is a multiple of 32. It publishes an alternate
control with the new positions, bounds, and higher generation.

For Flush, the proposed order saves the complete record and affected checkpoint
before saving the publishing control, then acknowledges success. Fast
acknowledges coherent in-memory publication and promises no power-loss survival.

After process interruption, a reader uses valid controls and ignores unfinished
or out-of-range records. A writer can clear orphan bytes before reuse. Invalid
retained data means Corrupt. A repair/export tool works on an explicit copy and
must not invent missing data. A flush error can follow publication; report an
unknown outcome and avoid automatic retries.

This sequence can expire old history before an interrupted append publishes a
replacement. Its additional flush waits also have a cost. The saved description
does not establish independent writeback of both controls or protection against
damage to neighboring retained bytes. We must resolve those limits before
promising durable behavior.

## Durability recommendation for review

**The latest recommendation uses a recovery journal for durable updates.** We
have not adopted it. It changes the storage protocol and needs a precise journal
format, recovery rules, fault tests, and performance measurements.

Consider appending message 201 to a pool that retains 100–200. The writer may
need to overwrite the oldest messages. Power loss can interrupt a message write,
a control update, or both. The earlier retirement step prevents old controls
from knowingly pointing at overwritten history. It does not supply replacement
contents if a physical write damages another part of the affected storage block.

On the inspected Mac, the two reference controls share a 16 KiB memory page.
Sharing does not demonstrate corruption, and a memory page need not match a
storage failure boundary. It gives us no reason to assume independent survival.
A larger gap between controls addresses their placement; retained message bytes
still need protection. [SQLite's storage assumptions](https://www.sqlite.org/psow.html)
explain interrupted writes and damage to neighboring bytes.

| Approach | Protection and cost |
|---|---|
| Separate controls and save one before changing the other | Keeps an untouched control under an explicit storage-boundary assumption. Adds little format machinery, but alone supplies no repair copy for affected message data |
| Keep one update in a recovery journal | Saves replacement contents for affected blocks before touching the pool. Adds a companion file, duplicate writes, ordered waits, and recovery code |
| Write and replace a complete pool | Keeps a complete previous file until replacement. Copies the whole pool and requires existing readers to switch files |

The journal recommendation follows this outline under the writer lock:

1. Prepare the replacement contents for every affected storage block, including
   controls, records, index changes, and clearing of expired data.
2. Save addresses, lengths, checksums, replacement contents, and a complete-update
   marker in the journal. Wait for durable storage before changing the pool.
3. Apply those replacements to the pool and wait for the pool to become durable.
4. Durably clear the journal, then acknowledge success. Finish cleanup before
   reusing the journal for another update.

After a crash, a complete pending journal tells recovery to apply the replacement
contents again. Repeating that write produces the same result. An incomplete
journal supplies no permission to have changed the pool. The detailed format must
make that distinction reliable across journal creation, reuse, clearing, and
recovery itself. It must protect complete blocks that a write could damage,
including neighboring retained bytes. It also needs a documented storage contract;
no software protocol can promise recovery from arbitrary device corruption or
false durability reports.

This approach draws on existing page-copy recovery techniques.
[MySQL's doublewrite buffer](https://dev.mysql.com/doc/refman/8.4/en/innodb-doublewrite-buffer.html)
saves pages before writing their final locations;
[SQLite's commit design](https://www.sqlite.org/atomiccommit.html) explains why
protection must include complete sectors.

A complete pending journal becomes part of the recoverable pool. Copying only the
main file can omit necessary information. The main file remains UTF-8 JSON; the
journal's exact encoding, block size, space bound, and self-description remain
open. Block boundaries can split UTF-8 characters, so an exact block-copy format
needs an explicit byte-preservation rule. The reference fixtures contain no
journal and establish none of these properties.

The recommendation also makes durability a pool-level choice. Durable pools
would protect every update; Fast pools would keep a weaker power-loss promise.
Allowing an unprotected Fast overwrite in a durable pool would undermine earlier
promises. This policy needs review before defining API options or mixed-mode
behavior. It differs from the reference's per-append choice.

The intended durable promise is that a successful append survives restart until
normal retention expires it. An interrupted append without a success reply can
still complete during recovery. Neither an I/O error nor a lost reply proves
rollback. Measure the extra writes and waits before choosing this protocol.

## Keep reader and platform behavior consistent

A snapshot survives ring overwrite and pool or stream closure. A follower tracks
its expected sequence. When expected<oldest, Continue resumes at oldest; Error
reports the inclusive range expected..oldest-1 and returns no later message in
that failed call. Detect the gap before tag or predicate filters. An initial read
without a requested sequence chooses the documented available start and invents
no earlier gap.

Notifications prompt a state check; bounded polling must also find commits.
Cancellation ends waits and preserves already reported progress. Slow readers
never prevent ring reuse.

Linux, macOS, and Windows adapters must give fields, byte positions, values, and
errors the same meaning. Use the host's locks, mapping rules, and durable flush
operations. On Windows, durable mapped writes need both mapped-view and
file-handle flush guarantees. Starting writeback alone does not establish
persistence. [Windows flush requirements](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-flushviewoffile)
Distinguish API return, process termination, and machine power loss in tests.
Network filesystems require separate evidence for lock and flush behavior.

Remote publication sends UTF-8 and an explicit completion request. The receiving
core checks the request and returns exact identity only after reaching that
completion point. A disconnect can leave the outcome unknown. Reliable streams
carry errors and gaps explicitly; UDP keeps its documented best-effort rules.
Adapters offer native values, text, and views. Browsers use a remote client.
Transport framing in the OS, TLS, and network protocols keeps its own format;
application messages and control envelopes use text.

## Extract and check a stopped reference file

Parse the guide and controls, verify checksums, and choose the greatest valid
generation. Keep complete valid messages within that control's retained range.
Sort by sequence and extract `message`. Fixed-width decimal strings sort in the
same order as their numeric values. Check lengths and header/body checksums.
`jq` can inspect and sort records but does not perform all integrity checks.
A future journal design must require recovery or a coordinated copy that includes
the journal before applying these extraction rules.

Conformance checks must cover:

- Encoding, byte positions, LF, escaped strings and NUL values, invalid Unicode,
  exact counters, signed integers, negative zero, duplicates, and byte markers.
- Minimum and huge-file geometry, checkpoint reuse, lookup bounds, retained
  ranges, newest reads, wrap, and every checksum.
- Process interruption, overwrite, flush errors, unknown outcomes, and power-loss
  recovery under the selected storage protocol.
- Missing-history policies, retained children, cancellation, and the same value
  meanings in every supported language and platform.

The `eval/` files supply exact examples and navigation checks. A production
implementation must add concurrency, recovery, lifecycle, and platform tests.

## Sources and decisions that remain open

The file carries its instructions, following the example of
[NRRD](https://teem.sourceforge.net/nrrd/format.html),
[Data Packages](https://datapackage.org/standard/data-package/),
[APE](https://justine.lol/ape.html), and [redbean](https://redbean.dev/2.2.html).
Plasmite borrows self-description without adding executable container behavior.
UTF-8 follows [JSON's interoperability rule](https://www.rfc-editor.org/rfc/rfc8259.txt).
This format uses LF-delimited objects; it does not claim
[RFC 7464's framing or media type](https://www.rfc-editor.org/rfc/rfc7464.txt).

Before adoption, settle durability, minimum size and guide overhead, checkpoint
spacing and placement, language conversion costs, and byte-heavy workloads.
The [overview](README.md) links the evidence. A hard cutover would require no
existing-file migration or dual-format support.
