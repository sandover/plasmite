# Language interfaces and performance

A message returned by `follow` or `fetch` holds an immutable JSON snapshot. Reading metadata or forwarding can reuse that snapshot. An application can decode the data into ordinary language objects on demand. `feed` returns a receipt. The experiments below include older builds and identify the operations they measured.

## Where the work went

A local read copies a record into an independent immutable snapshot and validates
it once. Children retain that snapshot. Checked writers establish the same
invariants while encoding, and forwarding reuses the bytes and proof when the destination keeps the same data and tags and needs no sender change. Pool storage and transports still copy bytes;
“zero-copy JSON” does not describe the complete path.

Each runtime needs its own efficient boundary. Python's native extension uses
container and buffer slots for Mapping/Sequence access. Go keeps immutable bytes
in its own heap and uses coarse native calls for selection and typed decoding.
Its homogeneous scalar arrays cross as compact spans, rather than one general
value descriptor per element. Mutable input snapshots preserve values at the
point the encoder visits them. These changes remove intermediate work without
changing the stored format or rerunning user hooks.

Python's ordinary reader returns one message per call. The native extension
passes that message directly to Python. The historical batch experiment below
measured how much work readers could save by taking several records in one call.

Node keeps waiting off the runtime's shared filesystem/DNS workers. Local streams
check for ready records on four private workers and park empty reads per handle;
UDP waits directly on its socket. This keeps an idle reader from delaying a busy
one. In the 128-reader alternative comparison, the rare active local reader's
median wait falls from about 54 ms to 0.14 ms. The
[integrated scheduling results](language-boundary-results/node-views/README.md#integrated-scheduling-checkpoint)
also record the thread/memory cost and slower tiny-message view cases.

## Earlier matched results

Each row compares the same requested result within one recorded experiment.
The fixtures, runtimes and paths differ across rows; this table does not rank
languages. Times and throughput include the work named in the second column.
The linked reports preserve fixed artifacts, verification, raw runs and controls.

| Change | Matched work | Before → after | CPU or allocation context |
| --- | --- | ---: | --- |
| [Node shared input traversal](language-boundary-results/node-views/README.md#shared-input-traversal-and-bounded-native-writes) | 4,096 objects: append, read, selected field | 1,390 → 694 µs | Same-process producer/consumer CPU: 1,474 → 777 µs; first-call and short-run costs remain separate |
| [Go compact scalar spans](language-boundary-results/owned-views/go/README.md#accepted-array-producer-comparison) | 1,000 integers: append, read, typed decode | 90.70 → 45.93 µs | 24 → 18 Go allocations; 245,946 → 109,113 Go bytes per pipeline |
| [Python explicit batches](language-boundary-results/owned-views/python/batches/README.md#final-central-confirmation) | Complete message JSON/dataclass result, count 16 | 70,945 → 120,865 messages/s | Combined producer/reader CPU: 87.407 → 71.957 ms per 5,000 messages |
| [Python explicit batches](language-boundary-results/owned-views/python/batches/README.md#final-central-confirmation) | Native data result, count 16 | 102,241 → 134,932 messages/s | Combined producer/reader CPU: 67.997 → 60.480 ms per 5,000 messages |
| [HTTP retained append owner](language-boundary-results/http-views/README.md#removing-repeated-acquisition) | 4,096 objects: encode, append, receipt, selected field | 1,922 → 1,698 µs | Combined client/server CPU: 3,433 → 3,232 µs |
| [HTTP retained forwarding owner](language-boundary-results/http-views/README.md#removing-repeated-acquisition) | Forward the same object array | 883 → 693 µs | Transport still sends an independent body buffer |

The Go change removes descriptor expansion and growth copies; it keeps one
compact input snapshot. Python batches use a 256 KiB byte bound and the native
extension, with matching producer and conversion work. HTTP retains the owner
that append already built, eliminating a second copy/validation after the
receipt. Small HTTP append changes overlap run variation.

## Choose how much of a message to read

Read the sequence and tags directly for bookkeeping. Use `field()` in Rust,
Python, or JavaScript, or decode into a struct with the fields you need in Go. Ask the
message for its full data when your application needs the whole object. To
forward the same data and tags, pass the message itself to `feed`.

Sparse access can avoid decoding large unused values. In the
[portable Node experiment](language-boundary-results/portable-views/README.md#central-results),
a cold selected read of a record with a 64 KiB string took 8.58 µs through the
WebAssembly view backend, versus 16.46 µs for JSON parsing and the same access.
Portable small, wide and integer-array selected reads lost to JSON. Full native
copies lost on every measured fixture, including that string: 44.37 versus
16.09 µs. Warm loops over an already-native array also cost far less than
repeated view crossings. Use a native copy when repeated full-object work
outweighs the conversion you would save.

Forwarding an unchanged message avoids materializing its data; changing tags
rebuilds its envelope, and passing a subtree copies it into a new encoding.
[Go stream results](language-boundary-results/owned-views/go/README.md#stream-ownership-and-performance)
include selected-read gains and material exceptions: full array conversion
regressed against JSON, and wide whole-message forwarding lost to raw binary.
[Python results](language-boundary-results/owned-views/python/README.md) separate
native-extension and ctypes fallback costs. [Node results](language-boundary-results/node-views/README.md)
identify each measured implementation; use their recorded build rather than
assuming later adapter changes have the same cost. [Rust writer and decoder
results](language-boundary-results/owned-views/README.md) cover direct Serde
encoding/decoding and retained construction proof.

Lite3 can occupy more bytes than compact JSON. HTTP readers report terminal
errors, and UDP readers deliver messages in arrival order, including duplicates
and late packets. The library guides cover number types, copying, and cleanup.
[Rust](../../README-crate.md#keep-decode-or-forward-a-message) · [Python](../../bindings/python/README.md#message-data-and-forwarding) · [JavaScript](../../bindings/node/README.md#messages) · [Go](../../bindings/go/README.md#message-bytes-and-forwarding)

## Earlier 2.0 candidate measurements

On the same Apple Silicon Mac, release builds from `80a92f1` and the 2.0
candidate each read 10,000 retained small messages per run. The baseline
used the old reader with a record limit. The candidate used `fetch`. Each
run verified the same result. Seven alternating runs gave these medians
and ranges in nanoseconds per message.

| Representation | Before | 2.0 |
| --- | ---: | ---: |
| Encoded Lite3 | 788 (760–872) | 798 (760–820) |
| Decoded message | 1,377 (1,303–1,464) | 1,199 (1,096–1,278) |
| View, one field | 909 (880–973) | 946 (906–982) |
| View, full decode | 1,146 (1,110–1,216) | 1,175 (1,111–1,248) |

Five alternating 2,000-operation runs of `bench_owned_views` also compared
the 1.x append calls with the candidate's typed or JSON producer. Typed feed measured 3.47 → 3.68 µs
and JSON-to-view feed 3.78 → 3.97 µs. The ranges overlapped. An independent
cold field read measured 282 → 286 ns. The 2.0 feed samples the clock as
part of each write.

Build with `cargo build --release --example bench_view_streams --example bench_owned_views`.
Run `bench_view_streams local LANE small 10000` for `raw`, `json`,
`view_selected` and `view_full`, and `bench_owned_views 2000` for the
typed-input and sparse-view lanes. These checks cover local Rust paths.

### 2.0 review check

Seven alternating release runs compared the review changes with `ea7ab55` on the same Apple Silicon Mac. `bench_view_streams` read or forwarded 30,000 small messages per run. `bench_owned_views` ran 2,000 operations per lane. The small-message lanes stayed within their prior timing ranges. Opening a cold view over a 64 KiB string improved after Plasmite learned to validate 32 consecutive ASCII bytes at a time.

| Local path | Before, ns per message | After, ns per message |
| --- | ---: | ---: |
| Read encoded Lite3 | 853 | 865 |
| Read decoded message | 1,155 | 1,216 |
| Read one view field | 976 | 973 |
| Decode the full view | 1,209 | 1,227 |
| Forward a view | 5,433 | 5,239 |
| Encode and feed typed input | 4,880 | 4,243 |
| Encode and feed via JSON | 5,144 | 4,318 |
| Open a cold view and read one field, 64 KiB string | 5,911 | 2,119 |

## Single-message API

Twelve paired release runs compared the public Rust `Message` with the earlier interface at `94dd55a`. Each process read or forwarded 30,000 small retained messages on the same Apple Silicon Mac. These are nanoseconds per message. Ranges show the fastest and slowest run.

| Requested work | Earlier API | `Message` |
| --- | ---: | ---: |
| Read the encoded bytes | 606 (591–634) | 748 (738–934) |
| Decode the full JSON object | 790 (771–809) | 925 (915–939) |
| Read one field | 773 (755–795) | 770 (759–814) |
| Decode to a Rust struct | 964 (958–989) | 961 (947–975) |
| Read and forward the message | 2,378 (2,349–2,400) | 2,381 (2,363–2,426) |

The encoded-only and full JSON lanes increased by about 0.14 µs each. The `Message` path carries an owned snapshot and validates its lookup index for later field access. Full JSON conversion reuses that validation and caches the result. Selected-field reads, typed decoding and forwarding overlapped the earlier ranges.

Build `bench_view_streams` in release mode at each revision. Run `bench_view_streams local LANE small 30000`, alternating revisions. Earlier lanes are `raw`, `json`, `view_selected`, `view_full` and `view_forward`. Match them to `message_raw`, `json`, `message_selected`, `message_full` and `message_forward` in the new build. Each run checks the result.

The Python debug comparison found near parity for metadata, native conversion and selected fields. Forwarding added 0.25–0.42 µs to the median. The Go debug comparison found overlapping ranges for selected fields and forwarding. [Python results](language-boundary-results/owned-views/python/README.md#one-message-in-the-public-api), [Go results](language-boundary-results/owned-views/go/README.md).

### Fixed field lookups and single-message reads

The reader now looks up fixed Lite3 envelope keys without copying them and checks tag types without opening an iterator. The Lite3 verifier also uses a short ASCII scan and checks each fixed node once. Seven alternating release runs on the same Mac compared the implementation in `b92a417` with `94dd55a`. Each process read 30,000 small records or 6,000 wide records. The wide fixture adds an object with 200 fields. Figures are median nanoseconds per message.

| Requested work | Small before → after | Wide before → after |
| --- | ---: | ---: |
| Read the encoded bytes | 610 → 693 | 3,207 → 3,566 |
| Decode the full JSON object | 808 → 870 | 13,983 → 14,856 |
| Read one field | 781 → 725 | 3,966 → 3,600 |
| Decode to a Rust struct | 971 → 914 | 17,361 → 16,880 |
| Read and forward the message | 2,415 → 2,331 | 6,840 → 6,451 |

The encoded and full-JSON runs still take longer than the earlier API. The new reader checks the Lite3 lookup index on read so a caller can later use the same message for selected fields, typed decoding, or forwarding. Run the commands above with fixture `small 30000` or `wide 6000` to repeat the comparison.

Nine alternating pairs on the same local Node pool used the same native debug library. At 128 B, feed plus a selected field took 23.3 → 22.7 µs, and fetch plus a selected field took 21.2 → 20.6 µs. At 64 KiB the corresponding comparisons were 99.2 → 97.9 µs and 29.5 → 28.9 µs. The new path used `message.field()` to match the earlier direct view lookup.

#### Catch-up and relay with release builds

Twelve paired runs on an Apple M5 Pro compared `94dd55a` with the single-message implementation. Both used a release native library. Rust drained a prefilled local pool and verified the result. Python 3.14.10 used freshly built native extensions on both revisions and copied a prefilled pool into a second local pool. The timed interval included opening the reader, reading each message and, for Python, appending it to the destination with default `fast` durability. The Python benchmark checked every source and destination sequence and read the first and last copies back outside the timed interval. Fixture creation stayed outside the timed interval.

Wall time in microseconds per message, shown as median and range. The final column counts the pairs where the new API took longer.

| Workload | Messages | Earlier API | `Message` | Slower pairs |
| --- | ---: | ---: | ---: | ---: |
| Rust, read raw bytes, 554 B | 30,000 | 0.601 (0.594–0.680) | 0.755 (0.740–0.852) | 12/12 |
| Rust, read raw bytes, 10,423 B | 5,000 | 3.227 (3.130–4.932) | 3.660 (3.559–4.010) | 11/12 |
| Rust, decode full JSON, 554 B | 30,000 | 0.804 (0.784–0.872) | 0.927 (0.915–0.987) | 12/12 |
| Rust, decode full JSON, 10,423 B | 5,000 | 13.899 (13.592–15.330) | 14.938 (14.679–16.974) | 12/12 |
| Python, relay one-field objects | 5,000 | 4.770 (4.680–6.000) | 5.095 (5.030–5.710) | 11/12 |
| Python, relay objects with 160 nested fields | 800 | 19.280 (18.760–22.320) | 19.545 (18.860–22.810) | 9/12 |

Rust's selected-field and typed-decode controls also ran at both sizes. Their ranges overlapped, with medians within 6% of the earlier API. For Python, CPU time followed wall time. The median paired wall-time increase was 6.8% for small messages and 1.0% for wide messages.

For Rust, run the same `bench_view_streams` lane pairs above with `small 30000`
and `wide 5000`. For Python, use `bindings/python/benchmarks/message_surface.py`
from `b92a4174` with `--operation relay --repeats 1`. Run that script against
the two historical builds. It checks the data in the message each build
returns during setup. Set `PYTHONPATH` to each build's native Python package and
`PLASMITE_LIB_DIR` to its versioned release library directory. Alternate
which revision runs first in each pair.

### Indexed starts and HTTP streaming

The 2.0 performance fixes restore the sequence index for range starts and use
the same frame-header scan as point reads when the index misses. HTTP waits for
room in the output queue and formats JSON directly from the encoded frame.
These changes keep the existing selection and stream-ending rules.

Optimized builds on the same Apple Silicon Mac gave these medians against
`80a92f1`. The indexed pool had 300,000 small records and 600,000 index slots.
The HTTP transfers used loopback and read 2,000 records with a 16,000-byte
text field. Each run verified the requested sequences or returned record.

| Workload | 1.x baseline | 2.0 with fixes |
| --- | ---: | ---: |
| CLI fetch of sequence 300,000, indexed | 2.76 ms | 2.69 ms |
| CLI fetch of sequence 300,000, no index | 19.15 ms | 18.95 ms |
| HTTP time to first record at sequence 300,000 | 0.21 ms | 0.19 ms |
| HTTP Lite3 transfer | 55.91 ms | 10.11 ms |
| HTTP JSON transfer | 27.81 ms | 20.58 ms |

The CLI and point HTTP runs alternated the two builds seven times. The
unindexed CLI check used 21 runs per build after warmup. The HTTP transfers
used ten runs per build after warmup. To reproduce the point checks, create a
256 MiB pool with `pool create --size 256M --index-capacity 600000` and seed it
with 300,000 small records. Time `fetch POOL 300000` or the first record of an
HTTP fetch starting at `since=300000`. Set the index capacity to zero to
measure the scan. For HTTP throughput, compare a complete 2.0 fetch with a
1.x finite follow of the same retained records.

Against the original 2.0 candidate (`e4b2429`), a time seek past all 300,000
retained records reduced a concurrent writer's median lock wait from 17.4 ms
to 14.7 ms. The seek still holds a shared lock to select the first matching
record from a consistent opening snapshot. With 64 quiet cancellable HTTP
readers, the client used two native threads and 6.9 MiB of resident memory,
down from 65 threads and 13.2 MiB. All readers still close on cancellation.

### Direct decoding and view validation

Local Rust message reads build the owned result from checked Lite3 values.
They keep the previous exporter as a fallback when the direct path cannot
read a legacy document. View validation remembers the checked node at each
tree depth during the walk and still checks every key and value.

Seven interleaved release-build runs against `4c0938b` gave these medians
using `bench_view_streams local`. Both builds ran on the same Apple Silicon
Mac. The x64 binaries ran through Rosetta. Times are µs per message and include
reading the record from the pool.

| Workload | ARM64 before → after | x64 before → after |
| --- | ---: | ---: |
| Decode a message with 32 KB of text | 10.00 → 3.53 | 11.89 → 4.65 |
| Decode a wide object | 18.17 → 14.65 | 40.97 → 35.45 |
| Decode a 1,000-element integer array | 24.06 → 14.06 | 34.81 → 22.00 |
| Open a wide view and read one field | 4.71 → 4.04 | 7.59 → 6.41 |

Use the `json` lane with the `long`, `wide`, and `array` fixtures and
`view_selected` with `wide`. The raw array control and small selected views
had overlapping timing ranges. Compatibility checks compare decoded values
and errors with the previous JSON round trip, including the stored 1.3.0
fixture, exact floats, native bytes, and a legacy count mismatch.

### Direct writes, HTTP JSON and view field reads

Rust `Pool::feed` writes native values with the private Lite3 builder. It
matches the legacy encoder's generation counter by discounting buffer growth
retries when it seals the message. Values outside the private writer's
domain still use the legacy encoder. HTTP JSON reads check the payload once,
then format directly from that checked snapshot. Validated views read scalar
fields from their stored bytes.

These medians compare optimized builds against `a2a2e8c` on the same Apple
Silicon Mac. The x64 builds ran through Rosetta.

| Workload | Before → after |
| --- | ---: |
| Feed a message with 32 KB of text, ARM64 | 21.25 → 6.48 µs |
| Feed a 1,000-integer message, ARM64 | 61.52 → 36.01 µs |
| Feed a message with 32 KB of text, x64 | 26.43 → 10.39 µs |
| Feed a 1,000-integer message, x64 | 88.71 → 53.10 µs |
| Fetch 2,400 wide messages as HTTP JSON over loopback | 38.24 → 31.30 ms |
| Fetch 2,000 integer-array messages as HTTP JSON over loopback | 53.68 → 42.18 ms |
| Sum 1,000 integers from an open view, ARM64 | 10.26 → 8.70 µs |

Feed timing includes the append and complete receipt for 3,000 writes per
run. The view result uses the `view_array_cursor` lane of
`bench_owned_views`. The HTTP runs verify the full response, including its
ending, against the baseline. Feed and HTTP results use seven measured runs per
build. The view result uses six. Small writes and HTTP reads with a tag that
matches no records had overlapping timing ranges.

## Python async publishing over HTTPS

Python's async client reuses one idle connection for consecutive feeds.
Each write still presents its current access key. The client reconnects
before sending if the previous connection has closed or its certificate
has expired. If the connection fails after sending, the caller gets an
error and can check the pool before retrying.

Five alternating pairs on Apple silicon used CPython 3.14.10 with the
native extension and the same server binary on loopback. Each trial
warmed the connection, then sent 250 messages through an open pool. A
separate reader checked every sequence, sender and payload. The figures
show median throughput and the median of each trial's p95 receipt latency.

| Workload | Baseline messages/s | Reuse messages/s | Baseline p95 | Reuse p95 |
| --- | ---: | ---: | ---: | ---: |
| JSON heartbeat | 1,718 | 4,699 | 0.750 ms | 0.256 ms |
| 16 KiB of Python bytes | 1,634 | 4,112 | 0.771 ms | 0.301 ms |

A separate run counted TCP connections. After warmup, the baseline opened
50 connections for 50 writes on each workload. The candidate opened zero
additional connections. The timed runs connected directly to the server.

The archive (evidence archive `python-async-https-feed-2026-11-22.tar.gz`) contains the
samples, the comparison runner, the connection-counting probe, the source
patch against `8c636a4`, and the artifact hashes. Restore it with
`python3 scripts/benchmark_catalog.py restore python-async-https-feed mac OUTPUT`.
Stage the release CLI as `plasmite` and the matching client libraries in
`baseline/` and `candidate/` beside the scripts. Set `PYTHONPATH` to the
source bindings with the native extension built and run `python3 compare.py`.
Pass `--count-connections` for the separate socket check.

## End-to-end binding operations on Debian

Six alternating rounds compared `d209f7e3` and `49f2fd61` in an
uncapped Debian ARM64 Fusion guest with four virtual CPUs. Both clients
used the same `49f2fd61` server over authenticated loopback HTTPS.
Local pools used tmpfs. Node 24.22.3, CPython 3.13.5 and Go 1.27.4 ran
the public interfaces. The workers checked 220,128 messages in measured
runs. HTTPS and local writes warmed the connection or pool before timing
and verified the stored data and receipts afterward. The read timings
include fetch, iteration and its checks. Batch times include every
32-message call and its receipts.

| Operation | Records | Before, median (range), ms | Four fixes, median (range), ms | Speedup |
| --- | ---: | ---: | ---: | ---: |
| Node HTTPS fetch, small, one field | 4,000 | 51.4 (46.1–56.2) | 36.8 (33.7–42.1) | 1.40× |
| Node HTTPS fetch, 256 fields, one field | 1,400 | 157.7 (149.0–163.7) | 66.6 (63.4–72.5) | 2.37× |
| Node HTTPS fetch, 256 fields, all fields | 1,400 | 346.6 (341.2–368.9) | 255.6 (253.9–263.4) | 1.36× |
| Node local `feedMany` | 4,096 | 141.5 (134.1–149.2) | 25.5 (23.8–26.7) | 5.54× |
| Node HTTPS `feedMany` | 2,048 | 112.2 (101.0–135.7) | 71.8 (68.8–73.9) | 1.56× |
| Async Python HTTPS feed, small | 500 | 111.6 (104.8–113.5) | 109.9 (108.8–135.8) | 1.02× |
| Async Python HTTPS feed, 16 KiB bytes | 400 | 112.6 (108.9–114.5) | 107.9 (104.8–110.1) | 1.04× |
| Go local forward | 4,000 | 10.48 (10.08–11.11) | 7.69 (7.58–8.54) | 1.36× |
| Go HTTPS forward | 500 | 74.9 (72.4–75.2) | 73.8 (72.2–76.6) | 1.02× |

The best results came from fewer passes through records on the Node
paths. Most Python HTTPS and Go HTTPS elapsed time remained in the
complete request path. Small Python feeds improved in three of six
pairs, and Go HTTPS forwarding in four. Treat those two differences as
within trial variation. Python's 16 KiB feed improved in all six pairs.

The Go local result above includes the detached fast path that skipped
checking data again. It describes that revision. The release follow-up
restores the check.

```sh
python3 scripts/benchmark_catalog.py restore debian-binding-round-trips four-fixes-49f2fd61 OUTPUT
```

### Shared-path recheck

The same nine lanes checked another 220,128 messages comparing
`d209f7e3` and `3338b523` against the original `49f2fd61` server. No
Mac builds ran during these trials. The follow-up keeps one native
builder batch commit for Go, Node and Python. It rechecks detached Go
snapshots before forwarding and keeps the existing Node timestamp parser
and I/O error kind.

| Operation | Records | Before, median (range), ms | Shared paths, median (range), ms | Speedup |
| --- | ---: | ---: | ---: | ---: |
| Node HTTPS fetch, small, one field | 4,000 | 48.24 (44.09–53.47) | 41.91 (31.86–94.07) | 1.15× |
| Node HTTPS fetch, 256 fields, one field | 1,400 | 153.49 (151.43–167.39) | 66.16 (62.19–71.64) | 2.32× |
| Node HTTPS fetch, 256 fields, all fields | 1,400 | 347.50 (337.05–374.45) | 269.15 (259.42–275.04) | 1.29× |
| Node local `feedMany` | 4,096 | 137.34 (132.58–142.09) | 25.27 (24.64–27.09) | 5.43× |
| Node HTTPS `feedMany` | 2,048 | 120.44 (107.19–141.17) | 80.49 (74.99–99.76) | 1.50× |
| Async Python HTTPS feed, small | 500 | 127.23 (110.47–174.02) | 109.30 (107.32–118.31) | 1.16× |
| Async Python HTTPS feed, 16 KiB bytes | 400 | 110.85 (109.15–112.79) | 105.50 (104.54–108.15) | 1.05× |
| Go local forward | 4,000 | 10.30 (10.13–12.22) | 9.79 (9.69–9.97) | 1.05× |
| Go HTTPS forward | 500 | 71.51 (71.03–73.42) | 72.22 (70.83–105.63) | 0.99× |

Node local batch p95 fell from 1.85 to 0.31 ms per 32-message call.
HTTPS batch p95 fell from 4.18 to 2.92 ms. Every paired wide Node read
and Node batch run improved. Small Node read ranges overlap. Python
16 KiB feeds consistently took less time. The small Python feed
improvement varied between the two cohorts. Go forwarding with the
data check took about 5% less time locally. The Go HTTPS ranges overlap.

```sh
python3 scripts/benchmark_catalog.py restore debian-binding-round-trips shared-paths-3338b523 OUTPUT
```

## Node single feeds and ready reads on macOS

On a physical ARM64 Mac with Node 24.22.2, `be9adbb1` and `63e0aede`
used the same optimized core library and server. The HTTPS worker made
30 warm-up writes, then timed every feed through its receipt. A finite
fetch checked the stored sequences, times, payloads, tags, source and
authenticated sender. Both versions used the same HTTPS listener,
certificate and access key in twelve balanced pairs.

| HTTPS single feeds | Records | Before, ms | After, ms |
| --- | ---: | ---: | ---: |
| Small, through receipt | 400 | 113.0 (108.2–149.5) | 102.5 (97.9–115.9) |
| Small, including readback | 400 | 123.8 (118.4–161.5) | 112.8 (108.7–125.8) |
| 256 fields, through receipt | 200 | 145.0 (142.4–149.1) | 78.3 (76.7–83.6) |
| 256 fields, including readback | 200 | 186.0 (182.0–189.9) | 121.1 (119.8–125.2) |

The wide feed uses the existing checked batch encoder to write a
request directly. The earlier single-feed path built a temporary
message and walked it to serialize the request. The small-feed
ranges overlap.

| Local checked replay | Records | Before, ms | After, ms |
| --- | ---: | ---: | ---: |
| One-item batches, small | 14,000 | 206.1 (201.6–217.8) | 91.5 (89.1–101.6) |
| Iterator, small without tags | 14,000 | 97.4 (89.1–115.3) | 90.6 (88.8–100.5) |
| Iterator, small with one tag | 14,000 | 106.8 (103.2–115.9) | 95.4 (93.8–100.6) |
| Iterator, 16 KiB without tags | 2,400 | 51.9 (48.3–63.3) | 49.7 (48.7–59.7) |

A batch of one now uses the single-read probe. In a separate run that
held the file lock, the event loop stayed responsive and the read
returned the correct record after release. Twelve balanced pairs
measured ready one-item batches. Eight balanced rounds measured
ordinary iterators. The singleton iterator change accounted for most
of the improvement in the tagged case. The isolated one-call data
getter had overlapping ranges in every workload.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-astra-hot-paths-2026-12-01 OUTPUT
```

## Node UDP feed and readback

Twelve balanced pairs on a physical ARM64 Mac with Node 24.22.2 compared
`0befa49c` and `1785eb4` against the same loopback hub. Each trial sent one
datagram and waited for the corresponding local read before sending again.
The loop checked the stored sequence, payload, tags, and forwarded source
on all 79,200 timed deliveries.

| Workload | Messages per trial | Before, ms | Direct snapshots, ms |
| --- | ---: | ---: | ---: |
| Small object | 1,200 | 132.7 (130.0–158.8) | 116.6 (113.7–124.9) |
| 256-field object | 800 | 475.9 (460.5–491.0) | 212.8 (203.9–237.1) |
| 16 KiB text object | 500 | 100.1 (96.1–105.4) | 81.8 (78.6–90.7) |
| Forward an existing 256-field message | 800 | 382.6 (380.0–400.9) | 153.2 (151.7–155.5) |

For wide objects, median send time fell from 412 to 95 µs. The
median of per-trial p95s from feed through verified readback fell
from 634 to 277 µs. New objects cross into the add-on as checked
snapshots. Forwarding an existing native message reuses its view.
Both go through the same device encoder.

Captured packets kept the same framing, fields, exact number tokens
and byte markers. The empty object and explicit JSON cases matched
byte for byte. Typed and forwarded objects kept their data property
order from the snapshot, where the old path sorted some keys.

```sh
python3 scripts/benchmark_catalog.py restore plain-loops node-udp-feed-round-trip-2026-12-01 OUTPUT
```

## Follow-up on measured 2.0 gaps

The following checks compare the optimized `642861d5` build with changes
that went into `7b7f3fd6`, `d56259ac` and `1e3dd776`. The Mac was an
M5 Pro. The Debian and Windows ARM64 hosts were VMware Fusion guests on
that Mac. Each replay checked the sequence and data of every record.
Times give medians and full observed ranges.

### Feed and replay changes

| Host and operation | Before | After |
| --- | ---: | ---: |
| Mac Python, sustained 192 KiB PNG handoff | 3,557 msg/s (3,096–3,637) | 4,674 msg/s (4,124–4,825) |
| Debian asyncio Python, 2,400 × 16 KiB handoffs | 272.1 ms (221.2–317.5) | 85.4 ms (75.4–100.6) |
| Debian Node, 2,400 × 16 KiB handoffs | 208.5 ms (201.2–220.1) | 101.2 ms (97.0–104.5) |
| Debian Go, 14,000 small records | 32.9 ms (31.5–36.2) | 28.4 ms (27.9–29.6) |
| Debian Go, 2,400 × 16 KiB records | 65.1 ms (62.7–68.2) | 61.9 ms (60.4–64.7) |
| Mac CLI finite fetch, 2,400 × 16 KiB records | 61.9 ms (54.2–65.6) | 44.4 ms (42.3–46.8) |
| Debian CLI finite fetch, 2,400 × 16 KiB records on tmpfs | 50.4 ms (49.5–50.8) | 32.0 ms (31.7–55.7) |
| Debian CLI timed fetch, 4,096 × 16 KiB log records on ext4 | 158.7 ms (145.8–184.6) | 129.5 ms (118.6–168.0) |
| Windows CLI timed follow, 10,000 × 16 KiB log records | 1,011 ms (968–1,106) | 877 ms (838–1,061) |

The PNG loop exports and checks every byte and sequence. Encoding
Base64 into the message buffer avoids copying a temporary string. The
stored data and metadata bytes matched on both builds, and the 32-byte
control's ranges overlapped. The change affects publishers sending large
byte fields as fast as a reader can consume them.

Six more rounds on each host included the legacy Python byte API.
Checked 192 KiB PNG handoffs reached 5,001 messages/s (4,654–5,048)
on the Mac and 4,087 (3,788–4,248) on Debian. The 1.3 medians were
6,440 (5,343–6,767) and 5,225 (3,748–5,293), respectively.
The candidate still delivered about 22% fewer images per second at
the median on both hosts.

A shallow 16 KiB string fit the bounded inline feed trial in Node and asyncio
Python. Handing that write off to a worker previously cost more than
committing it. The tested candidate keeps contended feeds, expensive values
and expensive retention work off the event loop. Asyncio also yields
after 64 consecutive inline feeds. The Go binding now formats the checked
data span when callers ask for JSON, skipping the work of reopening the
envelope. It keeps exact numbers, last-key-wins inside data and independent
output bytes.

Six more interleaved Debian rounds included 1.3. Go checked small replay
in 26.3 ms (25.9–29.3) against 26.1 ms (25.9–26.6) on 1.3.
Go replayed the larger records in 58.0 ms (56.8–58.9) against
64.3 ms (61.6–65.0). Node checked 16 KiB handoffs in 108.2 ms
(98.0–165.7) against 186.3 ms (174.7–223.4) on 1.3. The same
Node rounds measured 228.1 ms (195.6–248.0) against 281.8 ms
(230.7–291.2) for small handoffs.

The Mac event-loop check used 1,000 writes per binding and shape. A
3,000-character string of control bytes fit the inline record limit.
A 16,384-character string of the same bytes expanded to about 96 KiB
in JSON and went to a worker on every call. On a 64 KiB pool, both
bindings deferred 998 of 1,000 writes once each append had to evict
an old 16 KiB record.

| Mac event-loop check | Node | Asyncio Python |
| --- | ---: | ---: |
| 16 KiB ordinary text, median time before yielding | 18 µs | 28 µs |
| Inline control text, longest observed call | 99 µs | 60 µs |
| Oversize escaped text, longest observed time before dispatch | 204 µs | 66 µs |
| Queued callback during 64 consecutive inline feeds, longest observed | 1.15 ms | 0.79 ms |

The longest single Node call was 6.25 ms on the first write of one run.
The longest after the first call in each shape was 1.10 ms in Node
and 61 µs in asyncio. The Node probe times the synchronous part of
`feed()`; the asyncio probe also includes scheduling its task and
the marker callback. These are observed wall times on one Mac.

The CLI now bounds local finite fetch groups by both bytes and record count.
The checked 14,000-small-record fetch held at 12.9 ms on Debian and changed
from 22.3 to 21.2 ms on the Mac. The 2,400-record 1.3 medians were 34.3 ms
on Debian and 46.8 ms on the Mac. The longer 4,096-record ext4 trial still
had a 4% gap to the 1.3 median of 124.5 ms (117.1–154.5). It used the
original workload behind Ergo task 35ODLL. The native stack profile
remains open.

On Windows the committed writer packs a line and its newline into one
write, including when only one record is ready. The five matched rounds
measured 849 ms (789–892) on 1.3. A separate seven-round prototype
measured 866 ms (834–896) with one write and 1,011 ms (968–1,042)
with two. The native CLI pipe tests passed on the ARM64 guest.

Sixteen quiet CLI followers on the Windows ARM64 guest used a
median 0.31% of one CPU (0.10–0.42%) on 2.0 and 2.37%
(1.82–2.76%) on 1.3. Each build ran four 30-second samples.
Every reader checked a record before and after the idle interval.
Two 30-second repeats with the original Rust harness measured
0.52–0.99% on 2.0 and 1.77–2.50% on 1.3. The earlier Rust
result above 1% did not recur in those two runs.

### Rust, Node and tags

On Debian, the checked Rust replay of 4,800 × 16 KiB records took
33.2 ms (32.7–33.5) against 30.3 ms (29.8–30.7) on 1.3. A separate run
timed the read call and the caller's field checks around each record.
The read call took 28.1 ms in 2.0 versus 28.9 ms in 1.3. The caller
phase took 5.1 versus 2.0 ms. In 2.0, that phase includes the first
`Message::data()` conversion from a checked view to a Serde value.
The 1.3 read call already returns the Serde value. This puts the observed
cost in delivering owned JSON to callers of that API. The Debian guest
blocks unprivileged stack sampling, so these are call timings.

Before the inline feed change, checked small Node handoff on Debian
already took 199 ms versus 317 ms on 1.3. Small retained reads still
took 96.2 ms versus 67.8 ms. The Mac check held the build and input fixed
and removed only the tag check. Across 14,000 unfiltered records that
reduced 2.0 from 91.6 to 55.2 ms and 1.3 from 74.3 to 70.5 ms.
The check includes caller-side iteration and comparison. It points to
the cost of exposing metadata and tags through Node's views.

On the Mac, a scratch per-message tag cache changed checked empty-tag
replay from 99.7 to 98.6 ms, with overlapping ranges. A second prototype
used ordinary JavaScript metadata and arrays after first access.

| Checked replay, 14,000 small records unless noted | Current views | Plain metadata prototype |
| --- | ---: | ---: |
| Empty tags | 92.8 ms (89.2–98.8) | 72.0 ms (71.0–74.7) |
| One tag | 107.4 ms (102.7–120.2) | 76.0 ms (75.4–77.4) |
| Two tags | 124.3 ms (117.0–140.7) | 84.0 ms (77.6–89.4) |
| Empty tags, 2,400 × 16 KiB | 55.6 ms (52.3–59.4) | 53.0 ms (49.4–57.5) |

The prototype failed an existing test that requires metadata assignment
to throw, so it did not land. Preserving read-only behavior, detached
exports and forwarding is part of a binding fix. Keep ordered
`meta.tags` strings in the format. Agents use multiple independent tags
to select handoffs, and the browser uses the first tag as a display
fallback. The browser's `answer:<seq>` convention is local to a pool.
If an application needs to pair answers across copied transcripts, it can
put a stable correlation ID in its data. The pool stores the tag list
once. A tag index would address
sparse filtered searches, a separate workload. The prior Debian
sparse scan took 14.8 ms across 65,536 small records at a 0.1% match
rate. [Sparse-read results](retained-reads.md)

#### Node metadata compatibility recheck

Keep the current views in 2.0. Frozen objects silently ignore assignments in non-strict JavaScript, while Plasmite's existing test requires a throw. A compatible prototype materialized metadata in one native call and used shared mutation guards. It passed 61 focused tests on each host, including mutation, serialization and forwarding checks.

Eight alternating pairs used Node 24 on an M5 Pro Mac and a Debian 13 ARM64 Fusion VM. Both variants used the same optimized Rust library from `581e8378`. Each run checked the sequence, payload and tags of every message. Times are medians and full observed ranges in milliseconds.

| Checked replay | Mac control | Mac guarded prototype | Debian control | Debian guarded prototype |
| --- | ---: | ---: | ---: | ---: |
| 14,000 small records, empty tags | 92.9 (89.6–119.8) | 88.3 (81.9–108.4) | 105.6 (96.0–114.3) | 95.7 (91.7–105.5) |
| 14,000 small records, one tag | 104.6 (102.5–109.3) | 88.1 (86.5–93.7) | 116.8 (110.2–126.0) | 96.8 (94.1–103.6) |
| 14,000 small records, two tags | 117.7 (115.1–128.6) | 90.6 (89.2–97.2) | 130.1 (128.0–152.9) | 100.8 (94.6–105.4) |
| 2,400 × 16 KiB, empty tags | 50.2 (47.3–65.9) | 46.6 (46.3–49.7) | 55.3 (51.9–79.1) | 57.1 (51.1–66.6) |

A separate direct-object run took about 73 ms on both hosts for the small empty-tag lane. Creating guarded objects and preserving references for serialization and forwarding gave up most of that gain. In six paired Mac runs, retaining 14,000 checked two-tag messages increased the median JS heap delta from 13.23 to 14.39 MiB, about 87 bytes per message. Empty-tag heap use fell from 13.10 to 11.97 MiB. The measured gains and memory cost leave the prototype out of 2.0.

Restore the matched results, test logs and reproducible variants with `python3 scripts/benchmark_catalog.py restore plain-loops node-metadata-compatibility-2026-12-01 OUTPUT`.

### Capped production scenarios

For the Debian HTTPS catch-up, the VM scope allowed 25% of one CPU and
512 MiB. Five 10,000-record, 16 KiB runs took 5.11 s (3.81–6.59) with
the full verifier inside the scope, and 1.40 s (1.38–1.80) with the
verifier on a separate CPU. The shared verifier used 638 ms of CPU at
the median. The entire scope can use about 500 ms in two seconds.
The outside-verifier run measured 140 ms of median server CPU, including
system time, and 230 ms of CLI CPU. Throughput under the shared quota
depends on how much work the consumer performs alongside Plasmite.

Four publishers and four readers on the same cap delivered all
committed records in three rounds each at 2,000, 3,000 and 4,000
writes/s, without rejects. At 4,000/s the 2.0 scheduled-to-last p99 was
6.1 ms (0.2–12.4), and feed-to-last was 0.5 ms (0.1–0.5). At
3,000/s the scheduled p99 was 36.2 ms (34.6–39.8), with median writer
start already 34.6 ms late. A one-reader control at 4,000/s had a
0.1 ms median scheduled p99. The earlier 1.3-second tail did not recur.
The data separate time spent waiting to publish from delivery after
feed begins.

The existing Windows x64 watcher results put the heavier load at
100 writes/s beyond the tested operating envelope. The HTTP/1.1
publisher sustained roughly 56 writes/s and shared HTTP/2 took over
one second to reach the last watcher at p95. The ARM64 VM does not
repeat that test host. Ergo JGB6OP tracks the x64 comparison and
separating publisher, scheduler and delivery costs. [Watcher results](watcher-capacity/README.md)

Eight-reading device batches can hold the first reading for 17.5 ms
while filling at 400 readings/s per device. The later Windows scenario
did not repeat the earlier scheduled-send p99 regression. Keep both
the scheduled and feed-to-read clocks visible. [Device and fan-in results](local-load.md)

Restore the scripts, patch identities and samples with
`python3 scripts/benchmark_catalog.py restore plain-loops astra-follow-up-2026-12-01 OUTPUT`.

## Integration checks

The pre-2.0 owned-view checkpoint passed `just check` and
`just release-gate`, including language bindings, C interface checks, packaged
native and addon-free Node installs, and native/fallback Python wheels. An
additional Node run with explicit garbage collection checks retained children.
The final accepted implementation passes all 127 Node cases on both Node 24
and Node 26, including actual portable-to-native forwarding.
[Recorded commands, wheel hashes and logs](language-boundary-results/owned-views/final-integration.json)
identify this checkpoint; later measured changes need their affected checks.
