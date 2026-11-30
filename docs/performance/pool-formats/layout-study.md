# Choose the plaintext record layout

**Prototype a short integrity line followed by the exact JSON message.** This
keeps the message usable with ordinary text tools, avoids rebuilding the
message envelope for JSON readers, and keeps binary field markers out of that
output. Keep the two publication controls and their independent checksums. The compact framing probe and the full-size descriptor prototype support
that direction. Combining compact framing with the publication path still
needs its own matched tests before a format decision.

## What a person sees

The current `plasmite-text-1` record stores the sequence and nanosecond time as
fixed-width strings outside the message. The JSON formatter reconstructs the
envelope a reader receives.

```json
{"kind":"message","seq":"00000000000000000001","time_ns":"01795464000123456789","body_bytes":"00000000000000000072","body_crc32c":"d984d436","header_crc32c":"10b7e3cc",  "message":{"meta":{"tags":[]},"data":{"ok":true,"sensor":"kitchen","temp_c":21.5}}  }
```

The two-line candidate stores a compact descriptor and then a message. The
first line gives the message length in hex and a checksum that covers both
lines with its own digits zeroed. `grep '"sensor":"kitchen"' | jq .` can
read the complete second line as the message. A typed byte field adds
`types` to the descriptor. An independent reader can use that map to decode
Base64 without changing the plain JSON output.

```jsonl
{"record":{"len":"00000079","crc32c":"f57e783e"}}
{"data":{"ok":true,"sensor":"kitchen","temp_c":21.5},"meta":{"tags":[]},"seq":1,"time":"2026-11-23T20:00:00.123456789Z"}
```

The trailer candidate puts integrity and type fields at the end of the
message. It is valid JSON and saves a few bytes. Readers locate the trailer
and splice the final brace to produce regular output. A person can use
`jq 'del(._plasmite)'` for the same projection.

```json
{"data":{"ok":true,"sensor":"kitchen","temp_c":21.5},"meta":{"tags":[]},"seq":1,"time":"2026-11-23T20:00:00.123456789Z", "_plasmite":{"crc32c":"01658b47"}}
```

## Space and scan measurements

The retention counts include current guide and control space and recalculate
checkpoint capacity from the shortest possible record in each candidate.
Counts derive from the actual encoded fixtures in a contiguous ring. They
exclude the small variation from a wrap gap. The current fixture matches
the measured 3,967 small messages in a 1 MiB pool. Both compact candidates
remove alignment padding. Reserving checkpoints more densely offsets their
small per-record savings on larger messages.

| Payload | Layout | Bytes for first record | Retained in 1 MiB | Retained in 8 MiB |
| --- | --- | ---: | ---: | ---: |
| Small reading | Current | 256 | 3,967 | 32,197 |
| | Descriptor and message | 171 | 5,755 | 46,461 |
| | Trailer | 156 | 6,273 | 50,617 |
| 1 KiB text | Current | 1,280 | 793 | 6,439 |
| | Descriptor and message | 1,162 | 859 | 6,970 |
| | Trailer | 1,147 | 867 | 7,033 |
| 16 KiB bytes | Current | 22,144 | 45 | 372 |
| | Descriptor and message | 22,024 | 45 | 368 |
| | Trailer | 22,009 | 45 | 367 |

An Apple silicon release-build probe checked CRC32C on every record and
compared complete emitted JSON bytes for every trial. Nine rotating samples
measured warm in-memory framing and output copies. This harness excludes
storage mapping, locks, full JSON/typed-marker validation, transport and
runtime work. Its rates quantify the cost of framing and reconstructing
output inside the experiment.

| Payload | Current records/s | Descriptor and message | Trailer |
| --- | ---: | ---: | ---: |
| Small reading | 10.83M | 37.45M | 47.58M |
| 1 KiB text | 5.44M | 7.66M | 7.64M |
| 16 KiB text | 535K | 612K | 512K |
| 16 KiB bytes projected as JSON | 416K | 456K | 389K |

A full implementation must check each expected sequence and its record bounds
before copying output. A checksum detects damage and cannot establish whether
a JSON document or a native-byte marker has valid semantics. Keep those checks
on a route that accepts external files. Check malformed length and checksum
strings before computing offsets. Use publication controls for ownership of
ring bytes and treat record integrity as a separate check. Validate format
invariants on real damaged and interrupted pools before changing alignment or
consolidating checksums.

The existing CLI and HTTP JSON encoders put outer fields in different orders.
A single exact-output line requires choosing a common order or keeping a
formatter for one projection. The prototype follows CLI order. Integrity
lines also separate successive message lines, so this design permits a
bounded gather of verified spans rather than a single contiguous range.
TLS still encrypts the response. Lite3 export and native byte-field reads
still require decoding.

## Compact pool experiment

The compact pool kept 44% more small readings and served full small-record
reads faster on the Mac. Small tag-filtered scans and 16 KiB Rust writes
slowed down. Keep the layout experimental. A short header whose checksum
covers only the bytes needed for navigation is the next useful comparison.

The experiment uses separate file magic, `plasmite-text-compact-probe`.
Each record has an integrity line and the exact JSON message line. The
integrity line starts with a 47-byte prefix that holds an eight-digit hex
length and an eight-digit CRC32C. The length counts the bytes after the
prefix, excluding the final line ending. The checksum covers both lines
including their line endings, with its own digits set to zero. Optional
byte markers live on the integrity line. The message line holds the
unsigned sequence, canonical UTC time, metadata and data. The pool
reuses the two publication controls and writes no alignment padding in
the ring. The 2.0 format specification continues to describe
`plasmite-text-1`.

| Wrapped fixture | Baseline 1 MiB | Compact 1 MiB | Baseline 8 MiB | Compact 8 MiB |
| --- | ---: | ---: | ---: | ---: |
| Small JSON reading | 3,967 | 5,716 | 32,197 | 46,397 |
| 1 KiB text | 793 | 858 | 6,439 | 6,969 |

Seven paired ARM64 Mac release trials measured complete CLI and
certificate-verified loopback HTTPS reads, and Rust feed. The small read
pool held 22,000 records. The large read pool held 1,600 records with
16 KiB text fields. Each trial checked every returned sequence and value.
The table gives the median change in throughput across the pairs.

| Workload | Small readings | 16 KiB text |
| --- | ---: | ---: |
| Full CLI fetch | +37% | +2% |
| Full HTTPS fetch | +19% | −2% |
| CLI fetch with a 1% tag match | −22% | +4% |
| HTTPS fetch with a 1% tag match | −9% | −2% |
| Rust feed | −4% | −31% |

The differences for 16 KiB reads varied across the paired runs. Both
builds returned identical HTTPS bytes. The compact CLI emits the stored
line in the order HTTPS uses, so the CLI check compares JSON values.
One checksum means that finding or retiring a record checks its full
payload, including on the write path. The experiment also changes record
alignment and builds the wire envelope during a write. The trials give
their combined cost.

The Rust tests interrupted writers before and after publication and
checked copies with mismatched controls and records. The CLI emitted the
exact stored line at sequence 9,007,199,254,740,993 and at
18,446,744,073,709,551,615. The offline extractor also recovered those
identities, and a further append at the upper limit left the pool intact.
`grep` and `jq` read the payload directly from the stopped file. The
tests preserve the exact decimal sequence without using a JavaScript
number. Physical power loss, the separate effect of alignment padding,
and typed-byte retention still need measurements.

The archive contains the source patch, exact record guide, raw samples
and check logs. Restore it with
`python3 scripts/benchmark_catalog.py restore pool-formats compact-two-line-mac /tmp/plasmite-compact-layout`.

## Separate checksums recover most of the large-write cost

The refinement adds an 18-byte checksum field to the integrity line and a
checked marker length for typed messages. To find, retire or append past a
record, the pool checks its length, type marker location, sequence and time
without scanning the body. A reader that consumes the record verifies the
whole body as well. The second line still holds the exact JSON message.

The matched Mac run compared all three builds in shuffled order. Splitting
the checks lifted Rust feed for 16 KiB prompts from 60,000 to 82,000 messages
per second, a 35% paired gain. The current layout reached 88,000 messages per
second. Small feed ran 6% slower than the current layout across the same
trials. Full small-message reads ran 44% faster through the CLI and 15% faster
through certificate-verified loopback HTTPS. With a 1% tag match, the scan
ran 23% slower through the CLI and 12% slower through HTTPS. The split
therefore fixes most of the large-write penalty and leaves the sparse-read
penalty. It leaves full 16 KiB reads within the spread of the paired runs.

| Messages retained after wrap | Current layout | Compact, one checksum | Compact, separate checksums |
| --- | ---: | ---: | ---: |
| Small readings, 1 MiB | 3,967 | 5,716 | 5,202 |
| Small readings, 8 MiB | 32,197 | 46,397 | 42,225 |
| 1 KiB text, 1 MiB | 793 | 858 | 848 |
| 1 KiB text, 8 MiB | 6,439 | 6,969 | 6,888 |
| 16 KiB native byte field, 1 MiB | 45 | 44 | 44 |
| 16 KiB native byte field, 8 MiB | 372 | 367 | 368 |

The native-byte workload published 1,000 identical 16 KiB fields through
Rust and checked every retained byte and sequence. Compact records make
room for more small readings. Their larger checkpoint region leaves less
room for 16 KiB byte fields in these pools.
Typed-byte retention samples and reproducer (evidence archive `plaintext-typed-layout-retention-mac-2026-11-23.tar.gz`)

Focused tests covered interruption before and after publication, mixed
controls and frames, and distinct routing and body damage. CLI and offline
export preserved native bytes and exact sequences above 2^53 and at the u64
limit. The process tests cannot establish physical power-loss behavior.
The separate effect of removing alignment padding and platform timings
beyond macOS remain open. The experimental format has
its own identifier. Samples, reproduction and source (evidence archive `plaintext-compact-routing-mac-2026-11-23.tar.gz`)

## Real CLI, HTTPS and feed comparisons

A separate prototype kept the current 180-byte descriptor and 64-byte
alignment and added a standalone JSON line for untyped messages. It used
HTTP's existing `seq`, `time`, `meta`, `data` order in both read paths.
The production CLI and certificate-verified loopback HTTPS endpoint emitted
the checked line from the owned frame. This isolates the direct-output
benefit from changing alignment or compacting the descriptor.

Seven paired Mac trials used identical message values and stable time per
sequence. They verified every returned field and tag and the final HTTPS
control. HTTPS output matched byte for byte across builds. CLI JSON matched
by value. The experimental CLI output places fields in a different order.
The filtered jobs select 1% of messages and report the scan rate. Full-value
Rust feed trials use the existing public API and check every sequence.

| Workflow | Small readings | 16 KiB text |
| --- | ---: | ---: |
| CLI fetch, all messages | +43% | +3.5% |
| HTTPS fetch, all messages | +22% | +6.2% |
| CLI fetch with a tag | -5.2% | +2.5% |
| HTTPS fetch with a tag | -5.0% | +2.4% |
| Rust feed | -4.0% | -2.7% |

Changes are the medians of paired throughput differences. The read gain is
largest when the consumer reads many small messages as JSON. Writers take
on extra work to prepare the line. Filtered reads still check the timestamp
and data in records that produce no output. The compact framing numbers
above do not describe the full-size descriptor prototype's retention.
The tested prototype passed focused Mac pool and publication checks. A
production version still needs the complete integrity, byte-field, writer,
and platform checks. End-to-end samples and candidate source (evidence archive `plaintext-line-e2e-2026-11-23.tar.gz`)

## Two-line records with alignment

The November 30 candidate preserves 64-byte alignment. Each record has an
integrity line followed by the JSON line the CLI and HTTPS return. The small
reading in this run used 320 bytes per record in both formats, excluding the
guide, controls, and checkpoints. A stopped pool's message lines matched the
CLI output byte for byte and passed `grep | jq`.

The Apple silicon Mac ran seven alternating timed trials after warm-up.
Ranges show the lowest and highest trial rates in thousands of records
per second. Read rates count scanned records. The tag filter returns one
message per hundred.

| Workload | Wrapped JSON record | Two-line record |
| --- | ---: | ---: |
| CLI catch-up, small JSON | 1,036 (707–1,091) | 1,000 (951–1,074) |
| HTTPS fetch, small JSON | 640 (478–704) | 622 (565–651) |
| CLI tag scan, small JSON | 2,018 (1,951–2,039) | 1,420 (1,367–1,519) |
| HTTPS tag scan, small JSON | 1,118 (1,016–1,131) | 889 (852–906) |
| CLI catch-up, 16 KiB JSON | 47.0 (42.5–49.3) | 47.7 (42.3–51.4) |
| HTTPS fetch, 16 KiB JSON | 62.0 (54.4–63.9) | 57.1 (48.4–57.4) |
| Rust feed, small JSON | 335 (303–340) | 306 (294–311) |
| Rust feed, 16 KiB JSON | 57.1 (49.1–58.5) | 53.1 (49.8–56.3) |

Both lanes used 2.0 working builds. The runner checked every returned JSON
value, every write sequence, and the exact HTTPS response bytes across
both layouts. Small-message tag scans took the largest hit. The aligned
record grew no larger for this fixture. The current read path checks the
new line even when the tag filter skips it.

Restore the trial data, artifact hashes, and scripts with
`python3 scripts/benchmark_catalog.py restore pool-formats two-line-records-mac OUTPUT`.

## Record padding

Brandon chose to keep 64-byte alignment for 2.0 on November 30, 2026.
The [plaintext format specification](../../../spec/plaintext/v1/SPEC.md)
defines the aligned record layout.

Seven paired, alternating release-build trials on an Apple silicon Mac
compared the same two-line format with and without record alignment.
The pool wrapped in every trial. The Rust writer checked every receipt.
Each catch-up pass verified the sequence and every data field in the
retained range, including the native bytes. Median rates below are in
thousands of messages per second. Parentheses show the trial range.

| Pool and message | Retained, 64-byte → compact | Feed, 64-byte → compact | Catch-up, 64-byte → compact |
| --- | ---: | ---: | ---: |
| 1 MiB, small reading | 3,173 → 3,403 | 190 (184–203) → 189 (177–203) | 733 (723–753) → 730 (722–750) |
| 1 MiB, 1 KiB text | 755 → 782 | 178 (176–187) → 174 (168–187) | 603 (595–614) → 601 (597–614) |
| 1 MiB, 16 KiB bytes | 45 → 45 | 36 (34–46) → 37 (34–44) | 53 (50–58) → 54 (38–60) |
| 8 MiB, small reading | 25,758 → 27,627 | 194 (184–204) → 195 (186–199) | 731 (715–753) → 738 (723–752) |
| 8 MiB, 1 KiB text | 6,132 → 6,359 | 180 (178–190) → 180 (174–188) | 602 (598–617) → 603 (597–615) |
| 8 MiB, 16 KiB bytes | 371 → 370 | 38 (35–45) → 42 (35–44) | 55 (52–61) → 56 (53–59) |

The compact trial kept one checkpoint per 32 possible minimum-size
records. It used 135 slots instead of 125 in the 1 MiB pool and 1,083
instead of 1,008 in the 8 MiB pool. The larger table used 9,600 additional
bytes in the 8 MiB pool. That cost outweighed the saved padding for the
16 KiB attachment. The interrupted append and damaged-file tests passed in
the compact trial. The tests exercise process interruption and mixed file
contents. Physical power-loss validation remains open.

Restore the experiment with
`python3 scripts/benchmark_catalog.py restore pool-formats alignment-arm64-mac OUTPUT`.

## Large pools

A sparse 50 GB file on the Mac allocated 4 KiB and created in under 1 ms.
Sparse holes made BSD `grep` and `rg` emit a binary-file notice in both the
fresh and partially full fixtures. Piping that notice to `jq` failed. A
fixture extended with real JSON lines passed both tools before and after
its simulated wrap. This experiment measures file allocation and text-tool
behavior. It does not validate a growable Plasmite pool or prove Windows
mapping behavior. The current sequence checkpoints also reserve about
769 MB before the ring in a 50 GB file, so retaining that physical placement
would still leave a hole or significant up-front work before the first record.

For a large-file prototype, use progressive growth and store derived
checkpoints in segments near their records, or keep the optional index
separate from published records. Test an old reader mapping during file
extension, a crash after extension before publication, a failed extension
when disk space runs out, and the first wrap. Keep operating-system tests
explicit because mapping growth and flush behavior vary. A format decision
should state whether tens-of-gigabytes support is required before release.

For time selection, store each complete 32-record block's maximum time and
search a tree of maxima over active blocks. Scan the oldest partial block
first and the newest partial block last. In a synthetic test of 2,097,189
retained records with an expired highest time, a match near the newest record
read 34 timestamps. Linear search visited more than two million. A separate
wrap simulation matched a linear oracle across equal times, backward steps,
and an expired forward jump. The prototype builds an in-memory tree. A
persistent version must change block generations as the ring retires records,
validate the derived index, and bound the scope and latency of any fallback.

## Decisions before freezing the format

| Risk | Recommendation |
| --- | --- |
| Sequence, time and address ranges | Keep monotonic `u64` sequence identity and unsigned nanoseconds without truncation. The current file geometry caps checkpoint slots at `u32::MAX`. Pool mapping also caps file size at `isize::MAX`, including below 2 GiB on ARMv7. Linux already uses two 32-bit atomics for the wake hint. Treat it as an optimization without a role in record recovery. |
| Record size | The current frame validator caps encoded bodies at 256 MiB. Define encoded and native payload limits together because Base64 expands the body. A short length field must cover the accepted encoded maximum with a smaller checked limit before offset arithmetic. |
| JSON numbers and strings | Preserve signed 64-bit integers and finite binary64 values, including negative zero. State that generic JSON tools can round integers beyond their exact range. Keep rejecting raw NULs, invalid UTF-8 and lone surrogate escapes. Keep the documented last-wins input rule unless a specific interoperability problem warrants changing it. Test duplicate keys separately on input and in canonical files. |
| Future fields | Name mandatory features in `requires` and reject unknown mandatory features. Document marker names and interpretations. Keep type markers attached to the data they describe, checksum them, and reject unknown marker meanings. A producer build string can aid diagnosis as optional metadata. The format identifier determines how a reader interprets file bytes. |
| Crash and durability | Preserve two checked publication controls and define when a record becomes visible. Write the validated payload and its checksums before publishing its sequence. Durability under reordered power-loss writes needs independent evidence and a separately stated guarantee. |

## Current writer profile

A preliminary Mac stack sample of a checked Rust 16 KiB Lite3 handoff found
604 of 2,431 samples inside the writer's construction of its returned
plaintext message. Parsing and checking the just-encoded body accounted for
397 samples, and Base64 decode and its preparation for 186. That points to
avoiding repeated producer-side work before trading out the codec or reducing
integrity checks. A decimal-field trial preserved the format and moved the
median of paired small Rust runs by about 2% within noisy repeats. It stays an
experiment.

The raw evidence archive (evidence archive `plaintext-layout-study-2026-11-23.tar.gz`)
holds the sample layouts, trials, profile and reproduction notes.
