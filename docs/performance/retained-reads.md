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

## Reproduce

The archive records the executable and native library hashes for released
Binary 1.3.0 source `04db8c0` and the Plaintext 2.0 preview `bc3d78ac`.
It includes the exact harness and build instructions.

```sh
python3 scripts/benchmark_catalog.py restore retained-reads mac /tmp/retained-mac
python3 scripts/benchmark_catalog.py restore retained-reads debian-arm64 /tmp/retained-debian
```
