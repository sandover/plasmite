# Node views and input performance

## Small records through the 2.0 Node reader

Five interleaved rounds on native ARM64 macOS and Debian compared optimized
1.3.0 and `fbdd976b` builds using Node 24. Each round checked the sequence
and two application fields for all 14,000 small messages. The handoff lane
also checked every feed receipt. The retained lane seeded the pool before
timing and measured only the reads and checks.

| Workflow | 1.3.0 | 2.0 |
| --- | ---: | ---: |
| macOS handoff | 39,745 (38,014–40,155) | 30,079 (28,665–30,918) |
| macOS retained read | 238,345 (233,295–241,883) | 65,262 (65,134–66,090) |
| Debian handoff | 70,574 (68,455–71,703) | 10,616 (10,468–10,808) |
| Debian retained read | 270,271 (256,299–279,105) | 23,556 (23,400–24,034) |

Rates are median messages per second with the measured range. The 1.3
reader reads synchronously and parses the JSON envelope. The 2.0 reader
awaits each record and reads the same fields through its view. In a
separate instrumented Debian run, the 2.0 reader spent 621 of 648 ms
awaiting 14,000 single-record reads. Its V8 profile spent about two-thirds
of its time idle. Grouping the same checks with `readMany({ max: 64 })`
took 57 ms in that diagnostic run. The 1.3 synchronous check took 62 ms.

Restore the result files, drivers, and profiles with
`python3 scripts/benchmark_catalog.py restore node-views node-read-handoff-mac-debian PATH`.

Node views let callers read a selected field without constructing unused
JavaScript objects. Natural property access uses Proxy wrappers, and explicit
native conversion builds ordinary containers. A child retains its entire
message. See the [Node SDK](../../../../bindings/node/README.md) for the public
interface. The earlier experiments below used Lite3.

Native streams keep parked reads off Node's shared filesystem and DNS worker
pool. This improves delivery to a rare active reader among many idle readers,
while private workers and per-handle waits consume threads and memory. Tiny
message views and full conversion can cost more than JSON; the comparisons
below retain those limits.

### Isolating the thread handoff on Debian

Node 2.0 sends each single read to a worker, even when the record is already
in the pool. The worker checks for a ready record and posts its result back to
Node's event loop. To measure the cost, a scratch addon built from
`fda3670e` ran the same native read and produced the same message view inline.
The inline test also skipped the promise and async iterator bookkeeping.

Five alternating rounds on the ARM64 Debian 13 Fusion VM with Node v24.22.3
checked the sequence and two fields in each of 14,000 retained messages.
Each round seeded a fresh pool before timing. The VM ran without the Pi-like
CPU limit.

| Read path | Calls | Median ms (range) |
| --- | ---: | ---: |
| 1.3 synchronous read and JSON parse | 14,000 | 54.7 (53.3–56.2) |
| 2.0 async single read | 14,000 | 638.1 (608.2–701.6) |
| 2.0 inline probe | 14,000 | 61.8 (60.1–81.7) |
| 2.0 async batch, up to 64 records | 219 | 58.4 (57.0–61.4) |

The inline probe removed about 99% of the extra wall time over 1.3 in this
workload. A separate test held the pool file lock for 150 ms in another
process. The inline zero-timeout read still blocked for 150 ms. The timeout
limits the wait for a new message. The worker also protects the event loop
from lock waits and long scans. A production fast path needs a small work
limit and must hand off immediately if it can't take the lock.

Restore the scripts, raw samples and artifact hashes with
`python3 scripts/benchmark_catalog.py restore node-views node-retained-inline-debian PATH`.

### Ready local reads after the fix

Build `93e9eee` reads one small local record inline when it can take the lock
immediately. The worker handles contention, empty reads and anything that
needs more work. The JavaScript reader gives timers and I/O a turn every
64 inline records.

Five alternating rounds checked 14,000 small retained messages per
lane, using Node 24 on the ARM64 Mac and the ARM64 Debian 13 Fusion VM
without the Pi-like CPU limit. The first three rows use the same read and
selected-field checks as the thread-handoff experiment. The last two
check `message.data` in the README's ordinary read loop, including the
end-of-reader check for the 2.0 iterator.

| Read path | Mac median ms (range) | Debian VM median ms (range) |
| --- | ---: | ---: |
| 1.3 synchronous read and JSON parse | 57.0 (56.2–60.2) | 52.7 (52.5–55.2) |
| 2.0 async single read | 69.9 (67.2–72.9) | 72.0 (65.8–80.0) |
| 2.0 async batch, up to 64 records | 43.2 (42.5–46.2) | 55.5 (55.0–67.9) |
| README loop, 1.3 | 57.4 (56.5–61.9) | 58.0 (54.9–62.0) |
| README loop, 2.0 | 75.6 (73.2–82.7) | 83.1 (70.4–83.8) |

The 2.0 single-read median still takes 23% longer than 1.3 on the Mac and
37% longer on Debian. The ordinary loop takes 32% and 43% longer. In one
instrumented Mac run of that loop, V8 attributed samples to view creation,
garbage collection and async reader code. The profile cannot divide the
remaining cost between native validation and JavaScript work.

On both hosts, a second process held the file lock until Node asked it
to release it. The event loop ran in about 0.23 ms with the read still
pending, and the reader returned sequence 1 after release.

Restore the samples, drivers and Mac V8 profiles with
`python3 scripts/benchmark_catalog.py restore node-views node-single-read-mac-debian PATH`.

### Feed and read costs after the ready-read fix

Five alternating rounds on each host fed and checked 14,000 small JSON
messages. The timed phases surround the public feed and read calls. The
loop also verifies every receipt, sequence and two selected fields.
Values are medians in milliseconds. Raw samples retain the run-to-run
spread. The comparison uses `04db8c01` and `93e9eee`.

| Host and build | Total | Feed phase | Read phase |
| --- | ---: | ---: | ---: |
| Mac, 1.3 | 380 | 311 | 67 |
| Mac, 2.0 | 297 | 217 | 64 |
| Debian ARM64 VM, 1.3 | 258 | 183 | 69 |
| Debian ARM64 VM, 2.0 | 840 | 682 | 121 |

The feed phase contains most of the remaining difference on Debian.
It includes input capture, append, worker dispatch and promise completion.
These timings alone cannot split those costs. Restore the checked samples
and driver with `python3 scripts/benchmark_catalog.py restore node-views node-feed-attribution-mac-debian PATH`.

A separate Debian control ran the same typed receipt append on the worker
and inline. The median for 14,000 checked feed-and-read operations was
738 ms with the worker, 145 ms inline and 213 ms on 1.3. The feed phase
took 602 ms with the worker and 67 ms inline. The inline probe used an
uncontended pool and allowed blocking work. Restore the probe and its
five alternating rounds with
`python3 scripts/benchmark_catalog.py restore node-views node-feed-receipt-probe-debian PATH`.

## Reproduce

The runnable harnesses live in
[bindings/node/scripts](../../../../bindings/node/scripts/):
`bench_views.js`, `bench_input_views.js`, `bench_input_cold.js`,
`bench_stream_scheduling.js`, `bench_portable_views.js`, and
`bench_json_result_copy.js`. Each script documents its arguments. Select fixed
packages with `PLASMITE_BENCH_BINDING`, alternate before/after runs, and separate
cold startup, warmed loops, process CPU, and allocation diagnostics.

[Input summaries](input-batching-summary.json),
[scheduling summaries](stream-scheduling-summary.json), and
[copy comparisons](#archived-evidence "raw-vs-json-copy.raw.json") retain measurements and controls.
Encoding through the portable core lost enough complete-path comparisons that
it did not become the native input default; the
[rejected experiment](wasm-input-reuse-summary.json) retains cold and warm costs.

## Integrated scheduling checkpoint

A release addon from the integrated source passes 48 fresh-process runs: local
and UDP, one/four/32/128 handles, JSON and owned results, three alternating orders,
100 records per handle. Every delivered value and sequence check passes. The
[summary](integrated-scheduling-summary.json) and
raw runs, exact sources and hashes (outside Git) retain
the complete comparison. Both result paths use the same frozen core library.

These tiny records expose wrapper costs. At 128 local handles, JSON takes
131 ms elapsed and 303 ms process CPU; owned selected reads take 157 and 269 ms.
At 128 UDP handles, JSON takes 605 ms elapsed and 352 ms consumer CPU; owned
reads take 600 and 432 ms. UDP timing excludes the server's CPU. These results
support no claim that views always beat full-message JSON parsing.

Filesystem probes finish in about 0.7–0.9 ms while native reads wait. Pending
128-handle runs use 144 threads and roughly 20.5 MiB resident memory locally or
29.5 MiB for UDP. Thread samples and resident memory describe this harness,
including its zero-timeout probes and runtime setup. The earlier alternative
matrix isolates the scheduling decision and rare-active-reader latency; this
checkpoint verifies the combined implementation and owned-result costs.

## Shared input traversal and bounded native writes

JavaScript now observes input objects in one shared walker for native and portable
encoding. The native sink sends at most 512 primitive operations per call through
10 KiB of reusable staging storage. Native code feeds those operations to the
existing Lite3 builder. It creates no intermediate native object tree or encoded
message copy. Bytes and checked subtrees reach the builder at their visit; later
hooks cannot change them. A small record combines initialization, its final span
and commit in one native call. The obsolete Rust object walker has retired.

The [five-pair steady summary](input-batching-summary.json) uses 500 untimed
warmups per lane, 2,000 operations (500 for the array), three alternating lane
orders and natural garbage collection. Medians first combine repeats within a
process, then combine process medians. The summary retains cold observations
and portable controls. All measured payload and identity checks pass.

| Input | Append + field before/after µs | Append CPU before/after µs | Append/read + field before/after µs |
| --- | ---: | ---: | ---: |
| Small | 15.60 / 13.64 | 17.55 / 16.99 | 29.79 / 28.65 |
| Wide | 113.12 / 84.19 | 118.31 / 89.24 | 139.03 / 112.55 |
| 64 KiB string | 27.44 / 25.81 | 32.48 / 31.12 | 44.90 / 41.80 |
| 4,096 objects | 1,214.81 / 530.14 | 1,263.21 / 573.37 | 1,390.47 / 693.72 |

The array saves about 56% of append time and 50% of producer/consumer time.
Its producer/consumer CPU falls from 1,474 to 777 µs. JSON producer controls stay
flat. JSON input still wins wide and object-array construction on these JSON-safe
fixtures; the string favors native input. Exact integers and native bytes have
their own checks and cannot use lossy JSON substitutions as equivalent controls.

Short runs tell a different story. With 20 warmups, 200 operations and forced GC
before each timed row, the one-call candidate's small append takes 21.90 versus
20.45 µs, and some CPU rows lose despite lower elapsed time. Longer steady runs
change warmup, duration and GC policy together. They establish that workload;
they do not isolate which VM stage causes each short-run difference.

Fresh-process first append takes about 1.35 versus 1.15 ms for small input and
1.55 versus 1.25 ms for wide input. The first array takes 2.38 versus 2.61 ms.
Cold costs include runtime initialization and first use; they remain separate
from steady throughput. Memory observations include runtime allocations and do
not establish exact peaks. The sink clears string references and retains one
10 KiB idle packet; reentrant captures use independent packets.

Actual portable views now import correctly into native pools. The bridge checks
the configured NativeView constructor and caches one checked native import per
foreign backend. A portable owner no longer passes as a native owner. Tests cover
whole/root/mixed/retagged inputs with exact integers, bytes and retained children.
Resource and encoded-size errors can surface at a flush or finish; deterministic
type/key/depth checks keep visit order, and failures publish no partial message.

## Reuse owned completion for UDP DATA

Owned UDP DATA now uses the local owned-message completion case. This removes an
intermediate Rust allocation and a second identity event that JavaScript
discarded. Legacy DATA and control events retain their existing representation.

[Five paired comparisons](udp-owned-completion-summary.json), with
raw runs and source (outside Git), show one-handle
saturated consumer CPU at 7.44 versus 6.31 ms per 100 messages. At 128 handles,
elapsed time changes from 558 to 591 ms and consumer CPU from 433 to 474 ms.
The before CPU range spans 321–627 ms; the unchanged JSON control also varies
widely. The one-handle paced p95 median rises from 317 to 372 µs. Keep these higher
median costs visible. This simplification establishes no general fanout performance gain. The benchmark
measures the complete producer/consumer process and excludes the UDP server CPU.

## Archived evidence

Restore the historical samples and the ABI and dispatch diagnostic logs.
The archives keep their original paths under `docs/performance`.

```sh
python3 scripts/benchmark_catalog.py restore node-views historical-samples /tmp/plasmite-node-views
python3 scripts/benchmark_catalog.py restore node-views run-details /tmp/plasmite-node-views
```

See the [evidence store guide](../../README.md) for archive checks and setup.


## Portable HTTP message decoding

The HTTP reader gets the sequence and timestamp from the same WebAssembly
call that builds its checked view. The earlier reader walked every JSON
field in JavaScript to recover the message identity, then copied the
original line to WebAssembly. JavaScript still decodes terminal controls.

On Apple silicon with Node 24.22.2, six alternating rounds each decoded
1,800 messages with 256 numeric fields. Every read checked the sequence,
nanosecond timestamp and one payload field. The median fell from 87.2 µs
per view (86.8–88.6 µs) to 23.5 µs (23.3–24.7 µs). This probe measures the
decoder alone. It excludes transport and pool I/O.

```sh
python3 scripts/benchmark_catalog.py restore node-views node-http-decode-2026-12-01 OUTPUT
```
