# Plain feed and read loops

The plain-loop scenario checks the code used by the Rust, C, synchronous
Python, async Python, Node, Go and command-line guides. It uses one message
at a time and checks all of its data, its sequence and its empty tag list.
This measures the reader's normal work, including decoding when the
binding exposes a native object or its guide calls for decoding.

- **Retained read** seeds a fresh pool before timing, opens one reader and
  checks the entire retained range. For the CLI, the clock also includes
  starting the finite reader process.
- **Handoff** feeds one object and reads it back in the same loop. Most
  bindings open a reader before sending. Go 1.3 uses its README's
  `Append` and `Get` sequence. Each writer checks its receipt against the reader.
  The CLI keeps two processes open and waits for each receipt. Its clocks
  start after a warm-up message passes through both pipes.

Both shapes use objects with an ID, a status and text. The large shape
carries 16 KiB of text. The same fixture and message count apply to the two
builds in a case. Each case warms once and starts alternating the build
order in the measured rounds. The library clocks start after fixture load
and pool and reader setup, and include all per-message verification. Node
and Python handoffs also record the time inside feed and read calls. Compare
the two builds within a lane so the verifier and measuring method stay the
same.

1.3's local readers use its bounded stream or tail. 2.0 uses the ordinary single-message iterator or next call. Async Python has no 1.3.0 equivalent. The 1.3 sync row gives a reference for 2.0 asyncio. The December 1, 2026 decision accepted the Mac and Debian Node single-read gap measured in the linked report. The plain-loop results use a separate verifier. [Node comparison](language-boundary-results/node-views/README.md#ready-local-reads-after-the-fix)

## Where retained Rust reads spend time

On the Mac, the decoded Rust loop read 130,000 small messages 48 times
per build and checked their contents, sequence and tags on every pass.
The 1.3.0 loop took 8.30 s and `150ea583` took 12.13 s. A four-second
sample of each process showed frequent file-lock calls on both builds.
The plaintext reader also decoded both on-disk control records for each
acquisition and formatted each record's timestamp and sequence again to
verify the stored line. These are shared costs for native readers.

The candidate now formats the expected line prefix in a fixed stack
buffer. It still compares all identity bytes and checks the stored
checksum. It still checks both control records under the same lock, so
readers continue to see corruption and writers can publish between reads.

## Retained reads with grouped acquisition

The candidate captures ready unfiltered records under one file lock and
returns them in order. A read still reports a gap at the first record it
has yet to copy. A lone ready record returns without waiting for a group.
The earlier results below retain the `beda14c4` handoff measurements
and show what replay cost before the grouped reader.

### Mac recheck

Five alternating rounds on `1577cfaa` checked 1,148,000 retained records
across the seven surfaces. Both C versions use the same JSON verifier.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 837,406 (728,906–847,567) | 1,035,580 (973,659–1,069,434) | +23.7% |
| rust | 16 KiB | retained | 128,256 (122,292–132,840) | 126,026 (122,043–131,434) | -1.7% |
| c | Small | retained | 716,479 (701,895–733,023) | 1,236,858 (1,188,354–1,255,943) | +72.6% |
| c | 16 KiB | retained | 65,205 (63,957–66,289) | 97,205 (95,450–98,320) | +49.1% |
| python | Small | retained | 190,631 (179,700–193,264) | 588,984 (555,249–607,089) | +209.0% |
| python | 16 KiB | retained | 37,773 (36,949–38,080) | 103,540 (102,477–105,823) | +174.1% |
| async-python | Small | retained | 190,513 (176,610–193,406) | 479,345 (470,497–490,445) | +151.6% |
| async-python | 16 KiB | retained | 37,002 (36,023–38,435) | 95,798 (94,856–96,588) | +158.9% |
| node | Small | retained | 198,905 (195,307–200,994) | 96,289 (87,699–100,777) | -51.6% |
| node | 16 KiB | retained | 37,845 (35,284–39,163) | 41,305 (37,612–42,541) | +9.1% |
| go | Small | retained | 405,454 (402,059–411,962) | 289,951 (285,881–298,171) | -28.5% |
| go | 16 KiB | retained | 35,904 (35,385–36,436) | 27,493 (24,805–28,116) | -23.4% |
| cli | Small | retained | 377,557 (373,471–384,947) | 710,603 (680,841–721,490) | +88.2% |
| cli | 16 KiB | retained | 55,235 (53,988–59,678) | 44,502 (39,894–45,437) | -19.4% |

Rust's small replay now reaches 1.04 million messages/s and C reaches
1.24 million/s. The Rust 16 KiB ranges overlap. Go still copies and
decodes the native snapshot, and its small and large replay rates are
29% and 23% lower. Large CLI records still pay the stored framing
checks, process startup and verification in the pipe.

The Node loop took about 145 ms versus 70 ms for 14,000 small records.
It still constructs a JavaScript view for every native snapshot, decodes
data on demand and crosses a Promise per iterator step. The larger Node
replay ranges overlap, and its median is 9% higher. The small-record
result is separate from the earlier Node comparison Brandon approved.

The V8 profiles each checked 130,000 small messages. They sampled about
0.63 s inside the read call on either build. On 2.0, they also sampled
about 0.90 s in JavaScript view creation and traversal. Garbage
collection took 0.21 s of sampled time versus 0.02 s on 1.3. This
accounts for most of the remaining elapsed-time difference in that
profiled run. Use the alternating measurements for throughput.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops mac-retained-1577cfaa OUTPUT
python3 scripts/benchmark_catalog.py restore plain-loops node-retained-profile-1577cfaa OUTPUT
```

### Debian recheck

Five alternating rounds on the uncapped Debian 13 ARM64 Fusion VM
checked 1,148,000 retained records on `1577cfaa` against 1.3.0. The
guest had four virtual CPUs and used tmpfs. Both C builds used the same
JSON verifier.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 1,182,707 (1,113,032–1,190,000) | 1,124,433 (1,048,112–1,171,409) | -4.9% |
| rust | 16 KiB | retained | 147,086 (143,618–149,885) | 138,593 (98,545–142,031) | -5.8% |
| c | Small | retained | 1,026,514 (838,514–1,041,833) | 1,346,058 (1,291,682–1,380,791) | +31.1% |
| c | 16 KiB | retained | 71,051 (69,627–72,910) | 79,208 (74,075–79,858) | +11.5% |
| python | Small | retained | 212,991 (186,843–226,290) | 601,943 (591,875–620,913) | +182.6% |
| python | 16 KiB | retained | 39,541 (26,745–41,613) | 102,450 (84,391–114,794) | +159.1% |
| async-python | Small | retained | 214,228 (172,071–217,862) | 532,380 (470,798–548,134) | +148.5% |
| async-python | 16 KiB | retained | 41,278 (38,008–42,087) | 103,554 (101,351–106,996) | +150.9% |
| node | Small | retained | 200,072 (180,384–208,924) | 80,011 (69,458–82,794) | -60.0% |
| node | 16 KiB | retained | 38,433 (37,671–39,829) | 35,516 (33,108–36,273) | -7.6% |
| go | Small | retained | 522,319 (486,171–548,822) | 328,234 (318,697–332,570) | -37.2% |
| go | 16 KiB | retained | 38,023 (37,605–39,321) | 28,998 (26,815–29,192) | -23.7% |
| cli | Small | retained | 558,954 (553,990–594,486) | 1,063,522 (1,056,653–1,084,903) | +90.3% |
| cli | 16 KiB | retained | 64,909 (62,888–67,439) | 44,814 (33,158–47,502) | -31.0% |

Rust ran within 6% of 1.3 in both shapes, with overlapping ranges for
small records. Each acquired group still checks the plaintext controls
and record frames. Go's copies and decoding leave it 37% below the
small-record reference and 24% below at 16 KiB. The CLI's large-record
trial, including framing, process startup and output verification, ran
31% below its reference.

The Node small replay took 175 ms versus 70 ms for 14,000 records. The
16 KiB rate was 8% lower. The Mac profile above measures the JavaScript
view and garbage collection costs on the same read path.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops debian-retained-1577cfaa OUTPUT
```

### Windows recheck

Five alternating rounds on the native Windows ARM64 Fusion VM checked
902,000 retained records on `1577cfaa` against 1.3.0. Both C builds
used the same JSON verifier. The Windows timing ran without concurrent
Debian timing. Mac correctness checks could overlap.

| Language | Shape | 1.3 or sync reference, msg/s | 2.0, msg/s | Change |
| --- | --- | ---: | ---: | ---: |
| rust | Small | 181,488 (171,447–186,744) | 538,223 (500,458–547,147) | +196.6% |
| rust | 16 KiB | 45,509 (45,087–46,402) | 46,105 (45,806–47,146) | +1.3% |
| c | Small | 177,902 (152,343–181,765) | 590,087 (579,183–595,461) | +231.7% |
| c | 16 KiB | 29,576 (17,361–30,897) | 33,773 (30,965–35,140) | +14.2% |
| python | Small | 94,451 (87,846–94,812) | 338,580 (322,685–344,801) | +258.5% |
| python | 16 KiB | 4,735 (4,689–4,958) | 13,062 (12,078–13,385) | +175.8% |
| async-python | Small | 91,427 (84,427–95,620) | 332,913 (328,146–338,521) | +264.1% |
| async-python | 16 KiB | 4,823 (4,154–4,931) | 12,655 (12,162–13,639) | +162.4% |
| node | Small | — | 47,223 (44,885–49,234) | — |
| node | 16 KiB | — | 10,414 (9,147–10,617) | — |
| cli | Small | 69,508 (64,190–70,626) | 409,922 (361,113–426,310) | +489.8% |
| cli | 16 KiB | 8,629 (7,169–9,033) | 14,635 (14,001–14,963) | +69.6% |

Every comparable median exceeded its 1.3 reference. Rust's large-record
ranges overlap. The 1.3 package lacks a native Windows ARM64 Node
loader. Go supports macOS and Linux.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops windows-arm64-retained-1577cfaa OUTPUT
```

## Node replay with shared view methods

The earlier V8 profile traced much of the small-record gap to building
and traversing JavaScript views. The plain loop verifies both the JSON
data and the metadata tags. V8 already parses ordinary `message.data`
with `JSON.parse`. The binding now shares its getters, proxy handlers
and native adapter methods across messages. It creates metadata only on
access and skips the native iterator for an empty array.

The tables above keep the grouped-reader results. This follow-up used
the same `1577cfaa` native binaries for both 2.0 variants and changed
only `views.js`. Node 24.22.2 ran on the Mac and Node 24.22.3 ran on
the uncapped Debian ARM64 guest. Six measured rounds per host checked
295,200 messages, with each variant taking each position twice.

| Host | Shape | 1.3, ms | 2.0 before, ms | 2.0 with shared methods, ms |
| --- | --- | ---: | ---: | ---: |
| Mac | 14,000 small | 69.9 (68.3–70.7) | 144.5 (141.4–149.2) | 102.9 (100.8–107.6) |
| Debian | 14,000 small | 66.9 (65.2–69.5) | 176.4 (163.0–215.8) | 108.8 (102.5–174.7) |
| Mac | 2,400 × 16 KiB | 64.2 (59.9–100.7) | 64.5 (60.4–69.4) | 48.5 (47.8–57.6) |
| Debian | 2,400 × 16 KiB | 62.2 (60.1–70.7) | 69.9 (63.4–80.0) | 54.0 (51.3–59.3) |

Small-record replay took 29% less time on Mac and 38% less on Debian.
The loop still takes 1.47× and 1.63× as long as 1.3, respectively.
It still creates a JavaScript message and exposes its immutable
metadata for each record. Both 16 KiB replay medians now beat 1.3.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-view-cost-2026-12-01 OUTPUT
```

### Where the remaining Node replay time goes

On a physical ARM64 Mac with Node 24.22.2, the release-profile
`f69e91a2` build took 99 ms to replay and check 14,000 small messages.
The 1.3.0 build took 69 ms. With 2,400 messages carrying 16 KiB of text
each, 2.0 took 48 ms and 1.3 took 61 ms. Each comparison used 12
rotated rounds with a fresh Node process for each sample.

The native read probe checked each snapshot's sequence in 25 ms.
The public iterator checked sequences in 35 ms. Adding the first
access to `message.meta` took the loop to 57 ms, and accessing the
empty tag view took it to 75 ms. Spreading and checking the empty
tags barely changed that time. A different probe checked sequence
and full payload in 54 ms. These probes remove checks to isolate
work, so their times do not add up to the fully checked loop.

The V8 profile shows the cost of creating views and looking up
metadata. The native stack sample shows the lookups crossing into
the add-on and building JavaScript descriptors for the root, metadata
and tags. V8 spent about 12 ms per pass collecting garbage on 2.0
and under 1 ms on 1.3 in the profiled runs. Increasing the young
generation barely changed the timed loop on this host.

| Scratch change, all checks enabled | 14,000 small, ms | 2,400 × 16 KiB, ms |
| --- | ---: | ---: |
| 1.3.0 | 69.1 (67.9–70.4) | 60.6 (59.7–75.9) |
| 2.0 | 99.3 (93.0–105.2) | 47.7 (47.0–51.5) |
| Skip the inner await for a ready result | 92.7 (90.4–96.6) | 48.4 (46.9–57.0) |
| Use V8 JSON parsing for every eligible payload | 92.7 (87.6–129.3) | 61.0 (59.9–68.4) |
| Fetch the metadata descriptor directly from the add-on | 87.7 (85.4–94.9) | 47.3 (45.4–52.7) |

Fetching metadata directly skips the temporary root descriptor and
one crossing into the add-on. It recovered about a third of the
small-message gap. Combining it with the await change brought little
additional improvement in a separate eight-round comparison.
The rest of the path still constructs a metadata proxy and a tag
proxy for each message checked. These experiments changed no product
code and ran only on macOS.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-local-replay-profile-2026-12-01 OUTPUT
```

### Node replay after direct metadata lookup

The native add-on now returns the metadata descriptor directly. The
JavaScript getter still creates the same lazy, read-only view on first
access. This saves a trip into the add-on and the temporary root
descriptor without decoding the application payload.

On the same Mac and Node runtime, twelve balanced rounds compared 1.3.0,
`209a9001`, and `f9800be2`. Both 2.0 add-ons used the same core library.
Each run checked every sequence, payload, and tag list.

| Workload | 1.3.0, ms | 2.0 before, ms | 2.0 with direct lookup, ms |
| --- | ---: | ---: | ---: |
| 14,000 small, no tags | 69.4 (67.4–76.3) | 100.4 (94.9–108.6) | 87.9 (85.7–95.6) |
| 14,000 small, one tag each | 73.5 (72.1–75.5) | 115.4 (113.0–125.7) | 111.4 (108.7–116.9) |
| 2,400 × 16 KiB, no tags | 61.4 (59.2–83.1) | 46.8 (43.9–49.7) | 47.0 (44.6–65.7) |

The untagged small loop took 12% less time. It still took 19 ms more
than 1.3. The tagged median fell 3.5% with overlapping ranges, and the
16 KiB medians stayed within 1%. The change still creates the metadata
and tags views when a caller visits them.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-direct-metadata-2026-12-01 OUTPUT
```

The [single-feed and ready-read follow-up](language-interfaces.md#node-single-feeds-and-ready-reads-on-macos)
measures the one-call payload getter, singleton tag reads, and one-item batches.

### Small Node replay after the 2.0.0 release

On a physical Apple M5 Pro Mac, replaying 14,000 small untagged messages took
69 ms with the fix, down from 122 ms with 2.0.0. Version 1.3.0 took 68 ms.
All three 2.0 candidates used the same add-on build profile. The ordinary
`for await` loop checked the sequence, full payload and tags of every record.
Node 26.13.0 ran each sample in a fresh process against the same seeded pool
for its file format. The table gives median milliseconds and the range across
ten balanced rounds.

| Cumulative change | 14,000 small, no tags | 14,000 small, one tag | 2,400 × 16 KiB, no tags |
| --- | ---: | ---: | ---: |
| Published 1.3.0 | 67.8 (66.7–79.2) | 71.3 (70.5–75.6) | 61.7 (60.0–62.5) |
| Published 2.0.0 | 121.5 (116.1–128.2) | 128.1 (126.5–141.4) | 51.1 (49.9–56.2) |
| Reuse the read-only view for default metadata | 100.5 (98.4–109.4) | 129.1 (127.3–145.5) | 47.9 (47.0–52.0) |
| Let V8 parse short payloads it can represent exactly | 81.6 (81.1–87.8) | 112.0 (107.8–117.4) | 47.6 (46.6–49.9) |
| Cache the tag array directly on its metadata view | 69.1 (68.2–79.1) | 108.4 (106.6–117.9) | 46.4 (44.0–48.3) |

Reading `message.meta.tags` used to create a metadata view and a tag array
view for each record, even when all records had identical default metadata.
Native messages with exactly `{"tags":[]}` now share one read-only view backed
by its own small snapshot. Each metadata view keeps its tag array after the
first lookup. Messages with a tag, source, sender or byte-field annotation
use their own metadata.

For short objects, the add-on also used to define each payload property
separately. V8 now parses eligible objects up to 256 bytes in one call.
Plasmite still uses its checked values for byte fields and integers outside
JavaScript's exact range. The tagged loop took 15% less time than 2.0.0
and still took 52% longer than 1.3.0. These measurements cover local replay
on macOS.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-replay-views-mac-2026-12-02 OUTPUT
```

### Node replay with one tag

On the same Mac, the release-profile Node add-on now replays 14,000 small
messages with one tag in 62.5 ms, down from 76.2 ms. Version 1.3.0 took
69.6 ms. Giving every message a different tag also beat 1.3. The two 2.0
builds used the same core library and build profile. Each sample started a
fresh Node 26.13.0 process and checked every sequence, payload and tag.
The table gives median milliseconds and the range across 12 balanced rounds.

| Tags per message | 1.3.0 | 2.0 before | 2.0 after |
| --- | ---: | ---: | ---: |
| One, same tag | 69.6 (68.4–71.8) | 76.2 (71.4–91.2) | 62.5 (61.4–74.6) |
| One, different tag on every message | 72.3 (70.3–94.2) | 81.3 (73.6–113.8) | 65.2 (62.3–78.2) |
| None | 66.6 (65.6–69.1) | 44.1 (42.6–45.7) | 43.8 (43.0–58.4) |
| Two | 74.4 (73.5–76.3) | 90.9 (89.3–94.7) | 90.6 (89.2–92.1) |

Version 1.3 built an ordinary JavaScript tag array when it parsed the message.
In 2.0, reading `message.meta`, looking up `tags`, and iterating the array
each called the native add-on. The first two calls also built
descriptors for JavaScript views. In six runs of the old release build over
the same tagged pool, checking sequence and data alone took 40 ms. Adding a
metadata access brought the median to 58 ms. The full check took 77 ms.

When the only visible metadata field holds one tag of up to 256 UTF-8 bytes,
the add-on returns the tag and both native node locations in one call.
JavaScript reads the tag from a read-only array. Forwarding the metadata or
the array uses the original snapshot. Longer tags stay lazy, so inspecting
metadata alone can avoid copying a long string.

The earlier 108 ms result used the development-profile add-on. In a separate
six-round comparison under that profile, the repeated-tag median fell from
120.5 to 107.1 ms, and 1.3 took 75.5 ms. The release profile is the one the
packaging workflow now uses. Both comparisons cover local replay on macOS.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-one-tag-replay-mac-2026-12-02 OUTPUT
```

### Why Node replay slows down with multiple tags

Version 1.3 parses and freezes a JavaScript tag array as it reads each message.
Version 2.0 defers that work. When the caller spreads a list of two or more
tags, the binding creates views for metadata and tags, opens a native cursor,
and requests each string separately. The cursor buffers up to 16 native node
references. JavaScript still calls `nextValue()` for each tag and once more
to detect the end. Separate counters on two, eight and seventeen tags confirmed
6, 12 and 21 tag-related JavaScript-to-add-on calls per message.

On the M5 Pro Mac, six rounds of Node 26.13.0 replayed 14,000 small messages
per sample. Each comparison used a fresh process and the same seeded pool for
its file format. All probes checked sequence and payload. The first three rows
deliberately stop before checking tag contents. Times are median milliseconds
with minimum and maximum in parentheses.

| Work on a two-tag message | Published 1.3 | 2.0 release build at `51fc4df5` |
| --- | ---: | ---: |
| Check payload and sequence | 72.0 (71.6–72.4) | 40.6 (40.3–41.0) |
| Also access metadata | 72.3 (71.9–73.4) | 54.2 (52.3–60.1) |
| Also read tag count | 72.3 (71.9–73.4) | 68.8 (67.8–69.6) |
| Check all tags using the ordinary loop | 75.6 (73.7–82.3) | 91.9 (90.7–93.3) |
| Spread the array in both versions and check it | 74.5 (74.0–77.1) | 92.6 (90.7–94.2) |

Using the 2.0 advanced binding's `toNative(message.meta.tags)` still created
both views. It copied the tag array in a single add-on call and checked the
same strings in 76.0 ms (75.0–77.2). Copying by index also bypassed the cursor
and took 76.8 ms (76.3–79.9). The difference between these checks and ordinary
iteration includes cursor setup, JavaScript generators and per-tag calls.

| Tags | 1.3 ordinary loop | 2.0 ordinary loop | 2.0 bulk conversion |
| ---: | ---: | ---: | ---: |
| 8 | 92.3 (91.9–93.2) | 104.6 (103.5–109.4) | 93.4 (92.5–94.5) |
| 17 | 121.1 (120.5–122.3) | 124.0 (123.1–127.7) | 109.1 (108.3–114.5) |

The gap narrowed with longer lists on this host because 1.3 paid more to
parse longer envelopes up front. These results cover short tag strings and
local retained replay.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-multi-tag-diagnosis-mac-2026-12-02 OUTPUT
```

### Node tag iteration in one native call

The native Node binding now reads a compact multi-tag list on the first
iterator step. The add-on borrows the stored metadata JSON and passes it to
V8 in one call. The iterator yields each tag in order. Reading the length or
indexing the view leaves this path idle. If the metadata exceeds 256 UTF-8
bytes or the snapshot lacks a contiguous metadata span, the iterator uses
the streaming cursor. That limit bounds the copy when a caller stops early.
Tag count alone does not determine which path runs.

Ten alternating rounds compared the release build at `93aad004` with the
change on a physical M5 Pro Mac running Node 26.13.0. Each process replayed
14,000 small messages and checked every sequence, payload and tag. Times are
median milliseconds, with minimum and maximum in parentheses. Separate call
counters excluded the two calls that open the metadata and tag views.

| Tags | Previous iteration calls | New iteration calls | Before, ms | After, ms |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 4 | 1 | 91.4 (89.9–95.4) | 81.0 (79.8–85.4) |
| 8 | 10 | 1 | 105.2 (100.9–110.4) | 87.1 (85.6–88.0) |
| 17 | 19 | 1 | 123.0 (121.9–126.5) | 94.4 (93.5–95.4) |

Reading only the first of 17 tags took 87.9 ms, down from 93.7 ms. With two
tags, the medians for payload-only checks were 41.1 and 41.0 ms, and checking
the tag count took 68.5 ms on both builds. Direct indexing, empty lists, and
singleton lists also had overlapping ranges. Checking two tags on 2,400
payloads of 16 KiB took 45.3 ms, down from 47.9 ms.

The streaming controls covered 128 tags per message and a two-tag list
containing an 8 KiB string. Early exit on the 128-tag fixture took 36.7 ms
(36.1–39.2) before and 37.1 ms (36.1–38.8) after for 3,200 messages.
Full replay of the long-string fixture took 31.8 ms on both builds for 2,000
messages. The archive also covers repeated iteration and dense short lists.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-bulk-tag-iteration-mac-2026-12-02 OUTPUT
```

### Multi-tag Node replay against 1.3.0

Twelve alternating rounds compared the published 1.3.0 Node package with a
local release build of 2.0 at `c182cb4a` on a physical M5 Pro Mac running
macOS 27.2.1 and Node 26.13.0. Each fresh process replayed 14,000 small
messages and checked every sequence number, payload and tag in order. The
loop checked the tag array directly on 1.3 and spread the tag view into an
array on 2.0. Each message carried the same short labels. The table gives
median elapsed milliseconds (minimum–maximum), excluding one warm-up per
build and tag count.

| Tags per message | 1.3.0, ms | Local 2.0, ms | 2.0 elapsed time | Rounds 2.0 won |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 76.1 (75.1–80.4) | 82.2 (81.3–88.4) | +8.1% | 0/12 |
| 8 | 94.0 (92.5–96.6) | 88.0 (86.5–97.6) | −6.3% | 10/12 |
| 17 | 123.2 (121.6–130.8) | 96.5 (95.2–100.8) | −21.7% | 12/12 |

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-multi-tag-head-to-head-mac-2026-12-02 OUTPUT
```

### Reuse the tag lookup on Node replay

When opening metadata that contains only tags, the 2.0 add-on already found
the tag array and read its length to check for a single tag. For two or more
tags it discarded both results. Reading `message.meta.tags` then repeated
the native lookup. The add-on now passes the array location and length to
JavaScript on the first call. A counter on a two-tag message confirmed that
setup dropped from two native calls to one. Iterating the two strings still
takes one further call, and reading only metadata leaves the strings untouched.

On the same M5 Pro host and checked 14,000-message fixture, eight alternating
rounds against the previous local build at `115527b9` reduced median two-tag
replay from 80.3 to 71.0 ms. Reading only metadata took 54.5 and 53.7 ms.
Payload-only replay took 41.9 and 42.0 ms. In a separate trial, copying the
two strings up front increased metadata-only time from 53.3 to 59.0 ms.

Twelve alternating rounds then compared the local release build directly
with the published 1.3.0 package. Times are median milliseconds
(minimum–maximum) for full replay. The local build won every pair.

| Tags per message | 1.3.0, ms | Local 2.0, ms | Reduction in elapsed time |
| ---: | ---: | ---: | ---: |
| 2 | 75.7 (73.8–84.4) | 71.4 (70.2–77.8) | 5.7% |
| 8 | 97.6 (94.7–123.3) | 87.1 (78.1–118.4) | 10.8% |
| 17 | 127.1 (121.2–137.8) | 92.2 (86.6–105.0) | 27.4% |

The archive includes empty and single tags, indexing, early exit, repeated
iteration, large payloads, long lists and strings, and metadata with a source
field. The source and long-single-tag controls varied between runs. Repeating them
with the build order reversed showed no consistent slowdown.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-tag-location-mac-2026-12-02 OUTPUT
```

## Go replay with direct JSON output

Go keeps one snapshot copy so a message stays valid after the reader
closes or the pool overwrites the record. A read now takes the snapshot
and its metadata location in one call across the Go and native boundary.
When callers ask for tags, Go decodes the metadata from its existing
copy. The JSON writer now serializes checked data directly, preserving
sorted keys, the last value of a repeated key, and native byte fields as
Base64. `Data()` still returns a copy the caller can modify.

Each host checked 295,200 records in six measured rounds. The trials
use the same public Go loop and verifier as the grouped-reader results.
The physical Mac used `ec3f03e3` and Go 1.27.3. The uncapped Debian
ARM64 Fusion guest used `1577cfaa` and Go 1.27.4. The first Debian run
overlapped builds on the Mac host. The table uses the rerun with those
builds idle. The archive contains both runs.

| Host | Shape | 1.3, ms | 2.0 before, ms | 2.0 after, ms |
| --- | --- | ---: | ---: | ---: |
| Mac | 14,000 small | 34.63 (34.49–35.60) | 46.84 (46.49–59.20) | 33.54 (33.18–34.36) |
| Debian | 14,000 small | 25.24 (24.77–25.79) | 41.92 (40.23–42.59) | 30.89 (30.05–32.72) |
| Mac | 2,400 × 16 KiB | 67.67 (65.95–68.59) | 85.25 (83.51–86.95) | 65.31 (64.99–68.26) |
| Debian | 2,400 × 16 KiB | 63.84 (62.80–66.01) | 80.33 (78.92–83.22) | 62.49 (61.92–66.24) |

Small-record replay takes 28% less time on Mac and 26% less on Debian.
The Debian small loop still takes 5.65 ms longer than 1.3 for 14,000
records. It copies the checked body into the Go heap and reopens the
snapshot to produce the ordered JSON requested by `Data()`. Both
16 KiB replay ranges now overlap 1.3.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops go-replay-2026-12-01 OUTPUT
```

## Mac ARM64

Five alternating rounds on a physical Apple M5 Pro used macOS 27.2.1 and
APFS. The comparison uses 1.3.0 and candidate `beda14c4`. The 280 measured
trials checked 2,138,000 messages. Both C workers use the same yyjson
verifier on their public JSON output. Rates give the median and full
measured range. Async Python uses the 1.3 synchronous reference.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 827,010 (768,172–838,838) | 619,815 (614,647–623,521) | -25.1% |
| rust | Small | handoff | 47,186 (45,776–52,092) | 145,861 (139,977–170,092) | +209.1% |
| rust | 16 KiB | retained | 109,925 (94,710–127,546) | 103,949 (84,341–104,817) | -5.4% |
| rust | 16 KiB | handoff | 21,804 (20,260–21,874) | 32,586 (32,159–34,076) | +49.4% |
| c | Small | retained | 619,853 (572,855–664,294) | 605,327 (522,388–625,140) | -2.3% |
| c | Small | handoff | 47,092 (43,658–48,791) | 174,374 (156,593–188,296) | +270.3% |
| c | 16 KiB | retained | 62,924 (61,854–64,022) | 87,614 (86,718–91,057) | +39.2% |
| c | 16 KiB | handoff | 16,874 (15,709–17,127) | 38,745 (34,902–40,078) | +129.6% |
| python | Small | retained | 174,680 (151,563–186,820) | 382,290 (364,188–387,404) | +118.9% |
| python | Small | handoff | 27,342 (26,032–27,490) | 110,619 (102,572–120,621) | +304.6% |
| python | 16 KiB | retained | 30,737 (28,122–33,738) | 86,307 (75,528–90,404) | +180.8% |
| python | 16 KiB | handoff | 9,689 (9,152–10,091) | 38,672 (35,997–39,352) | +299.1% |
| async-python | Small | retained | 184,370 (176,127–192,196) | 358,256 (319,465–363,281) | +94.3% |
| async-python | Small | handoff | 32,793 (32,433–32,942) | 60,415 (55,695–61,834) | +84.2% |
| async-python | 16 KiB | retained | 36,530 (35,671–37,521) | 93,150 (68,923–95,848) | +155.0% |
| async-python | 16 KiB | handoff | 9,938 (9,347–10,187) | 15,029 (13,834–15,426) | +51.2% |
| node | Small | retained | 190,050 (163,560–193,952) | 82,546 (81,393–82,882) | -56.6% |
| node | Small | handoff | 35,717 (35,269–36,229) | 50,329 (48,481–51,056) | +40.9% |
| node | 16 KiB | retained | 35,729 (35,143–37,562) | 33,040 (29,482–37,677) | -7.5% |
| node | 16 KiB | handoff | 10,884 (10,238–10,960) | 16,583 (16,200–16,839) | +52.4% |
| go | Small | retained | 403,458 (398,831–404,212) | 236,268 (233,135–239,192) | -41.4% |
| go | Small | handoff | 45,121 (44,418–45,395) | 108,419 (101,442–108,584) | +140.3% |
| go | 16 KiB | retained | 35,751 (33,822–36,581) | 27,594 (27,422–27,894) | -22.8% |
| go | 16 KiB | handoff | 10,706 (10,648–10,767) | 19,803 (18,761–19,852) | +85.0% |
| cli | Small | retained | 382,474 (380,362–386,306) | 723,257 (717,740–731,785) | +89.1% |
| cli | Small | handoff | 786 (782–788) | 34,501 (30,136–37,751) | +4287.8% |
| cli | 16 KiB | retained | 48,997 (30,168–58,742) | 34,589 (26,757–47,310) | -29.4% |
| cli | 16 KiB | handoff | 779 (745–786) | 9,585 (7,806–10,536) | +1130.8% |

The small Rust replay is 25% below 1.3, compared with the earlier 32% gap.
Replaying each message still takes a lock, decodes the current control
records, and checks the frame. The corrected C small replay is within
measured variation. Go copies each snapshot and then decodes it on the
Go side, on top of the shared framing checks. The small Go test takes
59 ms per 14,000 records versus 35 ms on 1.3. The 16 KiB Go replay takes
87 ms versus 67 ms. In the CLI 16 KiB read, the two ranges overlap.
That lane includes process startup, framed reads and a separate Python
verifier.

Node's ordinary small replay took 170 ms versus 74 ms for 14,000 records.
The iterator creates a JavaScript message view for each checked frame.
The earlier Node profile also sampled view creation, garbage collection
and async reader code. It could not assign exact shares to native and
JavaScript work. Both handoff shapes improved. The median small trial
spent 133 ms feeding and 58 ms reading, versus 315 ms and 70 ms on 1.3.
The bounded inline local feed avoids dispatching the usual small write to
libuv. Large or contended work can still use the worker.

Async Python beats the 1.3 synchronous reference in all four Mac lanes.
The small handoff spent 159 ms feeding and 54 ms reading, versus 345 ms
and 79 ms on 1.3. The CLI now publishes a partial batch as soon as the
input queue empties. The small receipt-wait trial improved from 786 to
34,501 messages/s.

Restore the checked rows, harness and shared-core profile with the catalog.
The earlier Mac runs remain available under `mac-arm64-93e9eee2`.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops mac-arm64-beda14c4 OUTPUT
```

## Debian ARM64 VM

Five alternating rounds used native ARM64 builds in the Debian 13 Fusion
guest with four virtual CPUs and pools on `/tmp` tmpfs. The candidate is
`beda14c4`. The 280 measured trials checked 2,138,000 messages. Both
C workers use the same JSON verifier. Rates give the median and full
measured range. Async Python uses the 1.3 synchronous reference.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 1,191,856 (1,167,931–1,204,183) | 769,035 (735,530–776,426) | -35.5% |
| rust | Small | handoff | 192,290 (186,935–199,832) | 298,644 (296,335–306,101) | +55.3% |
| rust | 16 KiB | retained | 154,608 (151,679–156,429) | 137,648 (133,034–142,132) | -11.0% |
| rust | 16 KiB | handoff | 44,402 (43,371–45,005) | 44,264 (35,153–45,311) | -0.3% |
| c | Small | retained | 994,517 (939,875–1,040,237) | 815,561 (792,925–844,696) | -18.0% |
| c | Small | handoff | 113,048 (110,319–124,061) | 335,951 (312,139–340,445) | +197.2% |
| c | 16 KiB | retained | 68,132 (60,182–70,858) | 71,419 (55,082–71,627) | +4.8% |
| c | 16 KiB | handoff | 17,581 (15,222–18,489) | 28,038 (18,722–32,783) | +59.5% |
| python | Small | retained | 213,870 (204,023–220,465) | 474,071 (456,830–479,860) | +121.7% |
| python | Small | handoff | 54,444 (51,450–55,769) | 192,877 (178,277–196,365) | +254.3% |
| python | 16 KiB | retained | 41,241 (39,215–42,106) | 108,249 (102,328–110,712) | +162.5% |
| python | 16 KiB | handoff | 12,831 (12,562–12,933) | 46,283 (40,896–46,771) | +260.7% |
| async-python | Small | retained | 220,387 (212,222–222,457) | 428,150 (418,080–436,752) | +94.3% |
| async-python | Small | handoff | 54,172 (50,157–54,782) | 84,287 (78,997–85,270) | +55.6% |
| async-python | 16 KiB | retained | 41,311 (38,944–42,525) | 107,066 (103,604–107,883) | +159.2% |
| async-python | 16 KiB | handoff | 13,077 (12,890–13,185) | 10,265 (10,194–10,569) | -21.5% |
| node | Small | retained | 149,135 (140,447–189,909) | 54,428 (51,904–58,858) | -63.5% |
| node | Small | handoff | 43,557 (37,317–48,712) | 37,430 (28,452–39,820) | -14.1% |
| node | 16 KiB | retained | 34,211 (33,178–35,957) | 27,048 (23,475–32,407) | -20.9% |
| node | 16 KiB | handoff | 11,439 (9,543–13,580) | 10,871 (8,583–11,182) | -5.0% |
| go | Small | retained | 545,489 (513,713–557,312) | 282,707 (264,048–290,049) | -48.2% |
| go | Small | handoff | 88,386 (84,664–89,793) | 149,944 (148,626–157,640) | +69.6% |
| go | 16 KiB | retained | 37,867 (36,725–38,211) | 29,736 (28,771–29,946) | -21.5% |
| go | 16 KiB | handoff | 12,113 (11,496–12,321) | 21,921 (21,560–22,099) | +81.0% |
| cli | Small | retained | 596,480 (578,303–605,302) | 1,061,949 (1,053,476–1,098,814) | +78.0% |
| cli | Small | handoff | 817 (805–821) | 9,563 (8,138–13,192) | +1070.1% |
| cli | 16 KiB | retained | 68,226 (64,464–70,208) | 47,052 (45,420–47,802) | -31.0% |
| cli | 16 KiB | handoff | 803 (789–810) | 5,265 (4,929–7,260) | +555.4% |

The elapsed time for 14,000 small retained Node records was 257 ms
versus 94 ms. As on the Mac, the checked single-message loop pays for
each record's native validation and JavaScript view. Its 16 KiB replay
rate was 21% lower. The Node handoff ranges overlap for each size. Small
feed calls fell from 16.05 to 11.87 µs per message and read calls took
about 6 µs. The whole loop rose from 22.96 to 26.72 µs, which includes
materializing data and checking the receipt and message outside those
calls. For 16 KiB, feed changed from 61.31 to 64.01 µs and read from
24.15 to 14.85 µs. The separate phase medians need not add to the total.

Like the Mac profile, Rust, C and Go replay pays the common plaintext
control and frame checks per acquisition. Rust replay rates are 35% and
11% lower for the two shapes. The C small replay is 18% lower, with
higher rates in the other three C lanes. Go also copies each snapshot
and decodes it with Go. Its replay rate fell 48% for small and 21% for
16 KiB records. CLI small replay gained 78%. The retained 16 KiB CLI
case took 51 ms versus 35 ms for 2,400 records. Its process and verifier
run from startup to the end of the pipe.

Async Python small handoff beat the 1.3 synchronous reference, with
feed and read at 7.60 and 3.10 µs versus 13.23 and 5.00 µs. For 16 KiB,
the async loop was 21% slower. The feed falls outside the inline work
budget and goes to a worker. It took 83.20 µs versus 52.84 µs, while the
ready read fell to 10.48 µs from 23.21 µs. Both retained lanes exceeded
the synchronous reference. The CLI receipt handoff rose from 817 to
9,563 messages/s for small records and 803 to 5,265 for 16 KiB.

The earlier Debian run remains available under `debian-arm64-93e9eee2`.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops debian-arm64-beda14c4 OUTPUT
```

## Windows ARM64 VM

Five alternating rounds on Windows 11 Fusion used native ARM64 builds and
NTFS. The 220 timed samples on `beda14c4` and 1.3.0 use the shared C JSON
verifier. The 1.3 Node package has no Windows ARM64 loader, and the Go
binding supports macOS and Linux. The native 2.0 Node results give a
reference for future Windows comparisons.

| Language | Shape | Operation | 1.3 / reference, msg/s | 2.0, msg/s | Change |
| --- | --- | --- | ---: | ---: | ---: |
| rust | Small | retained | 189,807 (181,951–196,294) | 89,970 (85,444–93,042) | -52.6% |
| rust | Small | handoff | 15,448 (14,927–16,151) | 21,796 (20,584–22,384) | +41.1% |
| rust | 16 KiB | retained | 45,980 (45,461–48,296) | 34,143 (28,107–37,799) | -25.7% |
| rust | 16 KiB | handoff | 9,672 (9,320–10,280) | 11,424 (9,970–12,061) | +18.1% |
| c | Small | retained | 184,680 (159,096–188,004) | 93,484 (92,907–93,774) | -49.4% |
| c | Small | handoff | 15,657 (15,415–16,008) | 22,179 (21,677–23,048) | +41.7% |
| c | 16 KiB | retained | 30,641 (30,337–31,166) | 30,136 (29,187–30,818) | -1.6% |
| c | 16 KiB | handoff | 7,886 (7,640–7,909) | 11,601 (11,144–11,775) | +47.1% |
| python | Small | retained | 94,250 (89,793–98,803) | 77,734 (76,249–80,773) | -17.5% |
| python | Small | handoff | 11,598 (9,303–12,092) | 18,512 (15,792–19,356) | +59.6% |
| python | 16 KiB | retained | 5,187 (4,898–5,379) | 11,802 (11,326–13,207) | +127.5% |
| python | 16 KiB | handoff | 2,508 (2,500–2,553) | 5,311 (5,021–5,606) | +111.7% |
| async-python | Small | retained | 88,507 (85,959–95,409) | 82,586 (70,978–106,870) | -6.7% |
| async-python | Small | handoff | 11,778 (11,354–12,141) | 11,448 (11,309–11,777) | -2.8% |
| async-python | 16 KiB | retained | 4,799 (4,228–5,129) | 13,634 (11,826–13,782) | +184.1% |
| async-python | 16 KiB | handoff | 2,455 (2,359–2,499) | 3,273 (3,170–3,481) | +33.3% |
| node | Small | retained | Unavailable | 32,840 (32,396–34,974) | — |
| node | Small | handoff | Unavailable | 12,839 (12,266–13,606) | — |
| node | 16 KiB | retained | Unavailable | 7,491 (4,362–10,160) | — |
| node | 16 KiB | handoff | Unavailable | 3,239 (3,155–3,568) | — |
| go | Small | retained | Unavailable | Unavailable | — |
| go | Small | handoff | Unavailable | Unavailable | — |
| go | 16 KiB | retained | Unavailable | Unavailable | — |
| go | 16 KiB | handoff | Unavailable | Unavailable | — |
| cli | Small | retained | 66,382 (64,632–66,684) | 362,125 (349,342–373,325) | +445.5% |
| cli | Small | handoff | 597 (581–623) | 6,087 (5,993–6,191) | +918.8% |
| cli | 16 KiB | retained | 8,263 (7,469–9,016) | 14,309 (14,055–14,765) | +73.2% |
| cli | 16 KiB | handoff | 570 (567–571) | 2,341 (1,835–2,421) | +310.6% |

For 14,000 small retained records, Rust took 156 ms versus 74 ms in 1.3.
C took 150 ms versus 76 ms. Their shared path checks plaintext controls
and frame identity at each acquisition. Rust's large replay rate fell
26%, while the C large replay ranges overlap. Small synchronous Python
replay took 18% less throughput. Both small asyncio ranges overlap the
1.3 synchronous reference. Larger Python rows exceed the reference.

Waiting on the receipt after every piped write exposed a Windows
timer tick in the earlier candidate. Its short collection timer took
about 4.8 seconds for 300 messages. The final candidate commits as soon
as the ready queue empties. A separate five-round check of 300
handoffs took 46 ms versus 493 ms on 1.3 with small records and 115 ms
versus 533 ms with 16 KiB records. The complete matrix also improved
for both sizes. In three 4,096-record bursts per transport, an
independent reader checked every stored record, timestamp and receipt.
Local bursts used 511–514 publications, and HTTPS used 509–513. Each
publication can commit multiple inputs. The earlier investigation
remains in the catalog under `windows-arm64-df7feb81`.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops windows-arm64-beda14c4 OUTPUT
```


## Reproduce

Build release binaries and shared libraries in separate source checkouts.
Stage the matching Node package and the native Python extension for 2.0
with the [binding build instructions](../building.md). Use the same Python
and Node runtimes for both builds on a host. Build the Rust, C and Go
workers on Unix with the same toolchain as the pinned release artifacts.

```sh
bash scripts/performance/build_plain_loop.sh legacy "$OLD" "$OLD_LIB" "$OLD_WORKERS"
bash scripts/performance/build_plain_loop.sh candidate "$NEW" "$NEW_LIB" "$NEW_WORKERS"

python3 -B scripts/bench_plain_loop.py \
  --legacy "$OLD_SHA" "$OLD_CLI" "$OLD_LIBRARY" "$OLD_PYTHON" "$OLD_NODE" "$OLD_WORKERS" \
  --candidate "$NEW_SHA" "$NEW_CLI" "$NEW_LIBRARY" "$NEW_PYTHON" "$NEW_NODE" "$NEW_WORKERS" \
  --host 'Operating system, architecture, hardware or VM, and filesystem' \
  --rounds 5 --output plain-loops.jsonl
```

Use `--temp-dir` to choose the measured filesystem and `--surface` to
select a binding. Use `--rounds 1 --count 4` for a functional smoke.
On Windows, compile the C worker with the native SDK's headers and import
library, and compile the Rust worker against the matching release libraries.
The archive includes each host's commands and lists any unavailable build
and binding pair.
