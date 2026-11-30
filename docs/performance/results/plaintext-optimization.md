# Plaintext pool optimization trial

## Shared fast paths

The Lite3 builder grows straight to a capacity that can hold a large byte or
string field. The shared JSON formatter writes Base64 straight to its output
buffer. Both changes apply to binary pools.

Seven alternating Mac trials read and checked Python messages through a
separate pool handle. The CLI fetched a retained set of 3,000 records and
produced byte-identical JSON output on both builds. Rates are median messages
per second.

| Workload | Baseline | Shared improvements |
| --- | ---: | ---: |
| Python feed, small JSON | 277,284 | 277,508 |
| Python feed and read, small JSON | 171,168 | 170,636 |
| Python feed, 16 KiB bytes | 186,754 | 231,560 |
| Python feed and read, 16 KiB bytes | 108,217 | 116,117 |
| CLI fetch to JSON, 16 KiB bytes | 41,978 | 62,763 |

Use `benchmark_catalog.py restore shared-binary-fast-paths mac OUTPUT` to
recover the runner and samples. The baseline source is `109b222`. The archive
holds the candidate source patch and exact library hashes.
Shared benchmark archive (evidence archive `shared-binary-fast-paths-2026-11-22.tar.gz`)

### Go and Node publishing

Seven alternating Apple silicon runs used the public local APIs, with
Go 1.27.3 and Node 26.13.0. Each publisher checked every returned sequence.
The large message carried 16 KiB of native bytes in a Go slice or a Node
Buffer. These timings cover publishing into a 1 MiB binary pool and
reading the assigned sequence. Both variants used the same binding code.

| Binding and workload | Baseline messages/s | Current messages/s |
| --- | ---: | ---: |
| Go, small JSON | 298,540 | 296,245 |
| Go, 16 KiB bytes | 141,431 | 160,144 |
| Node, small JSON | 93,296 | 93,170 |
| Node, 16 KiB bytes | 67,477 | 72,514 |

The baseline uses `109b222` and the current library uses `15b3bb1`. Restore
the harness and raw results with
`python3 scripts/benchmark_catalog.py restore shared-binary-fast-paths go-node-mac OUTPUT`.
Go and Node benchmark archive (evidence archive `go-node-binary-publish-2026-11-22.tar.gz`)

### Streaming JSON into the CLI

Local `plasmite feed` sends parsed data to the checked builder and renders a
JSON receipt directly from the returned message. This removes the extra
serialization and parsing between those operations. It still flushes each
receipt so a process waiting for an acknowledgment can proceed.

In seven paired runs on this Mac, one CLI process read JSON from stdin and
wrote one receipt per message. The harness checked every sequence, tag,
and data value. The comparison used `8c636a4` as its baseline.

| Workload | Baseline messages/s | Candidate messages/s |
| --- | ---: | ---: |
| Small JSON reading | 154,246 | 173,345 |
| 16 KiB JSON | 13,056 | 16,139 |

CLI feed samples and harness (evidence archive `cli-json-feed-2026-11-22.tar.gz`)

## Publishing ready bursts

Publishing 100 small JSON messages with one lock and one wakeup made the
plaintext producer 7.3–12.3 times as fast as individual feeds on this Mac.
For the 1 KiB fixture, it was 3.6–7.7 times as fast. Each message still got
its own sequence, time, and checksum.

Median verified writes per second for ready 100-message bursts:

| Payload and writers | Binary 1.3.0 | Binary 2.0 single feed | Plaintext single feed | Plaintext batch |
| --- | ---: | ---: | ---: | ---: |
| Small JSON, 1 | 66k | 362k | 271k | 1.98M |
| Small JSON, 4 | 137k | 288k | 186k | 2.29M |
| 1 KiB JSON, 1 | 62k | 315k | 223k | 796k |
| 1 KiB JSON, 4 | 129k | 218k | 167k | 1.28M |

Ten-message batches already beat single feeds in every run shape. With four
writers and 1 KiB messages, going from 100 to 1,000 per batch cut throughput
from 1.28M to 939k messages/s, while p99 time to receive all batch receipts
rose from 0.48 ms to 5.44 ms. This supports keeping batches small when work
already arrives in bursts.

The experiment checks the whole batch before writing, writes to free space,
then updates one control. Two live followers received every message in a
separate test. The process interruption test saw the original history before
publication and all records after publication. An invalid or oversized batch
left the pool unchanged.

Each timed trial uses fast durability and a fresh 24 MiB pool. Together, 144
trials verified 1,728,000 messages after timing. The experiment covers producer
capacity before the pool fills. It needs a wrap and retention design before it
can cover sustained writes. The timings leave out the wait to collect a burst
from a pipe and the cost of active readers.

Restore the source patch, workload, and exact samples with
`python3 scripts/benchmark_catalog.py restore plaintext-optimization mac-bursts OUTPUT`.

### Ready bursts after the pool fills

The speedup held when writers had to wrap a 1.5 MiB pool and reclaim space.
With four writers and ready batches of 100, the prototype reached 2.23M
small messages/s and 1.30M 1 KiB messages/s. The corresponding plaintext
single-feed rates were 189k and 167k. Binary 2.0 reached 292k and 240k,
and Binary 1.3.0 reached 140k and 129k.

A batch occupies one contiguous region. Wrapping a group can leave unused
bytes at the end of the file. With groups of 100, the test retained 4,700
small messages versus 4,786 with single feeds, and 1,100 1 KiB messages
versus 1,139. Groups of 1,000 cost more history. For four writers with
1 KiB messages, p99 time to finish a ready burst rose from 0.50 ms at
100 to 5.93 ms at 1,000, and throughput fell to 996k messages/s.

The 144 timed producer trials checked every assigned sequence and every
retained message after repeated wraps. A separate paced follower verified
all 2,500 messages across wraps. A paused follower received `RetentionGap`
and used its `next_seq` to read the first retained message. Interruption
tests preserved a verified suffix at three stages. An interruption after
retirement can shorten the older history before any new sequence appears.
The final control makes the new batch visible together.

A streaming CLI has two additional timing promises. A valid input record
commits before a later invalid record fails. A process can also send one
line and wait for its receipt before supplying the next. Counting on more
stdin to fill a batch would stall that exchange. Publishing a batch before
writing stdout can also commit extra messages before detecting that the
downstream pipe closed. The trial uses ready batches in a scratch build
and does not measure those pipe behaviors.

Restore the wrapped run, source patch, and tests with
`python3 scripts/benchmark_catalog.py restore plaintext-optimization mac-bursts-wrap OUTPUT`.

## Checked implementation

The plaintext branch candidate keeps direct Base64 encoding and the faster
latest-message and pool inspection paths. Encoding checks its output size and
reports allocation failures. Reading still validates the stored body. A writer
validates the returned message before publishing it.

Seven alternating runs on the same Apple silicon Mac compared the checked
candidate against the existing plaintext build. Each Python run used the public
API and wrapped its 1 MiB pool. Numbers are median messages per second.

| Workload | Previous feed | Checked feed | Previous feed and read | Checked feed and read |
| --- | ---: | ---: | ---: | ---: |
| Small JSON reading | 192,134 | 190,346 | 127,338 | 128,277 |
| 16 KiB Python bytes | 36,161 | 56,215 | 23,906 | 33,006 |
| 16 KiB explicit Lite3 | 36,127 | 55,612 | 23,075 | 31,378 |

In a separate Rust trial, a reader on its own handle fetched and checked the
latest 16 KiB message in 6.43 µs, down from 9.36 µs. Inspecting a pool with
16 KiB boundary messages took 19.28 µs, down from 24.51 µs. The archive includes
these trials and the writer-cache and Linux wake experiments. The writer cache
and alternate wake protocol stayed in the experiments.
Checked benchmark archive (evidence archive `plaintext-checked-fast-paths-2026-11-22.tar.gz`)

## Copy and checksum in one pass

The existing writer checks and encodes input in private memory. It
computes CRC32C before taking the append lock and copies the finished bytes
into the ring. The trial uses each loaded word for both CRC32C and the
mapped write after retiring overwritten records. It uses the same file
format and publishes the control only after writing the complete record.

Nine alternating pairs per host measured the public Rust and native
Python APIs with small JSON readings and messages carrying 16.5 KiB text.
The feed path checked each receipt's sequence and the last stored value.
The handoff path checked each message in full on a live reader. Each row
below gives median messages per second. Percentages use paired runs.

| Interface and workload | Mac before → trial | Debian ARM64 before → trial |
| --- | ---: | ---: |
| Rust feed, small | 229,959 → 229,918 (+0.0%) | 489,001 → 486,407 (−0.2%) |
| Rust feed, text | 72,905 → 73,191 (+0.4%) | 94,078 → 95,331 (+0.8%) |
| Rust handoff, small | 175,572 → 174,444 (+0.0%) | 330,084 → 330,873 (+0.5%) |
| Rust handoff, text | 46,537 → 46,337 (−0.4%) | 57,473 → 58,159 (+1.1%) |
| Python feed, small | 202,125 → 200,481 (−0.9%) | 371,125 → 376,637 (+0.8%) |
| Python feed, text | 67,767 → 68,905 (+1.5%) | 84,400 → 84,142 (−0.3%) |
| Python handoff, small | 144,454 → 144,778 (+0.3%) | 227,612 → 226,139 (−0.2%) |
| Python handoff, text | 41,680 → 41,701 (+0.3%) | 48,700 → 48,573 (+0.0%) |

Keep the bulk copy inside the append lock and the checksum outside it. The
largest paired improvement was 1.5%, and the combined loop would move checksum work
inside every writer's critical section. Input that fails near the end must
leave existing history intact. The wrapped-pool test checks this for invalid
JSON, an out-of-range integer, and a nonfinite native value. The independent
reader verified every retained record from four stopped, wrapped trial pools
on each host. The Mac trial passed all eight plaintext integration tests.
The archive holds the patch, harness, raw samples and build
hashes.

```sh
python3 scripts/benchmark_catalog.py restore plaintext-optimization one-pass-write OUTPUT
```

## Original prototype

The combined prototype beats the released binary 1.3 adoption baseline on
the Mac. For a 16 KiB Lite3 round trip, it raises plaintext throughput from
23.9k to 41.8k messages/s against 33.9k on binary 1.3. Direct Base64 output and
upstream SIMD get to 33.0k. Deferring the producer's parsed receipt accounts
for the rest of the measured gain.

## Matched application measurements

Apple silicon macOS 27.2.1, CPython 3.12.14, public Python operations. Each
variant ran nine interleaved samples in fresh 1 MiB pools. The harness
checked every returned sequence, verified every handoff value or Lite3
export, and checked that each pool overwrote earlier records. Each 16 KiB
run published 6,000 messages. The others published 14,000. The measured
handoff used a live follower and completed each read before the next feed.
The producer used only the sequence in its receipt.

Numbers are feed / checked handoff in thousands of messages per second.

| Workload | Binary 1.3 | Current plaintext | Direct Base64 + upstream SIMD | Plus deferred receipt parse |
| --- | ---: | ---: | ---: | ---: |
| Small JSON reading | 47.8 / 38.9 | 201.1 / 132.2 | 200.5 / 133.1 | 212.2 / 138.4 |
| 1 KiB JSON | 42.4 / 33.6 | 173.7 / 114.4 | 173.1 / 114.0 | 189.4 / 120.3 |
| 64 B Python bytes | n/a | 171.3 / 111.0 | 170.6 / 110.0 | 193.2 / 118.9 |
| 16 KiB Python bytes | n/a | 37.6 / 24.6 | 59.2 / 34.7 | 98.0 / 45.1 |
| 64 B explicit Lite3 | 61.7 / 53.4 | 152.8 / 101.8 | 150.7 / 102.3 | 168.9 / 107.8 |
| 16 KiB explicit Lite3 | 39.0 / 33.9 | 37.4 / 23.9 | 58.6 / 33.0 | 96.1 / 41.8 |

Released 1.3 handles bytes through explicit Lite3. Its ordinary Python
dictionary feed accepts JSON values. Linux, Windows, Pi hardware, and
multi-process wake latency remain unmeasured for these changes. Previous
cross-platform trials used different code and larger pools.

## Why the changes help

- The Base64 alphabet is ASCII. None of its characters needs escaping
  inside a JSON string. Emit into the destination buffer between quotes.
  The first sweep separated that from vector acceleration. Direct scalar
  writing alone raised the 16 KiB native-bytes feed rate from 37.7k to 47.6k.
  Upstream Base64 0.23.1 supplies runtime-dispatched NEON and AVX2 with
  scalar fallback. Compact payloads still use the scalar path. The scratch
  NEON implementation served as an independent comparison. The maintained
  library avoids carrying custom intrinsics in Plasmite.
  [Upstream Base64 SIMD engines](https://github.com/marshallpierce/rust-base64#simd-acceleration)
- Python, Node, and Go typically provide an already-checked native view.
  Once the writer serializes and publishes it, the current receipt path
  immediately parses those bytes back into an owned snapshot. A
  sequence-only publisher never sees the parsed object. Deferring that
  work keeps the owned canonical body and parses it when the producer
  asks for fields, tags, JSON, or Lite3. The follower still validates and
  parses bytes read from the pool. The prototype retains no extra receipt
  encoding. At 768 retained receipts with 16 KiB byte fields, median peak
  process RSS fell from 96.9 MiB to 49.3 MiB when the publisher read only
  seq. Reading data from all receipts put both at about 113 MiB.
- Base64 is only part of the remaining gap. Existing native writers build
  Lite3 then walk it to create the canonical JSON and byte-type markers.
  A shared plaintext builder for the existing language input operations
  can emit canonical UTF-8 and type markers without that intermediate.
  Use one canonical traversal and preserve duplicate handling, negative
  zero, and exact integer values.
- The shared checked JSON representation currently owns the body plus an
  allocation for parsed strings. The next reader experiment can use a
  validated offset index over the owned UTF-8 body. Ordinary unescaped
  strings can reference the original bytes. Escaped strings and byte fields
  need typed access or conversion. Keep syntax and type validation before
  delivery. Go can reuse that index instead of rebuilding a native parser
  on each later view call. Node's bulk native JSON conversion must prove
  the subtree contains no typed bytes or integers that binary64 would round.
  Benchmark full materialization separately from a selected field.
- A mapped ring can overwrite records while a caller holds a message.
  Span reads while the pool lock protects the ring can reduce copies for
  CLI emission and blocked-read checks. Keep an owned snapshot for values
  that outlive the lock. Page-level writeback changes affect flush-heavy
  calls. Compare them independently against the existing recovery and
  overwrite contract. The existing cross-platform paced trials already show
  responsive wakes. Measure an idle-to-message or many-reader problem
  before replacing a notifier.

## Checks and source

The Base64 tests compared actual bytes across vector and scalar boundaries
and exercised invalid characters, misplaced padding, and nonzero unused
bits. The Rust text tests checked sender, forwarded data, nested typed bytes,
signed i64 limits, negative zero, and byte-identical JSON and Lite3 exports.
The Python receipt check also compared a writer's receipt with the
follower's message, including a forwarded copy and Unicode values.

Start with the direct Base64 patch. The deferred patch measures the value of
avoiding the producer parse, but its infallible internal accessor assumes the
generated body always parses and calls expect if it does not. Before merging,
preserve errors at the right boundary and handle parser allocation failure.
The writer-generated body and reader rejection behavior need the full
release-gate coverage. No product branch or pool format changed in this
trial.

- `upstream-base64.patch` applies to `4dc5219`.
- `deferred-receipt.patch` follows that patch.
- `final-sweep.log` and `samples.json` hold the final table and raw samples.
  The baseline library came from `8e72329`, which has identical product
  source to `4dc5219`. The binary baseline is the `v1.3.0` tag at
  `04db8c0`. The JSON samples record library hashes.
- `base64-sweep.log` and `base64-samples.json` separate the direct scalar
  change and independent NEON trial. `deferred-sweep.log` and
  `deferred-samples.json` confirm the larger gain with both SIMD versions.
- `bench-sweep.py released baseline upstream-only upstream` reproduces the
  final sweep with the matching CPython and staged scratch variants.
  `receipt-parity.py`, `receipt-rss.py`, and test logs preserve the checks.

The optimization archive (evidence archive `plaintext-optimization-2026-11-22.tar.gz`) contains the patches, samples, and harness.
