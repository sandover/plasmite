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

## Reader scheduling on Mac

**The 1 MiB pool gained 11.4% throughput and used 15.5% less CPU per message.** After the change the two pool sizes delivered within 0.6% of each other. The [storage cost of overwriting records](#overwriting-old-records-on-mac) still applies.

We ran the [wrap scenario](scorecard.md#workloads) on December 15, 2026 on a physical M5 Pro Mac (48 GiB, APFS, macOS 27.2.1, AC power). Both development builds include the storage improvements below. The only change between them was reader scheduling. Compare within this test because the earlier storage experiment ran on battery in Low Power Mode.

One Rust writer sent 100,000 small JSON messages individually with fast durability. A second process verified every sequence and payload. Both builds delivered all four million messages across two sets of five alternating pairs per size. Values are medians [minimum–maximum] across ten trials per cell. CPU combines both processes.

| Pool | Measure | Before | After |
|---|---|---:|---:|
| 1 MiB | Messages/s | 168,613 [158,721–184,409] | 187,819 [184,764–193,261] |
| 1 MiB | CPU µs/message | 8.58 [7.57–9.46] | 7.25 [7.04–7.39] |
| 64 MiB | Messages/s | 180,578 [173,960–187,427] | 186,685 [183,159–195,137] |
| 64 MiB | CPU µs/message | 7.66 [7.34–8.17] | 7.21 [6.85–7.33] |

When the reader caught up, it often took the shared lock just before the writer could publish. Giving the writer a turn cut empty checks in the 1 MiB pool from 27,011 [23,760–47,098] to 6,592 [4,898–6,776] per 100,000 writes. Each productive lock still returned about two records. We counted operations separately over three pairs.

At 100 messages/s the 95th percentile from feed start to verified delivery was 130 [123–147] µs before and 130 [129–140] µs after. At 50,000/s with four readers, time to the last reader at the same percentile fell from 68 [67–71] to 61 [59–62] µs. Each test used three paired one-second runs in a 1 MiB pool. No scheduled writes or deliveries were lost.

An early version yielded even when a message was already waiting. A single process alternating feed and read took 4.97 [4.67–5.63] µs per pair versus 4.50 [4.40–5.29] µs before. With the progress check it took 4.48 [4.43–5.18] µs versus 4.45 [4.41–4.80] µs in a fresh comparison. This control used five paired rounds of 30,000 messages in a 16 MiB pool. The [catalog](catalog.json) dataset `local-rust-load mac-reader-scheduling` contains the patches, counters, samples and reproduction commands.

## Overwriting old records on Mac

Once a pool fills, the writer retires old records on most writes, even when the write position is far from the end of the file. Tracking the retired byte range removes a per-write allocation. The writer checks each displaced header once per append and formats the common fields of both recovery controls once. Readers and writers compare checksums in their stored hexadecimal form. Both recovery controls still publish before any overwrite.

**The extra storage work fell 37%. Live delivery still cost more in the full pool.** On December 15, 2026 we compared the development build before and after this change on a physical M5 Pro Mac (48 GiB, macOS 27.2.1, APFS, battery, Low Power Mode). The desktop was active. The [catalog](catalog.json) dataset `local-rust-load mac-retirement` contains the patches, build instructions, scripts and samples.

### Storage alone

We timed the same 30,000 appends at sequences 60,000–89,999 in two 16 MiB memory buffers. Both started at the same high-water mark. One was empty and the other already full. The clock includes record preparation, retirement and publication. It excludes file locks, notifications and the subsequent validation of every retained record. Each of four alternating build rounds used 16 alternating pairs. Values are medians [minimum–maximum] of the four round medians. The last row uses the difference within each pair.

| Nanoseconds per append | Before | After |
|---|---:|---:|
| Empty at start | 578 [572–583] | 514 [511–514] |
| Full at start | 861 [855–871] | 691 [689–696] |
| Extra time when full | 283 [281–290] | 177 [174–182] |

### Live writer and reader

The [wrap scenario](scorecard.md#workloads) compares 100,000 individual small JSON writes into 1 MiB and 64 MiB pools. Only the smaller pool overwrote records. Each cell gives the median [minimum–maximum] across 15 paired rounds in two runs. Combined CPU covers the writer and verifying reader.

| Pool | Measure | Before | After |
|---|---|---:|---:|
| 1 MiB | Messages/s | 107,962 [98,341–113,339] | 110,359 [105,835–115,832] |
| 1 MiB | CPU µs/message | 12.67 [12.29–13.27] | 12.97 [12.19–13.61] |
| 64 MiB | Messages/s | 111,263 [102,096–115,391] | 115,605 [101,874–119,339] |
| 64 MiB | CPU µs/message | 12.57 [12.14–13.33] | 12.21 [11.87–13.06] |

The 1 MiB rate fell 1.9% in the first seven rounds and rose 3.4% in the eight-round recheck. The change won 11 of 15 pairs. The ranges overlap. The smaller pool still trailed the larger by 4.5% after the change. The storage timings alone cannot explain the cost of two live processes.

We also applied just this change to [2.0.3](scorecard-2.0.3.md#pool-size-and-live-delivery-on-mac). Over five paired rounds the 1 MiB rate rose from 108,274 [107,062–111,236] to 109,483 [107,608–110,812] messages/s. The 64 MiB rate fell from 116,634 [115,484–118,153] to 115,035 [110,553–115,167]. All eight million messages across both comparisons arrived in order with matching payloads.

## Device hub baseline

Four Rust writers offered bursts of eight 16-byte readings to one local
reader. Each reading used a native byte field and one feed. Three five-second
trials per build and rate verified all 8,000 readings at 1,600/s and all
20,000 at 4,000/s. The queues rejected zero readings. The 2.0 build used
plaintext pools with the earlier record layout.

| Host and build at 4,000 readings/s | P99 from feed start to verified read | P99 from scheduled arrival to verified read |
| --- | ---: | ---: |
| Apple silicon Mac, 1.3.0 | 53.71–54.26 ms | 55.63–55.94 ms |
| Apple silicon Mac, 2.0 candidate | 0.54–0.59 ms | 2.69–3.12 ms |
| Constrained Debian ARM64 VM, 1.3.0 | 5.05–5.32 ms | 5.63–5.83 ms |
| Constrained Debian ARM64 VM, 2.0 candidate | 0.70–0.79 ms | 2.11–5.31 ms |

The Debian trials used a 25% CPU quota and 512 MiB memory limit. The
scheduled-arrival column includes delays in the generator and writer queue.
CPU use and physical device links remain unmeasured. Repeat the test with
the final layout and batch API to see where the hub starts to fall behind.

The [catalog](catalog.json) has `device-hub-mac`, `device-hub-debian` and
`device-hub-reproducer` under `local-rust-load`. The trial headers identify the
exact artifacts and workload. The reproducer includes the measured drivers.

## Device hub with batched reads and writes

The reader verified all 1,008,000 scheduled readings across four host
settings. No queues rejected readings. Each trial had four writers, one
reader, and bursts of eight 16-byte readings. Each batch feed committed
eight individual records together, and the reader used the batch API to
check their sequence and bytes. Both single-feed paths used the same
arrival schedule.

| Host | Readings/s | Hub p99, 1.3 / 2.0 single / 2.0 batch | Worker CPU, 1.3 / 2.0 single / 2.0 batch |
| --- | ---: | ---: | ---: |
| Apple M5 Pro | 1,600 | 57.33 / 0.59 / 0.42 ms | 0.69 / 0.45 / 0.19 s |
| Apple M5 Pro | 4,000 | 56.80 / 0.62 / 0.37 ms | 1.60 / 1.01 / 0.42 s |
| Debian ARM64 VM | 1,600 | 5.52 / 0.98 / 0.60 ms | 0.37 / 0.40 / 0.21 s |
| Debian ARM64 VM | 4,000 | 5.64 / 0.91 / 0.52 ms | 0.96 / 0.98 / 0.45 s |
| Limited Debian ARM64 VM | 1,600 | 5.75 / 0.93 / 0.61 ms | 0.37 / 0.40 / 0.22 s |
| Limited Debian ARM64 VM | 4,000 | 5.43 / 0.95 / 0.57 ms | 0.93 / 1.01 / 0.46 s |
| Native Windows 11 ARM64 VM | 1,600 | 49.55 / 5.41 / 1.91 ms | 1.64 / 1.66 / 0.59 s |
| Native Windows 11 ARM64 VM | 4,000 | 52.19 / 3.80 / 1.57 ms | 3.63 / 2.88 / 1.20 s |

Each row gives the median of three five-second trials per path. Hub
latency starts when the writer calls feed and ends when the reader
has checked the reading. Worker CPU sums the four writer processes
and one reader. The limited Debian group had one-quarter CPU and
512 MiB. The Windows rerun used a shared monotonic clock across all
workers. At 1,600/s, median p99 from scheduled burst arrival was
9.94 ms for single feeds and 17.12 ms for batched feeds. This clock
includes the time before feed begins. The archive includes each trial
and spread.

The hub workload starts with a complete burst. A device that samples
uniformly would hold the first reading for 17.5 ms at 400 readings/s
per writer, or 7 ms at 1,000 readings/s per writer. Those seven sample
intervals are separate from hub delivery. The tests used local pools
on APFS, ext4, and NTFS. Physical link timing remains open.

The paired releases used 1.3.0 `04db8c01` and 2.0 `960ee2ff` on Mac,
`e1a4f78f` on Debian and `55158db1` on native Windows. Their 2.0
product code is identical for this Rust path. The sample headers give
the executable hashes and workload. The Mac and Debian drivers came
from `8e5fe3a2`. The Windows results use the clock fix in `dbe8126f`.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load device-hub-batched /tmp/device-hub
python3 scripts/benchmark_catalog.py restore release-2.0-decision release-scenario-matrix /tmp/device-hub-windows-rerun
```

## Local batches and piped feeds

### Bulk pipes after the timer removal

The receipt-delay fix had reduced bulk HTTPS batches. In the first
matched 25,000-record trials, throughput on Mac fell from 104,987/s in
the pre-timer 2.0 build to 40,520/s. Debian fell from 116,271/s to
48,498/s. The corresponding 1.3 rates were 5,131/s and 6,795/s. The
consumer could drain the eight-record queue before it reached the
32-record batch limit.

The producer now has room for a full batch of small records. It waits
for the consumer to take a large record before it prepares another.
The consumer commits when the ready queue empties. Five new alternating
rounds per build checked the throughput and every stored record.

| Host and transport | Pre-timer 2.0, records/s | Timer removed | Full small-record queue |
| --- | ---: | ---: | ---: |
| Mac local | 340,984 | 334,471 | 632,131 |
| Mac HTTPS | 85,297 | 32,331 | 87,541 |
| Debian local | 151,339 | 216,683 | 387,286 |
| Debian HTTPS | 94,368 | 44,195 | 151,765 |

The paired series checked 3 million records in total. Both hosts also
returned receipts while stdin stayed open, accepted a 256 KiB record
and stopped on early stdout closure.

```sh
python3 scripts/benchmark_catalog.py restore local-batches cli-bulk-pipe-gszgnd OUTPUT
```

### Earlier local batch measurements

Local batches raised burst throughput in every measured Rust workload on the Apple silicon Mac and Debian ARM64 VM. Piped feeds gained throughput on the Mac. On Debian, a burst of 1 KiB lines sped up and a burst of small objects ran about 8% slower than the unbatched 2.0 control. With the old collection timer, an isolated piped message took about 3.1 ms on the Mac and 2.5 ms on Debian to commit and return its receipt.

### Rust API bursts

One or four independent writers shared a 32 MiB pool and wrote 20,000 records per run. Each run used small JSON objects or 64-byte native fields. The runner checked that every batch published consecutive sequences, then matched every receipt and payload to its stored message. The figures below are median thousands of messages per second across five matched trials, after a warm-up. Each cell gives 1.3.0 single feed, 2.0 single feed, then 2.0 batch feed.

| Data | Writers | Messages per burst | Mac | Debian ARM64 VM |
| --- | ---: | ---: | ---: | ---: |
| Small JSON | 1 | 10 | 64 / 226 / 820 | 179 / 466 / 1,126 |
| Small JSON | 1 | 100 | 65 / 225 / 1,039 | 184 / 471 / 1,295 |
| Small JSON | 1 | 1,000 | 65 / 227 / 1,112 | 179 / 471 / 1,373 |
| Small JSON | 4 | 10 | 133 / 167 / 824 | 244 / 217 / 803 |
| Small JSON | 4 | 100 | 139 / 167 / 1,941 | 256 / 222 / 2,340 |
| Small JSON | 4 | 1,000 | 137 / 167 / 1,843 | 262 / 221 / 3,116 |
| 64-byte field | 1 | 10 | 66 / 199 / 718 | 181 / 413 / 995 |
| 64-byte field | 1 | 100 | 64 / 199 / 947 | 181 / 413 / 1,173 |
| 64-byte field | 1 | 1,000 | 65 / 197 / 973 | 182 / 414 / 1,203 |
| 64-byte field | 4 | 10 | 132 / 159 / 721 | 245 / 208 / 763 |
| 64-byte field | 4 | 100 | 134 / 158 / 1,185 | 246 / 208 / 1,166 |
| 64-byte field | 4 | 1,000 | 137 / 157 / 1,251 | 247 / 209 / 2,681 |

For four writers sending 100 small messages at a time, the batch rate ranged from 1.89 to 1.97 million messages per second on the Mac and from 2.24 to 2.36 million on Debian. The widest spread was for four Mac writers sending 1,000 native byte fields per burst, at 1.21 to 1.84 million messages per second. The median p99 time from an already filled 100-message burst to its receipt was 0.44 ms on the Mac and 0.26 ms on Debian for four writers sending small JSON. At 1,000 messages per burst it rose to 3.45 ms and 2.02 ms, respectively. Device-side time spent accumulating a burst is outside these measurements.

### CLI through a pipe

The runner sent 1,600 lines at 2,000 lines per second for steady load and 8,000 lines in groups of up to 64 without pacing for bursts. Every trial checked all receipts and read the pool back to verify every stored line. The 2.0 control and candidate used the same plaintext format and receipt output. The control fed one line at a time. The candidate used the 2 ms collection window and 32-message cap. Five Rust trials and three pipe trials per case exclude warm-up.

| Host and burst payload | 1.3.0, k/s | 2.0 single, k/s | 2.0 batched, k/s |
| --- | ---: | ---: | ---: |
| Mac, small JSON | 48 (48–48) | 175 (174–181) | 550 (527–572) |
| Mac, 1 KiB text | 35 (35–35) | 146 (134–147) | 307 (305–309) |
| Debian, small JSON | 112 (108–115) | 318 (270–335) | 292 (233–300) |
| Debian, 1 KiB text | 62 (62–62) | 207 (203–211) | 290 (255–297) |

All three builds sustained the 2,000-line paced load on both hosts. At that rate, the candidate's median p99 receipt delay was 2.30–2.36 ms on the Mac and 2.42–2.45 ms on Debian. With the pipe already open, a single line took 3.09–3.10 ms on the Mac and 2.32–2.58 ms on Debian across fixture medians. The single-write controls took less than 0.1 ms for most isolated lines. The candidate trades some receipt latency for higher throughput on the measured bursts that benefit from grouping.

These runs used the November 30 development builds before the final file-format decision. Restore every measured trial, the build hashes and the runnable harness with `python3 scripts/benchmark_catalog.py restore local-batches mac-debian OUTPUT`.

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
earlier Debian write-only probe (evidence archive `plaintext-checked-fast-paths-2026-11-22.tar.gz`)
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

### Matched agent-team workloads on the 2.0 candidate

Sixteen readers checked every 16 KiB diff from a writer offering five
diffs per second. Local and HTTPS each ran three paired ten-second
trials per host. Their clocks start at the scheduled arrival. The
separate 2.0 MCP trials time feed to the last checked read. They use
the current MCP follow contract. All three paths check full data and
sequence.

| Host | Local p99, 1.3 → 2.0 | HTTPS p99, 1.3 → 2.0 | 2.0 MCP p99 |
| --- | ---: | ---: | ---: |
| Apple M5 Pro | 70.06 → 11.03 ms | 70.30 → 17.24 ms | 16.86 ms |
| Debian ARM64 VM | 56.17 → 3.78 ms | 57.11 → 9.43 ms | 26.47 ms |
| Limited Debian ARM64 VM | 61.75 → 5.64 ms | 62.36 → 56.23 ms | 74.56 ms |
| Native Windows ARM64 VM | 56.11 → 11.38 ms | 63.88 → 54.52 ms | 55.38 ms |

| Host | Sixteen quiet local readers, 1.3 → 2.0 | Server with sixteen quiet MCP readers, 2.0 |
| --- | ---: | ---: |
| Apple M5 Pro | 0.58% → 0.11% | 0.15% |
| Debian ARM64 VM | 2.80% → 0.09% | 0.17% |
| Limited Debian ARM64 VM | 3.05% → 0.12% | 0.09% |
| Native Windows ARM64 VM, 12 s | 0.91% → 1.56% | 0.00–0.31% |
| Native Windows ARM64 VM, 30 s | 1.82% → 1.15% | |

CPU figures are percentages of one core. The local sample sums all
sixteen Rust readers. The MCP sample measures server CPU over 35 seconds
with the calls open. Windows local readers exceeded the one-percent
target in both 2.0 samples.

The cutover recheck repeated CLI HTTPS with the current product source.
Each trial verified all 800 deliveries. Times are median trial p99 from
scheduled send, with observed ranges, in milliseconds.

| Host | 1.3.0 `04db8c01` | Current 2.0 source |
| --- | ---: | ---: |
| Mac ARM64 | 61.70 (61.20–61.93) | 11.03 (10.91–11.53) |
| Debian ARM64 VM | 54.34 (54.22–54.50) | 5.01 (4.88–12.34) |
| Limited Debian ARM64 VM | 66.22 (55.60–70.03) | 51.32 (49.27–51.63) |
| Native Windows ARM64 VM | 68.46 (65.84–82.68) | 47.30 (45.16–65.78) |

Mac and Windows used `5bfcc4ce`. Debian used `8a31038`, with identical product
source and Cargo inputs. [Cutover scenario archive](catalog.json)

### Matched four-writer fan-in

Four local Rust writers shared one pool. The runner varied the number
of readers and checked the full JSON body and sequence at all readers.
The table gives median trial p99 from scheduled arrival to the last
reader across three paired trials.

| Host | Readers | 1,000 writes/s, 1.3 → 2.0 | 4,000 writes/s, 1.3 → 2.0 |
| --- | ---: | ---: | ---: |
| Apple M5 Pro | 1 | 58.79 → 2.00 ms | 58.11 → 0.51 ms |
| Apple M5 Pro | 4 | 60.03 → 2.03 ms | 59.27 → 0.54 ms |
| Debian ARM64 VM | 1 | 5.44 → 0.46 ms | 5.11 → 0.15 ms |
| Debian ARM64 VM | 4 | 32.48 → 0.56 ms | 15.35 → 0.14 ms |
| Limited Debian ARM64 VM | 1 | 5.44 → 0.51 ms | 5.12 → 0.16 ms |
| Limited Debian ARM64 VM | 4 | 39.58 → 1.17 ms | 24.43 → 1,304.53 ms |
| Native Windows ARM64 VM | 1 | 50.75 → 1.72 ms | 50.64 → 0.93 ms |
| Native Windows ARM64 VM | 4 | 51.34 → 1.96 ms | 50.94 → 1.28 ms |

At 1,000 writes/s, every 2.0 reader received every scheduled record
and p99 stayed within 10 ms. With a quarter CPU, four readers at
4,000 writes/s reached the limit sooner. The 2.0 writer queues rejected
945 of 48,000 attempts across three trials. The 1.3 queues admitted
them all. Both releases delivered every committed message.

The Mac also ran two shorter four-reader stress trials per build at each
of 16,000 and 64,000 offered writes/s. Both releases delivered all
scheduled records at 16,000/s. At 64,000/s, the 2.0 writer queues rejected
5,541–6,733 of 128,000 scheduled writes per trial, down from 28,301–29,226
on 1.3. All readers received every committed record. The 2.0 p99 rose
to 77.91–79.96 ms, so 64,000/s exceeded useful capacity for that test.

These matched agent-team and fan-in trials used 1.3.0 `04db8c01`
and the 2.0 product code from `960ee2ff` on Mac, `e1a4f78f` on
Debian, and `55158db1` on Windows. The archive records the executable
hashes, case settings, and clock for each run.

```sh
python3 scripts/benchmark_catalog.py restore release-2.0-decision release-scenario-matrix /tmp/release-scenario-matrix
```

## Reproduce and inspect the Rust sweep

See the [runner instructions](benchmarking.md#shared-workloads). The evidence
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

## Four representative live workloads

All five Mac APIs kept up with the offered load. Across 172 supported
trials, readers verified all 170,900 expected deliveries with no queue
rejections, duplicate deliveries, or reordering. Each API published to
and read from Rust. Python also published to Node. The 2.0 drivers
checked native byte fields separately from the portable Base64 lane.

| Workload | Offered load | Local APIs on the Mac |
| --- | --- | --- |
| Small JSON fan-in | 1,000 writes/s, with up to four writers and four readers in Rust | 114,000 verified deliveries |
| 16 KiB agent text | 5 writes/s, with up to sixteen readers in Rust | 3,900 verified deliveries |
| 256-byte binary | 500 writes/s | 30,000 Base64 and 20,000 native byte deliveries |
| 256 KiB image-sized data | 30 writes/s | 1,800 Base64 and 1,200 native byte deliveries |

The local API sweep used Binary 1.3.0 source `04db8c01`, Binary 2.0
`cbbb020b`, and Plaintext 2.0 `5a2f3337`. It used Node 24.0.0, CPython
3.12.14, and Go 1.27.3 on macOS ARM64. Binary 1.3.0 used the portable
Base64 workload because it lacks the equivalent native byte field API.

The Mac, Debian ARM64 guest, and Windows ARM64 guest each verified all
240,710 expected CLI deliveries in 83 supported trials. Windows ran x64
binaries under emulation on a three-vCPU guest. The CLI matrix kept product revisions fixed
across hosts at `04db8c01`, `0038ae21`, and `8e72329c`. It covered
local pipes, authenticated loopback HTTPS, UDP sends with local
followers, and UDP sends with UDP followers. The runner recorded 13
unsupported trials on each host. Binary 1.3.0 lacks UDP follow, and
the 256 KiB workload exceeds the maximum datagram size.

A separate Debian trial verified all 60,000 local fan-in deliveries
with the guest limited to a quarter of one CPU and 512 MiB of memory.
This checks operation under resource limits. The Mac-to-Debian virtual
link also verified 50 deliveries at 50/s over each of HTTPS and UDP,
using checked payloads and the Mac clock at both ends. That path
includes the VMware network and guest storage. Physical LAN and
Raspberry Pi measurements have their own backlog task.

The short trials establish that the readers kept up under the tested
load. Host activity overlapped parts of the measurements, so treat
latency as diagnostic. The archive keeps individual rates, p95 and p99,
writer queue timing, and delivery counts. Use the separate
[history report](retained-reads.md#follow-10000-retained-log-records) for
catch-up, and the [load model](live-load-model.md) for an estimate of
small-JSON behavior across untested local Rust topologies.

### Windows HTTPS queues at the higher offered rate

One writer and four readers over loopback HTTPS verified every message
on all three builds. At 1,000 offered writes/s, the p99 wait to the last
reader reached 1.46 seconds on 1.3 and 1.65–1.74 seconds on the 2.0
snapshots. The writer spent nearly all of the extra time waiting to start
its next CLI feed. Local access with four writers and four readers
sustained roughly 1,000 writes/s in the same sweep. At five 16 KiB writes/s,
both 2.0 snapshots sustained HTTPS delivery to sixteen Windows readers
with p99 of 34–37 ms. These measurements include x64 emulation and shared
host activity. They locate where to repeat the higher-rate test.

A separate MSVC smoke verified a 1.3 CLI writer feeding a C reader and a
2.0 C pair exchanging complete native 256 KiB byte fields. Both tests
used x64 executables under Windows ARM64 emulation.

### Native image handoff

In five paired trials per size and host setting, two local
Rust processes exchanged native byte fields. The reader checked the
sequence and every image byte. On each host setting, both builds
delivered all 300 images at 192 KiB and all 50 at 769 KiB. The queues
rejected zero images.

| Host | Image and offered rate | 1.3.0 p99 | 2.0 candidate p99 |
| --- | --- | ---: | ---: |
| Apple M5 Pro, APFS | 192 KiB at 30 images/s | 54.8 ms (53.9–55.8) | 2.1 ms (1.9–2.2) |
| Apple M5 Pro, APFS | 769 KiB at 5 images/s | 53.6 ms (53.2–57.6) | 5.8 ms (5.4–6.2) |
| Debian ARM64 VM, ext4 | 192 KiB at 30 images/s | 7.4 ms (5.9–26.3) | 2.9 ms (1.3–3.7) |
| Debian ARM64 VM, ext4 | 769 KiB at 5 images/s | 13.3 ms (10.5–15.4) | 10.5 ms (9.9–10.8) |
| Debian ARM64 VM, limited | 192 KiB at 30 images/s | 7.3 ms (7.0–9.8) | 3.4 ms (2.4–6.9) |
| Debian ARM64 VM, limited | 769 KiB at 5 images/s | 11.9 ms (8.5–15.2) | 10.9 ms (5.5–14.4) |
| Windows 11 ARM64 VM, NTFS | 192 KiB at 30 images/s | 54.3 ms (53.5–55.7) | 11.2 ms (8.4–21.8) |
| Windows 11 ARM64 VM, NTFS | 769 KiB at 5 images/s | 63.3 ms (58.2–72.8) | 22.8 ms (8.7–24.1) |

Times run from the start of feed to the end of the reader's check. The
table shows the median trial p99 and its range. The runs used 1.3.0
`04db8c01` and 2.0 release builds `e1a4f78f` on Mac and Debian and
`55158db1` on Windows. The Windows CLI, benchmark workers and Python
runner all ran natively on ARM64. Each trial had two
seconds of offered writes. The limited Debian runs used a quarter of
one core and 512 MiB of memory. Starting the clock at scheduled arrival
also counts time waiting to start a write. With that clock, the limited
Debian 769 KiB workload reached a median trial p99 of 14.8 ms in 2.0
versus 12.0 ms in 1.3.0. One normal Debian 192 KiB trial reached
73.4 ms in 2.0, with the delay before feed began.

The storage companion ran the same paced producer and reader and
sampled their combined resident memory every 25 ms. Each process
counts the pages it maps, including shared pool pages. The runner then
filled the 64 MiB pool through wraparound and counted retained images
from the sequence bounds.

| Host | 192 KiB peak RSS, 1.3 → 2.0 | 769 KiB peak RSS, 1.3 → 2.0 |
| --- | ---: | ---: |
| Apple M5 Pro | 31.11 → 40.23 MiB | 32.44 → 37.78 MiB |
| Debian ARM64 VM | 29.02 → 37.91 MiB | 30.68 → 28.85 MiB |
| Limited Debian ARM64 VM | 29.02 → 38.12 MiB | 32.48 → 28.85 MiB |
| Native Windows ARM64 VM | 34.66 → 50.15 MiB | 28.17 → 39.71 MiB |

Each host kept 335 images at 192 KiB on 1.3 and 251 on 2.0.
At 769 KiB, it kept 83 on 1.3 and 62 on 2.0. The 2.0 pool gives
up about a quarter of its image history at the same file size.

### Release scenario coverage

This table covers the evidence available for the [release scenarios](strategy.md#release-scenarios-and-targets).
“Measured on the target” means the test ran the named workload on that
host. “Diagnostic only” covers shorter checks and proxy workloads. Each
linked report identifies its builds and conditions. Final
candidate comparisons remain a separate check.

| Scenario | Mac ARM64 | Debian ARM64 VM | Debian ARM64 VM, limited | Windows ARM64 VM | Native Linux x64 runner | Native Windows x64 runner |
| --- | --- | --- | --- | --- | --- | --- |
| Agent team | Measured on the target, [agent-team runs](#matched-agent-team-workloads-on-the-20-candidate) | Measured on the target, [agent-team runs](#matched-agent-team-workloads-on-the-20-candidate) | Measured on the target, [agent-team runs](#matched-agent-team-workloads-on-the-20-candidate) | Measured on the target, [native ARM64](#matched-agent-team-workloads-on-the-20-candidate) | Diagnostic only, [CLI smoke](#hosted-cli-workload-smoke) | Diagnostic only, [CLI smoke](#hosted-cli-workload-smoke) |
| Device hub | Measured on the target, [matched device readings](#device-hub-with-batched-reads-and-writes) | Measured on the target, [matched device readings](#device-hub-with-batched-reads-and-writes) | Measured on the target, [matched device readings](#device-hub-with-batched-reads-and-writes) | Measured on the target, [native ARM64](#device-hub-with-batched-reads-and-writes) | Missing | Missing |
| CI log catch-up | Measured on the target, [local and HTTPS](retained-reads.md#follow-10000-retained-log-records) | Measured on the target, [local and HTTPS](retained-reads.md#the-same-https-workload-on-debian) | Measured on the target, [local and HTTPS](retained-reads.md#debian-arm64-with-limited-cpu-and-memory) | Measured on the target, [native local and 2.0 HTTPS](retained-reads.md#windows-arm64-native) | Missing | Missing |
| Image handoff | Measured on the target, [192 and 769 KiB images](#native-image-handoff) | Measured on the target, [native images](#native-image-handoff) | Measured on the target, [native images](#native-image-handoff) | Measured on the target, [native ARM64](#native-image-handoff) | Diagnostic only, [256 KiB CLI smoke](#hosted-cli-workload-smoke) | Diagnostic only, [256 KiB CLI smoke](#hosted-cli-workload-smoke) |
| Fan-in | Measured on the target, [four local writers](#matched-four-writer-fan-in) | Measured on the target, [four local writers](#matched-four-writer-fan-in) | Measured on the target, [four local writers](#matched-four-writer-fan-in) | Measured on the target, [native ARM64](#matched-four-writer-fan-in) | Diagnostic only, [single-writer CLI smoke](#hosted-cli-workload-smoke) | Diagnostic only, [single-writer CLI smoke](#hosted-cli-workload-smoke) |

UDP image handoff at the scenario's payload sizes is unsupported. Tests
at those sizes use local access or HTTPS. The virtual link checks both
network transports against one clock. Physical LAN and Raspberry Pi
measurements have their own backlog work.

### Hosted CLI workload smoke

Native Ubuntu 22.04 x64 and Windows x64 runners each verified all 480
expected deliveries in 14 one-second trials. Each used one CLI writer
and one CLI reader. Both checked fan-in payloads, agent diffs and small
byte fields through local pipes, HTTPS, UDP with local follow, and UDP
with UDP follow. They also checked 256 KiB images locally and over HTTPS.
The runner recorded both UDP image cases as unsupported on each host.
These short runs check delivery and installer behavior. Sustained
[native Linux and Windows x64 capacity trials](watcher-capacity/README.md#native-linux-and-windows-x64-checks) use a separate watcher workload.

GitHub Actions built the pull request merge revision `29da1f4f` for
draft head `e1a4f78f`. [Linux x64 job](https://github.com/sandover/plasmite/actions/runs/46548874345/job/142306796761) · [Windows x64 job](https://github.com/sandover/plasmite/actions/runs/46548874345/job/142306796794)

### Restore the workload traces

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac-live-bindings /tmp/mac-live-bindings
python3 scripts/benchmark_catalog.py restore local-rust-load mac-live-cli /tmp/mac-live-cli
python3 scripts/benchmark_catalog.py restore local-rust-load debian-live-workloads /tmp/debian-live-workloads
python3 scripts/benchmark_catalog.py restore local-rust-load debian-constrained-fan-in /tmp/debian-constrained
python3 scripts/benchmark_catalog.py restore local-rust-load mac-debian-virtual-link /tmp/plasmite-virtual-link
python3 scripts/benchmark_catalog.py restore local-rust-load windows-live-cli /tmp/plasmite-windows-cli
python3 scripts/benchmark_catalog.py restore local-rust-load windows-c-smoke /tmp/plasmite-windows-c
python3 scripts/benchmark_catalog.py restore local-rust-load debian-codec-instructions /tmp/plasmite-instructions
python3 scripts/benchmark_catalog.py restore local-rust-load mac-native-image-handoff /tmp/plasmite-mac-images
python3 scripts/benchmark_catalog.py restore local-rust-load debian-native-image-handoff /tmp/plasmite-debian-images
python3 scripts/benchmark_catalog.py restore local-rust-load windows-native-image-handoff /tmp/plasmite-windows-images
python3 scripts/benchmark_catalog.py restore local-rust-load hosted-cli-smoke-linux-x64 /tmp/plasmite-linux-x64-smoke
python3 scripts/benchmark_catalog.py restore local-rust-load hosted-cli-smoke-windows-x64 /tmp/plasmite-windows-x64-smoke
```
