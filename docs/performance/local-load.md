# Local live load

On this Mac, all three builds delivered every small JSON message to all four
readers at 50,000 offered writes per second with four writers. The 2.0 builds
reduced the 99th-percentile delay to the last verified receipt from more than
80 ms to about 5 ms or less. At 150,000 offered writes per second, the queues,
delays and retention gaps differed markedly by build.

| Build at 50,000 writes/s | Expected deliveries per trial | Verified per trial | P99 from due time to last reader |
| --- | ---: | ---: | ---: |
| Binary 1.3.0 | 200,000 | 200,000 | 81.5–88.9 ms |
| Binary 2.0 | 200,000 | 200,000 | 3.4–4.0 ms |
| Plaintext 2.0 | 200,000 | 200,000 | 4.8–4.9 ms |

Each trial starts separate Rust writer and reader processes on one host.
The pilot crosses one and four writers with one and four readers, at 1,000,
10,000, 50,000 and 150,000 offered writes per second. Each trial offers one
second of work to a 64 MiB pool with fast durability, then drains. Two trials
per combination give 96 trials across three release builds. Use the raw
trial summaries to compare other topologies and rates. These are short
trials on an Apple M5 Pro with macOS ARM64 and a temporary directory on
APFS. They do not establish sustained capacity on other hosts.

## What failed above the tested limit

At 150,000 offered writes per second with four writers and four readers,
1.3.0 rejected 98,936–102,230 scheduled writes at the driver queue.
Plaintext 2.0 rejected 66,560–95,230. Both versions delivered every retained,
committed message in these trials. Binary 2.0 accepted more writes and
reported retention-gap errors in three of four four-writer trials across
the one- and four-reader topologies. A retention gap means a reader fell
behind an overwrite, so p99 alone would hide missing messages. The driver
timings distinguish scheduler enqueue lag, writer backlog, and reader
delivery. They do not isolate the underlying lock or wakeup cost.

## Separate the writers across pools

With a single busy pool, the active path fell behind at 150,000 offered
writes per second. Splitting the same write rate over four independent
pools, each with its own reader, allowed both 2.0 builds to verify every
message. The worst active-pool p99 stayed below 2 ms across both splits.
The 1.3 split still rejected around 57,000–59,000 scheduled writes. The
layout changes both shared-pool contention and parallel reader work, so
this comparison cannot allocate costs between the writer lock and the reader.

| Build | Verified messages/s, one active pool | Verified messages/s, four active pools | Quiet-only p99 | Quiet p99 beside one busy pool |
| --- | ---: | ---: | ---: | ---: |
| Binary 1.3.0 | 59–63k | 85–87k | 56.8–58.9 ms | 53.1–60.0 ms |
| Binary 2.0 | 16–24k | ~150k | 5.1–5.3 ms | 5.1 ms |
| Plaintext 2.0 | 108–123k | ~150k | 5.2 ms | 5.1–5.2 ms |

Both loaded layouts include a quiet neighbor. Quiet-pool p99 includes
timer lateness. Most of the 2.0 quiet delay came from enqueue timing in
the load generator. Every quiet reader verified its 25 messages in
every trial. The Debian repeat below checks the same load with CPU and
lock samples.

## Debian ARM64

A four-vCPU Debian 13 guest on the same Mac repeated the 48-trial matrix
with the same source revisions and driver. Debian used tmpfs for its
pools. It tested each combination once and repeated the 50,000/s
four-writer/four-reader row twice after one generator stall. That stall
made Binary 2.0 queue writes 87 ms late at p99 and reject 640 arrivals.
Both retries accepted and delivered every write. The archive keeps the
original trial and uses the retries for the load curve.

All three formats delivered every message through 50,000 offered
writes/s in each Debian topology after the retry. At 150,000 offered
writes/s, both 2.0 builds kept up with one writer and one reader. The
1.3 writer rejected about 18,000 arrivals with only one writer and one
reader. Write starts lagged their due times by 8.8 ms at p99 while
generator p99 stayed below 1 µs. That puts the first 1.3 limit in the
write path even without another writer. Quiet 1.3 readers slept in the
timer wait channel. Quiet 2.0 readers slept in the futex wait channel.

With four writers and one reader at 150,000 offered writes/s, each
format queued writes behind their due times on one busy pool. Splitting
the same offered load over four pools restored all deliveries, including
the separate quiet neighbor. The table sums verified throughput over the
active pools and takes their highest p99.

| Build | Verified/s, one busy pool | Verified/s, four busy pools | Active p99, one → four pools | Quiet p99, alone → beside one busy pool |
| --- | ---: | ---: | ---: | ---: |
| Binary 1.3.0 | 148k | 150k | 85.4 → 7.3 ms | 7.0 → 7.7 ms |
| Binary 2.0 | 148k | 150k | 41.5 → 4.9 ms | 2.4 → 9.0 ms |
| Plaintext 2.0 | 147k | 150k | 101.4 → 5.0 ms | 2.3 → 1.5 ms |

For both 2.0 formats, the Debian one-reader sweep identifies the shared
pool as the first write limit. The separate overload profiles sampled
Binary 2.0 writers waiting on the inode lock 99 times in 252 observations.
Plaintext 2.0 writers waited there 79 times in 248 observations. The split
runs recorded zero writer inode-lock waits even with the guest CPU
still at 100% median use. Splitting also gives readers independent work,
so the samples do not divide the improvement between lock removal and
read parallelism. At four readers, all formats had larger write
backlogs at 150,000/s. The busy-neighbor controls delivered all 25 quiet
messages in every trial.

On Mac, Binary 1.3.0 also hit write rejection, while Binary 2.0's four
writers with one reader reached 150,000 commits/s and lost most deliveries
to retention gaps. Plaintext 2.0 showed writer queuing and no gaps in
the same topology. Thus a slower reader can be the first visible limit
for Binary 2.0 even when its writers keep up, and the first observable
failure depends on the host. The one-second runs locate these limits
between tested rates. Sustained throughput needs longer runs.

The archive contains offered, committed and verified curves with p95
and p99 for every topology on both hosts, plus the Linux wait-channel
samples and reproduction command. The check treats CPU use, waiting work
and failed deliveries separately. [Utilization, saturation and errors](https://www.brendangregg.com/usemethod.html)

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load debian-arm64 /tmp/local-load-debian
```

## Plaintext append lock with up to sixteen readers

Keep the current writer. Preparing more of each plaintext frame before
locking made no consistent difference to throughput or delivery latency.
The trial formats the time and length and computes the body checksum
before locking. It also reuses the validated header from the selected
publication control. It still computes the frame checksum after it assigns
the sequence. The patch keeps the same file bytes and publication order.

The Mac and Debian each ran 108 trials. Three matched rounds crossed
1, 4 and 16 writers with 1 and 16 followers at 5,000 and 50,000 offered
writes per second. Each run offered one second of small JSON writes to a
fresh 64 MiB pool and then drained. Binary and baseline plaintext use
`8926d5f9` and the plaintext patch uses `d66d9af5`. Both writers and readers
run as independent Rust processes. The Mac uses APFS and the four-vCPU
Debian ARM64 guest uses tmpfs.

Each cell shows thousands of messages per second that all followers
verified, followed by p95 milliseconds from the scheduled write to the
last verified receipt. At 5,000/s every reader kept up. At 50,000/s with
four writers and sixteen followers, the Debian plaintext result went
from 45.5k to 46.0k verified messages/s and the Mac went from 11.8k to
11.7k. The other rows also show small or mixed changes.

### Mac

| Offered/s | Writers | Readers | Binary 2.0 | Plaintext before | Plaintext prepared |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 5,000 | 1 | 1 | 5.0 / 0.02 | 5.0 / 0.02 | 5.0 / 0.02 |
| 5,000 | 1 | 16 | 5.0 / 0.13 | 5.0 / 0.13 | 5.0 / 0.13 |
| 5,000 | 4 | 1 | 5.0 / 0.14 | 5.0 / 0.14 | 5.0 / 0.14 |
| 5,000 | 4 | 16 | 5.0 / 0.25 | 5.0 / 0.25 | 5.0 / 0.25 |
| 5,000 | 16 | 1 | 5.0 / 1.46 | 5.0 / 1.42 | 5.0 / 0.77 |
| 5,000 | 16 | 16 | 5.0 / 0.92 | 5.0 / 0.92 | 5.0 / 0.92 |
| 50,000 | 1 | 1 | 50.0 / 0.02 | 50.0 / 0.02 | 50.0 / 0.02 |
| 50,000 | 1 | 16 | 9.3 / 116.66 | 8.9 / 116.88 | 8.7 / 120.25 |
| 50,000 | 4 | 1 | 50.0 / 0.04 | 50.0 / 0.03 | 50.0 / 0.03 |
| 50,000 | 4 | 16 | 13.7 / 335.29 | 11.8 / 365.12 | 11.7 / 376.11 |
| 50,000 | 16 | 1 | 50.0 / 0.06 | 50.0 / 0.06 | 50.0 / 0.05 |
| 50,000 | 16 | 16 | 15.8 / 1197.53 | 14.9 / 1244.34 | 15.3 / 1205.44 |

### Debian ARM64

| Offered/s | Writers | Readers | Binary 2.0 | Plaintext before | Plaintext prepared |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 5,000 | 1 | 1 | 5.0 / 0.10 | 5.0 / 0.10 | 5.0 / 0.10 |
| 5,000 | 1 | 16 | 5.0 / 0.16 | 5.0 / 0.19 | 5.0 / 0.19 |
| 5,000 | 4 | 1 | 5.0 / 0.10 | 5.0 / 0.11 | 5.0 / 0.11 |
| 5,000 | 4 | 16 | 5.0 / 0.18 | 5.0 / 0.20 | 5.0 / 0.20 |
| 5,000 | 16 | 1 | 5.0 / 0.10 | 5.0 / 0.11 | 5.0 / 0.11 |
| 5,000 | 16 | 16 | 5.0 / 0.17 | 5.0 / 0.20 | 5.0 / 0.19 |
| 50,000 | 1 | 1 | 50.0 / 0.04 | 50.0 / 0.04 | 50.0 / 0.04 |
| 50,000 | 1 | 16 | 47.9 / 24.36 | 40.6 / 32.30 | 40.7 / 30.90 |
| 50,000 | 4 | 1 | 49.9 / 0.11 | 49.9 / 0.11 | 49.9 / 0.11 |
| 50,000 | 4 | 16 | 49.8 / 0.91 | 45.5 / 93.75 | 46.0 / 89.85 |
| 50,000 | 16 | 1 | 49.8 / 0.10 | 49.9 / 0.12 | 49.9 / 0.10 |
| 50,000 | 16 | 16 | 49.8 / 3.53 | 49.7 / 8.34 | 49.8 / 10.04 |

A concurrent compile may have overlapped the last Debian trial. The
archive keeps the original three-build block and uses its quiet rerun in
the table. The trial passed all nine plaintext integration tests and all
five plaintext storage unit tests on Mac, including interrupted
publication, mixed disk snapshots and late input rejection.

Plaintext calls wake after each append. In binary pools, a waiting reader
arms the wake, so a writer can skip the call when nobody waits. An
[earlier Debian write-only probe](results/plaintext-checked-fast-paths-2026-11-22.tar.gz)
raised median feed throughput from 381k to 401k/s by suppressing the
plaintext wake call. The many-reader results above measure the entire write
and delivery path. They include the cost of reader scheduling and lock waits.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-debian-append-lock /tmp/append-lock-evidence
```

## Rust, Python and Go in the same live workload

All five pairs kept up with 5,000 small JSON writes per second in these
one-second trials. At that rate the last receipt had a p99 delay of 54–59 ms
on Binary 1.3.0 and 0.03–2.15 ms on the Binary 2.0 snapshot.

| Writer → reader | Binary 1.3.0 p99 | Binary 2.0 p99 |
| --- | ---: | ---: |
| Go → Rust | 56.0–57.5 ms | 0.03–0.04 ms |
| Python → Go | 54.3–57.1 ms | 0.67–2.14 ms |
| Python → Rust | 56.3–58.2 ms | 0.08–0.70 ms |
| Rust → Go | 58.4–58.7 ms | 0.19–1.68 ms |
| Rust → Python | 55.8–58.0 ms | 0.08–0.35 ms |

Each pairing used one separate writer process and one separate reader process
on a 64 MiB local APFS pool, with two trials per build at both 1,000 and
5,000 writes per second. Across 40 trials, the readers verified all 120,000
messages with no queue rejections, duplicates, reorderings or reader errors.

The timer accounts for much of the higher 2.0 delay in several trials. The
Python to Go trials at 5,000 writes per second, for example, measured
0.23–1.38 ms at p99 before the generator queued a message. Use the trials to
compare delivery behavior across releases. They are too short and too
sensitive to timer jitter to rank the languages or establish capacity.

Each worker calls its public binding and verifies every field. Python 1.3.0
uses its ctypes binding, and Python 2.0 uses the native extension with the
same CPython 3.12.14 interpreter. This comparison uses Binary 1.3.0
(`04db8c0`) and the Binary 2.0 snapshot at `5223b6c`. It covers short local
small-JSON streams on this Mac. See individual summaries, workload files,
runtime and build hashes, and a raw checked sample in the archive:

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-mixed-languages /tmp/local-load-mixed
```

## C and Node with independent writers and readers

The same live workload also verified C and Node as both writer and reader,
with Rust as the counterpart. Go to C and Python to Node exercised mixed
language pairs. Every reader kept up at both 1,000 and 5,000 writes per
second. The 48 trials verified all 144,000 messages.

At 5,000 writes per second, p99 from scheduled write to verified receipt
ranged from 54.5–59.2 ms on Binary 1.3.0 and from 0.03–2.31 ms on the same
Binary 2.0 snapshot. In the Node to Rust trials, writes started 0.97–2.29 ms
after their due time at p99. The generator queued them within 0.09–0.16 ms
at p99. That makes producer-side queuing worth testing at higher rates.

The current C reader checks typed fields through the public shared library.
The 1.3.0 C reader parses the JSON envelope from its public streaming API.
Both Node workers use the same Node release and their matched native addons.
Find the six workload files, per-trial summaries, and raw checked samples in
the archive:

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-c-node /tmp/local-load-c-node
```

## Smoke checks for local, HTTPS, and UDP CLI pipes

On the Mac, the shared runner verified 10,100 deliveries across 44
short runs at 100 offered messages per second. It exercised local CLI
pipes, both directions of CLI and Rust pairing, authenticated loopback
HTTPS, and the supported combinations of local access and UDP. The archive
also records five unsupported combinations, including UDP follow on 1.3.0.
The UDP sender trace measures pipe submissions and reader delivery, with
no estimate of commit time. These runs check the runner at a low rate.
Use longer runs and target workloads for capacity comparisons.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-cli-transports /tmp/local-cli-evidence
```

## 16 KiB agent diffs over HTTPS

One CLI writer on the Mac sent five 16 KiB diffs per second over loopback
HTTPS. One reader and sixteen readers each kept up for ten seconds on
Binary 1.3.0, Binary 2.0, and Plaintext 2.0. Across the six trials, every
reader verified the full diff and sequence for all 2,550 expected
deliveries. The archive includes the workload, runner and build hashes.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-agent-team-cli /tmp/agent-team-evidence
```

## Reproduce and inspect the Rust sweep

See the [runner instructions](README.md#local-live-load-workload). The evidence
archive contains 96 individual trial summaries, exact Rust and Python driver
sources for the timed run, artifact hashes and the raw neighbor smoke.
The full raw sweep was 150 MiB compressed. The archive records its SHA-256
and the command to regenerate it. The product revisions include released
Binary 1.3.0 at `04db8c0`, Binary 2.0 at `e26cf6e`, and Plaintext 2.0 at
`2d8eb34`. Later product revisions need their own runs before using these
figures as candidate evidence.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac /tmp/local-load-evidence
python3 scripts/benchmark_catalog.py restore local-rust-load mac-contention /tmp/local-load-contention
```
