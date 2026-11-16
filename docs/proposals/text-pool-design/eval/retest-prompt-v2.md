Use only this format description and explicit quiz inputs. Return one JSON answer object. No tools after ingesting this file.

# Candidate text pool contract — description for independent readers

**Status: proposed design, not adopted or implemented.** This description is
self-contained enough to interpret its worked fixtures. It specifies one candidate,
not a compatibility layer. File identity is `plasmite-text-1`; unknown identities
are rejected. Lite3-specific CLI modes disappear if adoption proceeds. Ordinary
CLI command syntax, JSON/YAML output schemas, filtering and exit behavior stay.

## 1. Bytes and values

All file and application-protocol text uses valid UTF-8, without a byte order
mark. The file uses LF (one byte 0x0a), never host newline translation. Open files
in byte-preserving mode on Windows. All offsets and lengths count **bytes**, from
file byte zero unless a field explicitly says relative. `雪` occupies three UTF-8
bytes; an emoji can occupy four. Character counts and JavaScript string indices
are not file positions. No Unicode normalization occurs. Reject invalid UTF-8,
unpaired surrogate escapes and NUL object keys. Strings may contain NUL values
through JSON escapes. Native objects use their language adapters' documented
serialization hooks; a native string is not implicit JSON source.

Payloads are compact JSON objects `{ "meta": {"tags": [strings]}, "data": object }`.
Whitespace outside strings is removed before publication. Preserve source key
order and duplicate occurrences when compacting explicit JSON. Every value must
validate, including discarded duplicate values. Lookup, enumeration and native
conversion all use the last occurrence of a duplicate key. Missing, null and a
wrong type differ. Depth counts the root at zero; containers at depth 32 fail.
Accept exact signed i64 integer tokens and finite binary64 decimal/exponent
values. Reject integer tokens outside i64; preserve negative zero as `-0.0`.

Counters/addresses in storage and application-protocol control records are
**20 ASCII decimal digits inside JSON strings**, representing exact u64 values.
Payload numbers retain the preceding i64/binary64 policy. Plain JSON.parse may
round large payload integers; JS adapters use a source-aware exact-number parser
and return BigInt beyond the safe integer range. Ordinary JSON.parse is sufficient
only when the application's values fit its native numeric semantics. The CLI
keeps its existing public JSON schema (including numeric sequence and RFC3339
`time`); its presenter converts exact internal identity without floating-point
rounding. That external presentation is separate from file/control field types.

`meta.types` is reserved for a map from RFC6901-style JSON pointers under `/data`
to the string `bytes/base64`. Escape `~` as `~0` and `/` as `~1` in pointer segments.
Marked values must be canonical padded base64 strings; validate alphabet, padding
and marker targets, and reject unknown type markers. Native conversion decodes
marked values to native bytes. Without a marker, `"AP8="` remains a string.
JSON output retains the marker and base64. No implicit date or object types exist.
Other application metadata may remain JSON; applications cannot redefine these
reserved fields. Byte validation counts as real work even for a selective reader.

## 2. Geometry and discovery

A version-1 file has requested size F, 16,384 <= F <= 2^63-1, further limited by
actual filesystem, mapping and allocation capabilities. Failure to map/allocate
returns an actionable resource error. No pool-size class or arbitrary smaller
cap belongs to the format. Huge owned-message results still require memory.

The following constants define the candidate:

| Symbol | Meaning | Bytes/value |
|---|---|---:|
| D | Static self-description region | 8192 |
| C | Each control slot | 1024 |
| H | D + two control slots | 10240 |
| E | Each checkpoint entry | 128 |
| K | Messages per checkpoint | 32 |
| P | Message prefix | 192 |
| M | Minimum allocated record width | 256 |

Compute N=`ceil((F-H)/(K*M+E))+1`, index_start=H,
ring_start=H+N*E, R=`64*floor((F-ring_start)/64)`.
Reject geometry with N<2 or R<M. Bytes after ring_start+R are whitespace.
This rule sizes the index for the maximum possible number of minimum-width
records, not an estimate of average JSON size. A record uses
`64*ceil((P+body_bytes+2)/64)` bytes. The smallest valid message fits M=256;
larger messages occupy more space. Each complete record must fit R. Records
never straddle the physical ring end.

Worked geometry: for **F=32768**, F-H=22528 and K*M+E=8320.
`ceil(22528/8320)=3`, then the extra entry makes **N=4**.
`ring_start=10240+4*128=10752` and **R=22016**.
The 8192-byte description and two 1024-byte controls total H=10240; do not add
another description/control area when calculating ring_start.

The first LF-terminated JSON object identifies the format and records F, all
region starts/widths, N, K, encoding and `offset_origin:"file-start"`.
It contains an embedded short readme: region/field meanings, chronological order,
CRC algorithm, lookup/publication rules, value extension, and offline extraction
instructions. It must fit D; pad unused space with ASCII spaces and end with LF.
Creation writes this region once. A website/schema URL may supplement it, never
replace the embedded instructions. Application descriptions/units/schema links
are optional and do not impose a schema on arbitrary payloads. The format guide
is data, not an executable shell/Python preamble. Its authoring target is enough
information for another programmer to write a reader without source access.

| Region | Absolute location |
|---|---|
| Description | [0,8192) |
| Control A | [8192,9216) |
| Control B | [9216,10240) |
| N checkpoint entries | [10240,ring_start) |
| Circular records | [ring_start,ring_start+R) |

Unused regions contain spaces and LF, never NUL-filled holes. Stable files are
streams of JSON objects separated by whitespace. Physical record order can wrap;
chronological order follows numeric sequence. Text editors that reformat data or
translate newlines invalidate saved byte addresses; use export/edit/import.
External modification and atomic live inspection by generic tools are outside
the contract. Cooperating Plasmite processes always obey pool locks.

## 3. Controls and checksums

A control is one fixed-width padded JSON object with kind `control`, exact string
fields `generation`, `oldest`, `newest`, `head`, `tail`, `last`, and `crc32c`.
`head` is the absolute next-write position; `tail` and `last` are absolute oldest
and newest retained-record positions. `newest` is the highest published sequence
counter, even if retirement leaves the pool empty. Empty means oldest=0,
tail=last=0, while head remains a valid ring position. Nonempty retained sequences
form every integer from oldest through newest. Generation increases on every
control publication, including retention-only publication; sequence increases
only for a committed new message. Sequence/generation exhaustion fails explicitly.

CRC32C means Castagnoli CRC: reflected polynomial 0x82f63b78, initial 0xffffffff,
final xor 0xffffffff, eight lowercase hexadecimal digits. `123456789` has checksum
`e3069283`. For controls and checkpoint objects, checksum the complete fixed-width
record including padding and LF, replacing its own eight checksum digits with
`00000000`. Never assume a 20-digit field or entire JSON line writes atomically.
CRC detects accidental torn/corrupt records; it is not an adversarial guarantee.

Readers hold a shared file lock, validate the two control CRCs and geometry, and
use the valid control with greatest generation. Equal generations must describe
the same state or the pool is corrupt. One valid control suffices. Neither valid
means Corrupt; do not guess live bounds by collecting attractive-looking rows.
A version mismatch produces an unsupported-format error, not an attempted parse.

## 4. Checkpoints and navigation

A checkpoint is a fixed 128-byte padded JSON record with kind `checkpoint`,
20-digit `seq`, 20-digit absolute `at`, and an eight-digit `crc32c`. Empty means
seq=at=0 with valid CRC. Save checkpoints only for positive sequence multiples
of 32. Checkpoint c occupies slot `(c/32)%N` at `index_start+slot*128`.
They accelerate addressing; controls/records establish what is retained.

For a lookup q: reject q outside retained bounds. Newest reads use `last` directly.
Otherwise compute c=`32*floor(q/32)`. If c<oldest, start at `tail` with sequence
oldest. Otherwise read and validate the checkpoint for c, then validate that the
record at `at` identifies c. Skip complete record lengths to reach q. At most 31
**earlier** record headers precede q in a valid file. A missing/stale/corrupt hint
never authorizes reading another sequence. Fall back to verified header traversal
from tail, or report Corrupt on invalid retained records; the normal lookup bound
does not apply to damaged hints. Do not retry forever.

Worked seek: q=151 uses checkpoint c=128 in slot `(128/32)%N`.
Headers **128 through 150 inclusive** precede target 151: **151-128=23** skipped
headers. Header 151 is the target's own header and does not count as an earlier
header. This is a count of skipped messages, not the difference between the first
and last skipped sequence. For oldest=108 and q=115, start at 108 and skip seven.

Record length yields the next position. Reaching ring_start+R wraps to ring_start.
If a short trailing gap contains whitespace instead of a header, wrap likewise;
never interpret padding as a message. A continuing follower retains its next
position and does not consult a checkpoint for each message. After reacquiring a
lock it verifies expected sequence and current bounds, so reused positions cannot
masquerade as the old message. No backward pointer is required. To obtain newest
n records, seek once to max(oldest,newest-n+1), then walk forward.

## 5. Message records

The first P=192 bytes use this exact key order, with no optional fields:

    {"kind":"message","state":"C","seq":"<20>","time_ns":"<20>","body_bytes":"<20>","body_crc32c":"<8>","header_crc32c":"<8>",  "message":

Here `<20>` and `<8>` stand for the specified digit strings, not literal text.
The two spaces before `"message"` make the prefix exactly 192 bytes. `time_ns`
is an exact u64 Unix-epoch nanosecond timestamp assigned by the publishing pool.
`body_bytes` counts only the compact message body, not prefix, padding or LF.
Immediately append body_bytes UTF-8 bytes, then zero or more ASCII spaces,
then the wrapper's closing `}` and LF to reach the allocated multiple of 64.
The body's own closing brace belongs to the body, not the wrapper suffix.

`body_crc32c` checks the body only. `header_crc32c` checks all 192 prefix bytes,
replacing its own checksum digits with zeros and treating state as `C`.
Body checksum/validation happen in preparation outside the writer lock.
Header checksum covers only fixed metadata and can be calculated inside it.
An initial implementation may use separate checksum and validation passes;
count both until an equivalent fused implementation exists.

State W marks an unfinished record; C marks complete contents. Validate prefix
identity/checksum, sequence, declared lengths, suffix and body checksum before
exposure. State C alone never proves publication: controls must include its
sequence in retained bounds. A fully written record beyond newest is unpublished.
Copy under the shared lock, release it, then check body CRC and full JSON on the
independent snapshot. Only header/bounds checks and the payload copy need hold
the read lock. Keep the owner alive for child/borrowed-value access.

## 6. Publication, eviction and interruption

All cooperating writers hold the exclusive pool lock from placement planning
through control publication. User hooks, JSON encoding, full preparation checks
and body checksum precede the lock. Notifications follow unlock. Readers use
shared locks only for state observation and independent acquisition.

The writer calculates the new sequence and placement. If needed, retire a prefix
of oldest complete records and/or the short ring-end gap. Before overwriting
retired bytes, publish the reduced retained range in **both** control slots with
increasing generations. In Flush mode persist both retirement controls before
reusing any retired bytes. This ordering prevents an old surviving control from
pointing to overwritten data after an interrupted reuse. If all records retire,
oldest=tail=last=0 while newest retains its sequence counter. An interrupted or
failed append may therefore expire old history without publishing a new message;
failed I/O does not promise rollback. This explicit semantic cost needs adoption
review and comparison with the current contract.

Clear retired records completely to JSON whitespace. Write the new W prefix,
body, padding/suffix and checksums; change record state to C. Update its checkpoint
when sequence is a multiple of 32. Publish an alternate control with new head,
oldest/newest/tail/last and higher generation. For Flush, persist complete new
record and affected checkpoint before persisting that publishing control. Only
then acknowledge Flush. Fast acknowledges after coherent in-memory publication;
it promises no survival of machine power loss. All memory publication steps must
respect the host memory model even though file locks serialize processes.

On restart after process interruption, use valid controls. Disregard unfinished
or out-of-range records. A writer may clear those orphan bytes before reuse;
it must never expose them as committed history. A damaged hint can fall back to
header traversal. Invalid data inside the retained range reports Corrupt. A
repair/export operation must work on an explicit copy and cannot fabricate data.
If no control survives, return Corrupt. The candidate does not promise recovery
from arbitrary filesystem/device failure. Flush I/O errors can follow publication;
return an unknown-outcome error and do not automatically retry.

The dual-control/retire-before-reuse mechanism addresses concrete interruption
while overwriting retained storage. Its additional Flush barriers may dominate
latency. It is a proposed mechanism requiring fault-injection tests and explicit
review, not a measured property of the earlier toy or a claim the current pool
is broken. Preserve the useful current guarantees; do not silently substitute
dirty-file refusal for equivalent behavior.

## 7. Slow readers, transport and platform rules

An acquired snapshot survives overwrite and pool/stream closure. A follower keeps
expected sequence. If expected<oldest, Continue resumes at oldest; Error reports
the missing inclusive range expected..oldest-1 and returns no later message for
that failed call. Detect this before tag/predicate filtering. The first read
without a requested starting sequence anchors to the documented available start;
it does not invent a gap before the reader existed. Notifications are hints;
bounded polling must still discover commits. Cancellation ends waits and retains
already reported progress. Slow readers never stop ring retirement.

The shared contract holds on supported Linux, macOS and Windows targets. Use the
host's file locks, mapping granularity and correct flush APIs; field encodings,
byte positions and value/error meanings do not vary by host. Windows durable
publication requires the mapped-view and file-handle flush guarantees, not merely
starting dirty-page writeback. Distinguish API completion, process interruption
and actual device/power-loss guarantees. Network filesystems are not an assumed
local IPC target; support requires separately established lock/flush behavior.

Remote publish sends validated UTF-8 with explicit durability. The receiving core
validates its own boundary before writing and returns exact identity after its
requested completion point. A disconnect can leave the outcome unknown. Clients
must not assume rollback or auto-retry. Reliable ordered streams carry explicit
errors/gaps; UDP remains best-effort with its documented arrival/duplicate rules.
Native results, JSON text and views are requested adapter outputs. A browser
cannot mmap a server's file. Network/TLS/OS transport frames need not themselves
be textual; the canonical application data and control envelopes are text.

## 8. Independent extraction and conformance

For a stopped pool or coordinated copy: parse the description and both controls,
verify checksums, choose highest valid generation, then keep only complete valid
message records within its retained sequence bounds. Sort by the numeric value
of seq (fixed-width decimal strings also sort lexically), and extract `message`.
Validate header/body checksums and lengths for correctness. `jq` alone can inspect
and sort JSON records but does not establish these integrity guarantees.
Generic tools reading live bytes bypass locks and have no consistent-view promise.

Conformance must include: UTF-8 byte positions, LF/no-BOM, escaped strings/NUL
values, invalid Unicode, exact counters/i64/-0, duplicate last-wins, reserved byte
markers, minimum/huge geometry, checkpoint reuse/lookup bound, oldest/newest/wrap,
header/body/control/checkpoint CRCs, process interruption at each publication
phase, overwrite retirement, Flush failure/unknown outcome, slow-reader policies,
retained-child lifetime and cancellation on all supported adapters/platforms.
`eval/` provides exact navigation/value fixtures and an independent geometry
oracle. It does not implement or certify the publication protocol.

## 9. Reason and remaining adoption gates

Readable text is the canonical durable representation. Private runtime indexes
can be rebuilt. Keep the static guide off the append hot path. APE/redbean show
how an artifact can carry context accessible through established tools; NRRD and
Data Packages show explicit field/encoding/schema descriptions. Borrow those
principles without embedding executable/polyglot behavior.
[APE](https://justine.lol/ape.html), [redbean](https://redbean.dev/2.2.html),
[NRRD](https://teem.sourceforge.net/nrrd/format.html),
[Data Package](https://datapackage.org/standard/data-package/).

UTF-8 follows the interoperable JSON encoding rule. This format uses LF-delimited
JSON objects rather than RFC7464 record-separator bytes; study that RFC's recovery
lessons without silently claiming its media type or framing.
[JSON](https://www.rfc-editor.org/rfc/rfc8259.txt),
[JSON sequences](https://www.rfc-editor.org/rfc/rfc7464.txt).

The independent workings of mapping and flush matter:
[Linux mmap](https://man7.org/linux/man-pages/man2/mmap.2.html),
[Windows durable flush](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-flushviewoffile).
A correct paper protocol still needs implementation fault tests and platform
measurements. Adoption remains undecided. In particular, seek stride, descriptive
area/minimum overhead, extra Flush work, real binding conversions and base64-heavy
loads need review. No existing-file migration or dual-format support belongs here.


QUIZ
{
  "instruction": "Use only the supplied format description and these inputs. Return one JSON object mapping each id to its requested value. No source/tools/hints. If behavior is unspecified, say UNSPECIFIED rather than inventing it.",
  "questions": [
    {
      "id": "Q01",
      "question": "Return [N, ring_start, R] for F=32768."
    },
    {
      "id": "Q02",
      "question": "Is F=16383 a valid version-1 pool size? Return boolean."
    },
    {
      "id": "Q03",
      "question": "Return [checkpoint_sequence, slot_number, checkpoint_absolute_at] for q=151 in this pool.",
      "inputs": {
        "oldest": "00000000000000000108",
        "N": 4,
        "checkpoint": {
          "kind": "checkpoint",
          "seq": "00000000000000000128",
          "at": "00000000000000027456",
          "crc32c": "e71d444b"
        }
      }
    },
    {
      "id": "Q04",
      "question": "How many earlier record headers must the valid seek from that checkpoint skip to reach 151? Return integer."
    },
    {
      "id": "Q05",
      "question": "For q=115 and oldest=108, return [starting_sequence,earlier_headers_skipped]."
    },
    {
      "id": "Q06",
      "question": "Return allocated record bytes for body_bytes=76."
    },
    {
      "id": "Q07",
      "question": "Return UTF-8 byte count of 雪😀, excluding any JSON quotes."
    },
    {
      "id": "Q08",
      "question": "A fully written state C record has seq=181 but selected controls say newest=180. Is it published? Boolean."
    },
    {
      "id": "Q09",
      "question": "Controls A generation=1100 valid CRC, B generation=1101 invalid CRC. Which slot defines state? Return \"A\", \"B\", or \"Corrupt\"."
    },
    {
      "id": "Q10",
      "question": "Follower expected=100, oldest=108, gap policy Error. Return [first_missing,last_missing,next_available]."
    },
    {
      "id": "Q11",
      "question": "Same follower with Continue. At what sequence does it resume? Return integer."
    },
    {
      "id": "Q12",
      "question": "A child already acquired a checked independent snapshot. Pool closes and ring overwrites its source. Does the child remain valid? Boolean."
    },
    {
      "id": "Q13",
      "question": "data.blob is \"AP8=\" with no type marker. Return \"string\" or \"bytes\"."
    },
    {
      "id": "Q14",
      "question": "meta.types maps /data/blob to bytes/base64 and data.blob=\"AP8=\". Return decoded byte integers."
    },
    {
      "id": "Q15",
      "question": "Return the marker pointer for a direct data key literally named a/b~c."
    },
    {
      "id": "Q16",
      "question": "JSON source data has x:9223372036854775808 followed by x:1. Does complete validation accept the source? Boolean."
    },
    {
      "id": "Q17",
      "question": "A valid checkpoint slot was overwritten unexpectedly and names the wrong sequence. Return \"trust it\", \"fallback\", or \"ignore retained bounds\"."
    },
    {
      "id": "Q18",
      "question": "Physical traversal reaches ring_start+R. What absolute position comes next for this F=32768 file?"
    },
    {
      "id": "Q19",
      "question": "No notifications arrive. Must bounded polling still discover committed messages? Boolean."
    },
    {
      "id": "Q20",
      "question": "May a writer reuse retired bytes before both retirement controls persist in Flush mode? Boolean."
    },
    {
      "id": "Q21",
      "question": "Return a JSON object with keys header_crc32c and state containing their exact normalized values when computing message header CRC."
    },
    {
      "id": "Q22",
      "question": "Does a failed/disconnected append guarantee rollback and authorize automatic retry? Boolean."
    },
    {
      "id": "Q23",
      "question": "Do Windows writers translate LF to CRLF in pool bytes? Boolean."
    },
    {
      "id": "Q24",
      "question": "Is this description evidence that the format is adopted or implemented in production? Boolean."
    },
    {
      "id": "H01",
      "question": "Return [N,ring_start,R] for F=65536."
    },
    {
      "id": "H02",
      "question": "For F=16385 return [N,R,unused_final_bytes]."
    },
    {
      "id": "H03",
      "question": "Return [checkpoint_sequence,slot_number,earlier_headers_skipped] for q=299, oldest=121,N=8."
    },
    {
      "id": "H04",
      "question": "Return allocated bytes for body_bytes=63."
    },
    {
      "id": "H05",
      "question": "Return allocated bytes for body_bytes=33."
    },
    {
      "id": "H06",
      "question": "Both valid controls have equal generation but disagree on oldest. Return \"A\", \"B\", or \"Corrupt\"."
    },
    {
      "id": "H07",
      "question": "A frame has valid header CRC and invalid body CRC. May a native value be exposed? Boolean."
    },
    {
      "id": "H08",
      "question": "A tag filter rejects the first available record after missing history. Should strict-gap detection still run first? Boolean."
    }
  ]
}
