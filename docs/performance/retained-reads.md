# Reading retained history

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
and the [Debian binding comparisons](results/plaintext-stored-json.md#native-rust-python-and-c-on-debian)
cover the remaining paths.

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

## Reproduce

The archive records the executable and native library hashes for released
Binary 1.3.0 source `04db8c0` and the Plaintext 2.0 preview `bc3d78ac`.
It includes the exact harness and build instructions.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads mac /tmp/retained-mac
python3 scripts/benchmark_catalog.py restore retained-reads debian-arm64 /tmp/retained-debian
```
