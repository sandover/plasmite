# Reading retained history

## Finite CLI catch-up after HTTPS batching

Five interleaved rounds on each host read and checked all 4,096 messages
in each history. The reader checked the full JSON payload and sequence of
every record, then verified that the finite read stopped. The comparison
uses optimized builds from the `v1.3.0` source, `b1fc1b2` before the batching
change, and `fbdd976` after it. Both hosts used loopback for HTTPS. The
Debian ARM64 Fusion guest kept its scratch pools on ext4.

| Host and read | Log bytes per message | 1.3.0 | Before | Candidate |
| --- | ---: | ---: | ---: | ---: |
| macOS ARM64, local | 96 | 14.9 (14.4–21.8) | 10.1 (9.4–10.2) | 10.5 (10.0–12.2) |
| macOS ARM64, local | 16,384 | 147.7 (139.6–149.1) | 160.7 (159.3–176.3) | 161.9 (159.6–216.3) |
| macOS ARM64, HTTPS | 96 | 80.1 (58.4–113.5) | 14.5 (13.7–16.6) | 14.4 (13.9–16.3) |
| macOS ARM64, HTTPS | 16,384 | 255.6 (235.6–321.9) | 156.7 (155.0–158.9) | 155.3 (155.0–157.8) |
| Debian ARM64, local | 96 | 7.7 (7.6–8.8) | 6.0 (5.8–6.5) | 6.1 (5.8–6.2) |
| Debian ARM64, local | 16,384 | 131.3 (119.5–137.2) | 168.5 (159.1–176.5) | 172.6 (157.6–176.3) |
| Debian ARM64, HTTPS | 96 | 350.6 (270.3–461.0) | 13.2 (10.1–28.1) | 18.1 (10.4–19.4) |
| Debian ARM64, HTTPS | 16,384 | 224.2 (202.1–263.4) | 165.3 (136.2–178.6) | 152.0 (137.0–163.3) |

The table gives median drain time and the measured range in milliseconds.
The candidate beat 1.3.0 in both HTTPS cases on both hosts. The before and
candidate ranges overlapped in every case. The Debian 16 KiB local read
took 31% longer than 1.3.0 at the median. A profile of that workflow remains
necessary before choosing another optimization.

Restore the inputs and results with
`python3 scripts/benchmark_catalog.py restore retained-reads finite-history-mac-debian PATH`.
The archive contains the runner and its dependencies. Each result file
records the three executable hashes and the exact payload size. Run
`bench_retained_reads.py` with `--surface cli --lane fetch-time`, 4,096 seed
records and depth, and five repeats for each transport and payload size.

### Linux CLI output

The follow-up kept the same 4,096 verified 16 KiB records and alternated
five rounds on Debian. Writing the existing message buffers together
reduced the drain median from 163.0 ms (156.6–168.1) to 147.9 ms
(146.0–152.1). The 1.3.0 median was 123.4 ms (119.5–132.3).
The Linux pipe suite passed, including a downstream reader closing
during a large write. A native profile of the remaining gap is still open.

Restore the exact overlay and samples with
`python3 scripts/benchmark_catalog.py restore retained-reads cli-vectored-write-debian PATH`.

The same checked finite read on the Debian VM also ran five paired
trials at three stdout pipe sizes. The runner set the size on its own
temporary pipe. Plasmite used its normal CLI output path.

| Stdout pipe | 1.3.0 drain | 2.0 drain |
| --- | ---: | ---: |
| 64 KiB | 118.2 ms (112.8–119.2) | 152.0 ms (148.4–155.3) |
| 128 KiB | 132.5 ms (126.3–135.0) | 140.1 ms (134.3–146.5) |
| 1 MiB | 123.0 ms (113.2–125.0) | 130.8 ms (126.5–132.7) |

The 1 MiB pipe lowered the 2.0 median by 14% versus the 64 KiB pipe.
It left a 6% gap to 1.3.0 at that same size. The trial varied the
receiver's pipe capacity, so it leaves the remaining CPU and syscall
costs open. Restore the wrapper, exact artifact hashes, and samples
with `python3 scripts/benchmark_catalog.py restore retained-reads cli-pipe-size-debian PATH`.

Three separate resource probes per build checked the same 4,096
records. The 2.0 CLI used about 40 ms of CPU versus 90 ms on 1.3.
The write count fell from 4,096 individual records to 128 groups. The 2.0 CLI
recorded 13,065 minor page faults and 4,151 voluntary context switches
at the median, compared with 1,371 and 2,393 on 1.3. Reads incurred
zero major page faults. Together with the pipe-size result, these
measurements put the remaining wall-time gap in a path that uses less
CLI CPU and yields more often while writing to the reader's pipe.

Five paired trials per memory advice option used the same file mapping.
The 2.0 median was 157.0 ms with normal advice, 154.8 ms with
sequential advice, and 151.4 ms with read-ahead advice. The observed
ranges overlap, so these trials give no basis for changing mapping
behavior. The guest denies unprivileged `perf` events and exposes
software events only. A software stack profile still needs administrator
access. The archive contains the resource and syscall probes and the
checked read-ahead trials.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads cli-read-diagnostics-debian PATH
```

## Gzip probe for finite HTTPS catch-up

A disposable build enabled gzip on successful finite fetches. The Debian
ARM64 guest ran the server and an encrypted TCP proxy in a scope limited
to 25% of one CPU and 512 MiB of memory. Four alternating rounds compared
identity and gzip on loopback, then through a proxy set to 2 MB/s and
15 ms of one-way delay. Each read checked the sequence and content of all
512 records, and every run produced the same decoded SHA-256. The
repeated 16 KiB log lines compress well.

| Link | Encoding | First record, median | Drain time, median | Bytes from server, median |
| --- | --- | ---: | ---: | ---: |
| Loopback | Identity | 2.2 ms | 152 ms | 8,823,881 |
| Loopback | Gzip | 50.0 ms | 146 ms | 40,515 |
| Shaped | Identity | 92.6 ms | 4,480 ms | 8,823,728 |
| Shaped | Gzip | 93.0 ms | 118 ms | 40,504 |

Gzip cut drain time on the shaped link. The loopback drain ranges
overlapped, and gzip delayed the first record in each loopback trial.
Coarse process CPU samples overlapped from 10 to 20 ms. Plasmite 2.0
keeps identity encoding. Making compression a default would also require
the native clients to decode it through finite continuations.

Restore the route overlay, runner and samples with
`python3 scripts/benchmark_catalog.py restore retained-reads https-gzip-probe-debian PATH`.

Plaintext 2.0 reached the first record of a timestamp-based CLI read in
5.0 ms on the Mac and 1.6 ms in the Debian VM. Binary 1.3.0 took 36.9 ms
and 27.3 ms in the same tests. Rust and Python also drained a saved
sequence faster, and all three 2.0 paths received the next live message
in about 0.3 ms after catching up.

## Catch up on 2,048 retained records

The figures show median milliseconds over five trials per build and host.
Each cell shows Binary 1.3.0 → Plaintext 2.0.

| Operation | Mac first record | Mac full history | Debian first record | Debian full history |
| --- | ---: | ---: | ---: | ---: |
| CLI fetch from time | 36.9 → 5.0 | 100.3 → 79.6 | 27.3 → 1.6 | 88.2 → 82.3 |
| Python fetch from sequence | 3.58 → 2.14 | 99.0 → 25.9 | 2.65 → 1.59 | 84.8 → 24.3 |
| Rust fetch from sequence | 3.19 → 0.19 | 33.2 → 23.8 | 2.24 → 0.12 | 28.6 → 21.6 |
| CLI follow with lookback | 6.80 → 3.06 | 70.9 → 70.3 | 2.91 → 0.56 | 60.8 → 62.8 |

CLI follow drained about as quickly as before and delivered its first record
sooner. After all retained messages arrived, the test published one more live
record. CLI handoff fell from 1.53 to 0.28 ms on the Mac and from 1.31 to
0.30 ms in the Debian VM. For 2.0, the Python and Rust handoffs ranged
from 0.23 to 0.27 ms on those two hosts.

A sequence number still gives the quickest starting point when a caller has
one saved. In the same 2.0 Rust trials, a timestamp took another 1.4 ms on
the Mac and 0.6 ms on the Debian VM to reach the first record.

## Writes during a large time scan

On the Apple silicon Mac, a time start searched 1.6 million records in a
512 MiB plaintext pool. Only the last seeded record met the time condition.
A second thread fed a small JSON record about once a millisecond while
the scan ran. Both builds used the same file and checked the first result.
Each lane ran 15 timed trials, alternating which lane went first.

| Search | Median scan and first read | Writes issued during each scan | Longest write per trial |
| --- | ---: | ---: | ---: |
| One read lock | 106.96 ms | 1 | 102.70–109.22 ms |
| Release every 1,024 record headers | 112.04 ms | 78–87 | 0.15–2.25 ms |

The write times measure the full append, including time waiting for the lock.
They describe this workload on the Mac. The scan still reads each preceding
header, so reaching a match takes about the same time. A writer can acquire
the lock between chunks.

The catalog's `retained-reads/time-scan-writer-mac` dataset contains the
matched samples, build hashes, and Rust workload.

## What the benchmark measures

Both builds start with 4,096 records carrying 16 KiB of UTF-8 log text each.
The harness reads the last 128 or 2,048 records, comparing both the exact
starting sequence and every complete payload. It checks that a finite read
ends at the last retained record and that a following reader receives exactly
the next live message. The timed binding reads include opening the pool and
the reader and exclude interpreter or worker startup. CLI timings include
starting the process and checking each returned JSON line. The live timing
starts when the harness writes to the separate publisher after history drains.

The 1.3.0 CLI uses `follow --no-follow --since TIME` for a finite time
selection. The harness records that release's unavailable finite CLI sequence
and Python and Rust time calls as unsupported. For the legacy binding lookback,
it uses the saved sequence for the start of the same retained window.
Each host ran 150 measured trials. The Mac used CPython 3.12.14 on native
ARM64 and APFS. Debian used CPython 3.11.18 on a four-vCPU ARM64 VMware
guest with ext4. Compare versions within each host.

A separate Mac corruption check changed one byte of the first requested
plaintext record. Sequence fetch, timestamp fetch, and follow with lookback
all reported `Corrupt` before emitting a record. The archive includes the
corruption fixture and the checked samples. The [benchmark catalog](catalog.json) also records the earlier comparisons
of JSON parser and output paths.

## Plaintext read changes on Debian

Seven matched pairs compared plaintext revisions `05a6bf74` and
`4305ac28` on the same Debian ARM64 VM. The CLI read the same stored pool
through both builds. Each run checked the exact output bytes, and the
initial check verified the selected sequences and tag matches. The sparse
trials scanned 65,536 records. The unfiltered trial checked the complete
data of all 2,400 records.

| CLI workflow | Before | After |
| --- | ---: | ---: |
| Small records, 1% tag match | 24.7 ms | 19.3 ms |
| Small records, 0.1% tag match | 20.5 ms | 14.8 ms |
| 2.4 KiB prompts, 1% tag match | 80.1 ms | 68.2 ms |
| 2.4 KiB prompts, 0.1% tag match | 75.5 ms | 64.2 ms |
| Unfiltered 16 KiB history | 51.3 ms | 50.2 ms |

Sparse reads finished about 15–28% sooner. Unfiltered CLI history took
about the same time. The candidate also rejected a corrupt body and a
body with valid checksums and an invalid Base64 byte value. In both
cases, ordinary reads and reads with an unmatched tag returned an
error before emitting a message. [Mac sparse scans](pool-formats/README.md#sparse-tag-reads)
and the [Debian binding comparisons](#native-rust-python-and-c-on-debian)
cover the remaining paths.

## Read stored JSON through language bindings

Python and Node catch up on structured 1 KiB messages faster when they can parse the JSON the pool already holds. Normal feed-and-read handoffs also speed up. Tiny messages and payloads that consist mainly of one large string use the existing decoder.

### Matched local results

The table shows median messages per second across three paired runs on macOS 27.2.1 ARM64 with native Python 3.12.14 and Node 24.21.0. Each run checked 2,400 messages. Both sides used optimized Rust and Node builds and a native Python wheel. The comparison starts from plaintext integration revision `a3a3ea6` and applies the read change in `95882f6`. It does not compare Plasmite releases or measure a network transport.

| Workload | Python before → after | Node before → after |
| --- | ---: | ---: |
| Catch up and decode 1 KiB structured objects | 122,000 → 170,000 | 31,200 → 49,600 |
| Feed a native 1 KiB object, then read and decode it | 51,000 → 59,200 | 15,900 → 18,900 |
| Feed 1 KiB of ready JSON bytes, then read and decode it | 59,300 → 69,500 | 19,500 → 25,800 |
| Catch up and decode 16 KiB text-heavy messages | 100,000 → 100,000 | 25,000 → 25,600 |
| Catch up and decode small messages | 460,000 → 451,000 | 63,600 → 62,800 |

The structured fixture has a short string and 30 nested objects. The text fixture holds an agent-sized string and one small nested field. Feed lanes start a follow before each run and check the sequence and data after each write. Catch-up lanes seed the pool before timing. JSON output lanes format the envelope and check its data bytes. The small binary-pool control and the 16 KiB handoff lanes stayed within the spread across repeat runs.

Parsing every stored JSON payload reduced 16 KiB catch-up throughput by about 53% in Python and 10% in Node. A runtime that needs just one large string can copy it from Plasmite’s checked fields without scanning the JSON text a second time. The accepted implementation chooses the runtime parser for data with at least 32 checked nodes and at most 32 encoded bytes per node. The existing validation already knows the extent of the node tree.

The conformance fixture used the same stored messages for both builds. Python and Node emitted the same complete JSON bytes, including sequence, timestamp and metadata. Both preserved negative zero, signed 64-bit integers, escaped Unicode, a property called `__proto__` and the distinction between binary bytes and an ordinary Base64 string.

### Rust and Go

The Rust candidate gave the application the checked plaintext snapshot.
The previous path translated each record to Lite3, copied those bytes
and validated the result. Both checked the frame and its typed byte
fields before returning the message. The candidate still offered Lite3
export.

The Go candidate made one native call for the checked message's offsets
and text, then kept one copy of the record in the Go heap. Both languages keep their typed decoders, which preserve signed
integers and native bytes. Rust can also borrow decoded strings directly
from the checked snapshot.

| Checked local workflow | Small (40 B) | Structured (790 B) | Text (17.2 KiB) |
| --- | ---: | ---: | ---: |
| Rust typed catch-up | 608k → 965k | 197k → 505k | 73k → 123k |
| Rust JSON export catch-up | 521k → 776k | 131k → 441k | 56k → 114k |
| Rust typed handoff | 183k → 209k | 86k → 121k | 35k → 45k |
| Go typed catch-up | 551k → 577k | 267k → 279k | 68k → 69k |
| Go typed handoff | 158k → 164k | 90k → 92k | 33k → 34k |

The table shows median messages per second on the same Mac. Each of nine
Rust pairs and eleven Go pairs read 2,400 messages through the public
bindings. All lanes checked the complete sequence. Rust's JSON lanes also
compared the exact data bytes. The typed lanes checked selected fields
including the maximum signed 64-bit integer, and Rust also ran full-data
decoding and equality checks. Separate integration coverage checks retained
and live reads with escaped borrowed text, native bytes, negative zero,
and CRC failure. Go's clearest gain came on small messages, which crossed
the binding more frequently. The large Go changes stayed within the spread
across runs. C already uses the same checked snapshot to export JSON without
reserializing the stored data. The Rust and Go measurements add no C-only path.

### Native Rust, Python and C on Debian

Seven paired runs compared plaintext revisions `05a6bf74` and
`4305ac28` on the Debian ARM64 VM. The figures show median messages per
second. Each run checked the sequence and the complete data of 2,400
messages. Rust used its public typed decoder, Python used its
native extension, and C exported checked JSON and compared the data bytes.
The 16 KiB fixture used a large string with line breaks and a signed
64-bit integer.

| Checked local workflow | Before | After |
| --- | ---: | ---: |
| Rust 16 KiB catch-up | 77,200 | 143,300 |
| Rust 16 KiB feed and read | 37,800 | 50,500 |
| Python 16 KiB catch-up | 74,900 | 78,600 |
| Python 16 KiB feed and read | 33,700 | 34,900 |
| C small catch-up | 937,000 | 965,000 |
| C small feed and read | 374,000 | 379,000 |
| C structured catch-up | 563,000 | 581,000 |
| C structured feed and read | 186,000 | 187,000 |
| C 16 KiB catch-up | 128,000 | 140,000 |
| C 16 KiB feed and read | 47,500 | 50,200 |

Rust gained the most. Python and C stayed within 9% of their earlier
rates. C already exports the checked stored JSON through its public
message API, so its caller needs no extra parser or new API. These
measurements compare the integrated changes across the two revisions.
The [CLI scan results](#plaintext-read-changes-on-debian)
shows the CLI scan and corruption checks from the same run.

### Reproduce the binding comparisons

Restore the two-language driver and raw samples from the [benchmark catalog](catalog.json). Prepare two worktrees with an optimized staged SDK, the release Node add-on and the installed native Python wheel inside `.venv`. Place the SDK CLI at `sdk/bin/plasmite` and the prepared Node package at `bindings/node`. Run `bash run.sh BASE CANDIDATE` with Node 24. The archived `accepted.jsonl` holds the shape-gated runs, and `ungated.jsonl` holds the initial experiment that parsed eligible objects of every shape.

Restore the Rust and Go drivers, hashes and paired results with
`python3 scripts/benchmark_catalog.py restore plaintext-stored-json rust-go-mac /tmp/stored-json-rust-go`.
The archive describes how to apply each timed change to the baseline.

Restore the Debian sources, toolchain record, and samples with
`python3 scripts/benchmark_catalog.py restore plaintext-stored-json debian-read-spike /tmp/debian-plaintext-reads`.

## Follow 10,000 retained log records

All three builds checked 10,000 complete 16 KiB log records in under
350 ms in each Mac trial. Both 2.0 builds took about 30 ms longer to
drain the history than 1.3.0 and delivered the next live record sooner.

| Build | First record | All 10,000 | Next live record |
| --- | ---: | ---: | ---: |
| Binary 1.3.0 | 4.0 ms | 309 ms | 1.45 ms |
| Binary 2.0 | 3.2 ms | 332 ms | 0.28 ms |
| Plaintext 2.0 | 3.3 ms | 341 ms | 0.31 ms |

Cells show medians from three diagnostic trials on the Mac while other
workloads ran. The first-record and drain times include CLI startup.
The last column starts after the reader has checked the retained history.
The same CLI pipe stays open for the live record. The archive records the
three exact builds and every trial.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads mac-log-catch-up /tmp/log-catch-up
```

The same checked follow over authenticated loopback HTTPS drained the retained
log in median times of 477 ms on Binary 1.3.0, 318 ms on Binary 2.0, and
334 ms on Plaintext 2.0. After the retained log, the median time for the
next live record fell from 59 ms on 1.3.0 to under 1 ms on both 2.0 builds.
All nine trials verified every retained record and the live record that
followed. These runs overlapped other host activity.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads mac-https-log-catch-up /tmp/log-catch-up-https
```

### The same HTTPS workload on Debian

On the Debian ARM64 VM, both current 2.0 builds took about 750 ms to
drain the log, versus 351 ms on 1.3.0. The same 2.0 builds drained the
log sooner than 1.3.0 on the Mac. Use the Debian result when judging the
2.0 throughput floor for long HTTPS catch-up. Once the log drained,
both 2.0 readers received the new live record in under 1 ms, versus
44 ms on 1.3.0.

| Build | Debian HTTPS history drain | Next live record |
| --- | ---: | ---: |
| Binary 1.3.0 `04db8c01` | 351 ms (339–409 ms) | 44.4 ms |
| Binary 2.0 `cbbb020b` | 749 ms (749–749 ms) | 0.71 ms |
| Plaintext 2.0 `5a2f3337` | 750 ms (745–765 ms) | 0.67 ms |

The Debian runner checked all 90,000 retained records and the next live
record in each of nine trials. Cells show medians, with the observed
history drain range. These are short, authenticated loopback trials on
a four-vCPU guest with tmpfs. Earlier Debian snapshots showed the same
HTTPS pattern and also took longer than 1.3.0 on local log catch-up.
The later comparison repeated HTTPS with builds matching the Mac test.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads debian-log-catch-up /tmp/debian-catch-up
python3 scripts/benchmark_catalog.py restore retained-reads debian-current-https-log-catch-up /tmp/debian-current-catch-up
```

### HTTPS catch-up after batching and read-ahead

The November 30 retest checked 10,000 retained 16 KiB messages and the
next live message in each trial. All builds used authenticated loopback
HTTPS. The runner alternated builds over five rounds per host. Times
are medians in milliseconds, with the observed history drain range.

| Build | Mac history | Debian ARM64 VM history | Mac next live | Debian next live |
| --- | ---: | ---: | ---: | ---: |
| Binary 1.3.0 | 988 (920–1,079) | 440 (381–451) | 65.33 | 3.55 |
| Plaintext before the HTTPS changes | 664 (646–682) | 886 (878–894) | 0.92 | 0.72 |
| Send one group per server worker turn | 592 (579–648) | 619 (322–638) | 0.95 | 0.70 |
| Also read JSON lines directly in the CLI | 609 (602–614) | 447 (443–453) | 0.90 | 0.68 |
| Also let the client read one HTTP chunk ahead | 604 (599–606) | 331 (311–351) | 0.96 | 0.73 |

The server groups available records without waiting for a batch to fill.
The CLI checks the JSON envelope and passes through the stored line.
The HTTPS client starts reading the next chunk while it decodes the
current one. Together, the changes cut Debian drain time by 63% against
the 2.0 control and by 25% against the 1.3.0 build in these trials.
The earlier tests above used different builds. This retest covers this
one workload on two hosts.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads https-read-ahead-mac-debian /tmp/https-read-ahead
```

### Current Mac and Debian release builds

Each row reflects five paired trials of the 10,000-record workload.
The reader checked each 16 KiB record and the next live record. These
are the unconstrained APFS and ext4 runs. Times show trial medians
and ranges.

| Host and transport | 1.3.0 history drain | 2.0 history drain | Next live, 1.3 → 2.0 |
| --- | ---: | ---: | ---: |
| Mac, local | 321.5 ms (319.8–327.1) | 361.0 ms (353.8–367.9) | 1.51 → 3.43 ms |
| Mac, HTTPS | 595.1 ms (592.5–770.8) | 402.8 ms (399.3–404.0) | 58.38 → 3.87 ms |
| Debian ARM64 VM, local | 294.1 ms (288.8–313.2) | 331.5 ms (323.4–340.7) | 1.39 → 2.58 ms |
| Debian ARM64 VM, HTTPS | 407.0 ms (384.0–483.0) | 343.0 ms (331.8–351.1) | 40.93 → 3.31 ms |

All four rows met two seconds. Local median drain increased by about
12% on the Mac and 13% on Debian. Over HTTPS, it fell by 32% and 16%.
The baseline used `04db8c01`. The candidate used `960ee2ff` on Mac
and `e1a4f78f` on Debian.

Warm CLI starts timed `plasmite --version` separately from opening
a pool or connection. Each figure is a median of nine starts.

| Host | Warm process startup, 1.3 → 2.0 |
| --- | ---: |
| Apple M5 Pro | 3.35 → 2.71 ms |
| Debian ARM64 VM | 0.35 → 0.36 ms |
| Limited Debian ARM64 VM | 0.89 → 1.07 ms |
| Native Windows ARM64 VM | 12.20 → 11.43 ms |

The release scenario matrix also has the checked traces, exact builds,
and startup samples.

```sh
python3 scripts/benchmark_catalog.py restore release-2.0-decision release-scenario-matrix /tmp/release-history
```

### Debian ARM64 with limited CPU and memory

The Debian guest ran both CLIs, the Python verifier, and the HTTPS
servers in one group capped at a quarter of one CPU and 512 MiB.
The pools used ext4. Each trial checked 10,000 retained 16 KiB logs
and the next live record. The same pipe stayed open throughout.

| Build and transport | First checked record | Drain history | Next live record |
| --- | ---: | ---: | ---: |
| 1.3.0 `04db8c01`, local | 2.18 ms (0.98–2.73) | 8.09 s (7.68–9.00) | 1.39 ms (1.17–1.53) |
| 2.0 `e1a4f78f`, local | 2.75 ms (1.68–69.17) | 6.32 s (5.81–6.48) | 3.36 ms (2.90–82.94) |
| 1.3.0 `04db8c01`, HTTPS | 49.16 ms (45.13–51.01) | 56.49 s (42.02–74.55) | 1,202 ms (44–4,853) |
| 2.0 `e1a4f78f`, HTTPS | 7.00 ms (3.24–82.53) | 10.50 s (9.09–11.10) | 6.69 ms (5.13–87.68) |

The table gives medians and ranges from five paired trials per
transport. 2.0 cut median drain by 22% locally and 81% over HTTPS.
Both builds exceeded two seconds with the verifier sharing the
limited CPU. The first record and drain include CLI startup.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads limited-debian-log-catch-up /tmp/debian-limited-catch-up
```

### Windows x64 under emulation

The Windows ARM64 guest verified the same 10,000 records and the
next live record in six local and HTTPS trials. It ran x64 executables
from the earlier snapshots `04db8c01`, `0038ae21`, and `8e72329c`.
Local drain took 2.02 s on 1.3 and 1.09–1.13 s on those 2.0 builds.
Over HTTPS it took 3.58 s on 1.3 and 5.58–6.06 s on 2.0. Once the
HTTPS reader caught up, the next live record took 51 ms on 1.3 and
4 ms on both 2.0 builds. Each build ran once per transport, so the
times describe those particular emulated runs.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads windows-log-catch-up /tmp/windows-catch-up
```

### Windows ARM64 native

Five paired local trials on the Windows 11 ARM64 VM verified 10,000
retained 16 KiB logs and the next live record in each trial. Both CLIs
and the runner were native ARM64. The 2.0 build met the two-second
drain target. Its median drain took 311 ms longer than 1.3.0.

| Native build and transport | First checked record | Drain history | Next live record |
| --- | ---: | ---: | ---: |
| 1.3.0 `04db8c01`, local | 14.6 ms (13.7–22.9) | 765 ms (752–897) | 1.18 ms (1.16–1.88) |
| 2.0 `55158db1`, local | 17.5 ms (14.1–20.3) | 1,076 ms (877–1,125) | 13.13 ms (12.24–19.18) |
| 2.0 `55158db1`, HTTPS `localhost` | 4,156 ms (4,124–4,194) | 5,290 ms (5,274–5,519) | 15.40 ms (11.42–17.36) |
| 2.0 `55158db1`, HTTPS `127.0.0.1` | 24.94 ms (23.07–38.55) | 1,111 ms (1,042–1,140) | 13.19 ms (10.64–20.11) |

Times are medians with the range across the five trials. The first
record and drain include CLI startup. The next live record measures
the same open follow after the reader finishes checking the history.
These runs used NTFS in VMware Fusion.

On `localhost`, the 1.3.0 follower ended early. A second attempt with a
longer follow timeout reached the test harness deadline. The 1.3.0
follower also ended early on `127.0.0.1`, so there is no matched HTTPS
comparison. Both sets of five 2.0 trials verified all 10,000 records
and the next live record. The numeric address met the two-second target.

In three 2.0 trials per address, reading just 128 records from the same
history took a median 4.16 seconds to reach the first record on
`localhost` and 25 ms on `127.0.0.1`. The difference appears before the
first record arrives. The cause remains open.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads native-windows-log-catch-up /tmp/windows-arm64-catch-up
python3 scripts/benchmark_catalog.py restore retained-reads native-windows-ipv4-log-catch-up /tmp/windows-arm64-ipv4
```

## Replay after tracing connection and CPU costs

The Windows ARM64 VM resolved `localhost` to `::1` before `127.0.0.1`.
With the HTTPS server bound to IPv4, Windows took 2.01–2.05 seconds to
refuse each IPv6 attempt. The IPv4 connections took 0.5–12.2 ms. The old
CLI paid the fallback cost for both the pool-info request and the read.
Build `5f32df0e` opens the pool with the read itself and lets the IPv4
connection race a stalled IPv6 attempt after 300 ms. It still verifies
the certificate and looks up the key for the original origin.

Five interleaved Windows trials per build checked all 10,000 retained
records and the next live record over HTTPS via `localhost`.

| Build | First checked record | Drain history | Next record with concurrently started publisher |
| --- | ---: | ---: | ---: |
| `55158db1` | 4,133 ms (4,103–4,163) | 5,330 ms (5,279–5,443) | 16.7 ms (12.6–21.9) |
| `5f32df0e` | 357 ms (348–365) | 1,541 ms (1,441–1,615) | 545 ms (486–654) |

In a separate five-trial set, the publisher got a receipt before the
reader opened. The publisher's first receipt took about 2.1 seconds in
both builds. Once connected, the next live record arrived in a median
16.7 ms (6.6–20.6) before and 14.5 ms (7.9–20.4) after. The shorter
replay exposed the publisher's still-pending connection in the original
run. The publisher continues to use the synchronous connection path.

On Debian, a timed CLI follow used one write per record even when it had
a full history to replay. An eight-record batch reduced CLI CPU in the
unconstrained size sweep from 110 to 90 ms at the median. The receiver
drained in 291 ms versus 303 ms, with overlapping ranges. Batching 32
records took 368 ms versus 331 ms in a separate unconstrained run. On
macOS, a 32-record batch increased the median from 376 to 402 ms, and
vectored writes brought it only to 397 ms. The product uses eight-record
batches for timed and resumed replay on Linux and keeps the original
macOS and Windows paths.

Five unconstrained Debian trials of the final `094a6389` build drained
in a median 334 ms (330–361), compared with 332 ms (325–366) for the
previous 2.0 build and 306 ms (299–317) for 1.3.0. The final 2.0 CLI
used 90 ms of CPU at the median, down from 120 ms in the previous build.
The verifier used about 333 ms of CPU in both 2.0 builds. The CLI and
verifier run in parallel when the CPU cap is absent.

With the CPU cap and the standard verifier, the unpinned final-build
trials ranged from 1.70 to 5.39 seconds, versus 1.99 to 6.31 seconds for
the previous 2.0 build. A separate five-round run pinned both builds to
guest CPU 2. The final build drained in a median 4.29 seconds (4.00–4.48)
versus 4.39 seconds (1.62–5.20). CLI CPU fell from 290 to 220 ms at the
median. The wall-time ranges overlap and the median still exceeds the
two-second target.

Under the Debian quarter-core cap, the standard verifier used about
1.06 seconds of CPU in the single-record control. That alone requires
more than four seconds of wall time at the configured CPU quota. A
diagnostic verifier compared every encoded log byte and still parsed
and checked the sequence, tags and remaining fields. With that verifier,
the experimental 32-record build drained locally in a median 1.89
seconds (1.88–4.69) and over HTTPS in 4.78 seconds (3.60–10.70). The
diagnostic helps isolate the verifier cost. The standard workload still
defines the release target.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads replay-connection-and-cpu-costs /tmp/replay-follow-up
```

## Constrained Debian HTTPS with separate verifier CPU

The Debian ARM64 Fusion guest ran the HTTPS server and CLI reader on
guest CPU 2 with a shared quarter-core quota and a 512 MiB memory cap.
Every trial checked 10,000 retained 16 KiB logs and the next live record.
The profiler sampled per-process CPU from `/proc` and the verifier's
process clock. A second set ran the same full JSON verifier on guest
CPU 3 in an uncapped user scope. It read directly from the same CLI pipe
and exited before the harness published and checked the next live record.

Five alternating trials per build compared `094a6389` with `8a31038`.
The client now reads from the existing HTTP chunk buffer. The server
appends line endings to its response buffer without growing a temporary
buffer for each record. The changes keep the same stream validation,
read-ahead bound and response format.

| Verifier scope and build | Drain median (range) | Server CPU | CLI CPU | Verifier CPU |
| --- | ---: | ---: | ---: | ---: |
| Shared quota, `094a6389` | 5.59 s (5.58–6.11) | 300 ms | 400 ms | 682 ms |
| Shared quota, `8a31038` | 5.19 s (4.81–5.91) | 280 ms | 370 ms | 631 ms |
| Separate CPU, `094a6389` | 1.50 s (1.40–2.93) | 140 ms | 220 ms | 379 ms |
| Separate CPU, `8a31038` | 1.48 s (1.37–1.62) | 130 ms | 220 ms | 374 ms |

The shared-quota verifier alone used about as much CPU as the server
and reader combined. Running it separately changed scheduling as well
as CPU use. The wall times describe those two setups, so subtracting
them would not isolate Plasmite's runtime. In the separate-CPU setup
every reduced-copy trial met two seconds. The shared-quota scenario
still missed the target in every trial. With the verifier separate,
the next live record took 3.05 ms before and 2.96 ms after at the median.

A follow-up tried caching the Unix file identity used during hosted
reads (`2c58f61`). In five fresh paired rounds, the shared-quota drain
was 5.92 seconds (5.30–6.40) versus 5.70 (4.40–6.80) for `094a6389`.
With the verifier separate, it was 1.52 seconds (1.41–2.82) versus 1.50
(1.39–2.73). Both builds exceeded two seconds on the first separate-CPU
round. The follow-up gave no basis for keeping the Unix-specific change.
The source retains the reduced-copy comparison's product code.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads constrained-debian-https-cpu /tmp/constrained-debian-https
```

### Matched 1.3 comparison with a separate verifier

Five rounds compared `04db8c01` with `93e9eee` on the same ARM64 Debian
Fusion guest. The Plasmite processes shared a quarter-core quota and
512 MiB on guest CPU 2. The verifier ran on guest CPU 3 and checked all
10,000 retained 16 KiB records and the next live record in each trial.

| Transport | 1.3 median (range) | 2.0 median (range) |
| --- | ---: | ---: |
| Local | 1.10 s (1.09–1.81) | 0.48 s (0.45–0.51) |
| HTTPS | 4.96 s (4.55–20.02) | 1.41 s (1.40–1.48) |

All five 2.0 trials met two seconds on each transport. The local next
live record took 2.63 ms on 2.0 versus 0.74 ms on 1.3 at the median.
For HTTPS it took 2.94 ms versus 5.57 ms. Restore the evidence with
`python3 scripts/benchmark_catalog.py restore retained-reads debian-matched-verifier PATH`.

### Final candidate on constrained Debian

Five alternating HTTPS trials on `beda14c4` used the same split.
The server and CLI shared a quarter of guest CPU 2 and 512 MiB. The full
verifier ran on CPU 3. Each trial checked 10,000 retained 16 KiB records
and the next live record.

| Build | Drain wall time, median (range) | Server CPU | CLI CPU | Plasmite CPU, combined | Verifier CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1.3.0 | 16.48 s (15.67–22.08) | 3,440 ms | 640 ms | 4,080 ms | 808 ms |
| `beda14c4` | 1.57 s (1.41–2.03) | 150 ms | 240 ms | 390 ms | 402 ms |

Four candidate trials met two seconds. Its next live record arrived in
0.83 ms at the median. The candidate's combined CPU time alone takes
about 1.56 seconds at the quarter-core quota. The verifier's separate CPU
time shows why a shared-quota test can run much longer. The earlier
matched 1.3 HTTPS median was 4.96 s. The latest run spent most of the
1.3 CPU time in its server. Use the observed ranges when comparing these
sessions.

The supplemental exact-candidate runs checked another 120,000 retained
records and 12 live messages with the full verifier on a separate CPU.
On capped Debian, local drain was 1.38 → 0.46 s. Uncapped local was
368 → 407 ms and HTTPS was 454 → 460 ms. Every sample in these three
cases met two seconds.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads debian-https-beda14c4 OUTPUT
python3 scripts/benchmark_catalog.py restore retained-reads debian-replay-recheck-beda14c4 OUTPUT
```

## Current-source cutover recheck

Five rounds checked 10,000 retained records and the next live record per
build and case. Mac and Windows used `5bfcc4ce`. Debian used `8a31038`,
which has identical product source and Cargo inputs. The comparison used
1.3.0 `04db8c01`. Times are drain medians and observed ranges in milliseconds.

| Host and transport | 1.3.0 | Current 2.0 source |
| --- | ---: | ---: |
| Mac ARM64, local | 347 (343–366) | 354 (348–388) |
| Mac ARM64, HTTPS | 537 (513–574) | 363 (359–372) |
| Debian ARM64 VM, local | 312 (303–325) | 321 (315–329) |
| Debian ARM64 VM, HTTPS | 524 (467–541) | 412 (321–442) |
| Limited Debian ARM64 VM, local, shared verifier | 2,495 (2,386–2,512) | 1,893 (1,800–2,287) |
| Native Windows ARM64 VM, local | 849 (830–922) | 1,064 (977–1,243) |
| Native Windows ARM64 VM, HTTPS `localhost` | Comparison open | 1,512 (1,487–1,714) |

On limited Debian, four of five latest local 2.0 runs met two seconds.
The earlier run's verifier alone used about
4.24 seconds of quota time. See the separate HTTPS profiling run for the
same product source and both verifier placements. The Windows HTTPS
trials use the concurrently started publisher. Its startup overlaps the
read and affects the next live measurement. The warm-publisher check above
reports steady-state delivery.

```sh
python3 scripts/benchmark_catalog.py restore release-2.0-decision cutover-recheck /tmp/plasmite-cutover-recheck
```

## Reproduce

The archive records the executable and native library hashes for released
Binary 1.3.0 source `04db8c0` and the Plaintext 2.0 preview `bc3d78ac`.
It includes the exact harness and build instructions.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads mac /tmp/retained-mac
python3 scripts/benchmark_catalog.py restore retained-reads debian-arm64 /tmp/retained-debian
```
