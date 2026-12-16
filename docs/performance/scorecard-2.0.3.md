# Plasmite 2.0.3 performance scorecard

In seven paired rounds, Go handed off small messages within 1.5% of the 2.0.2 median rate on both the Mac and Debian VM. A C program that writes 256 KiB of text and immediately reads it back handled about 13% fewer messages per second on the Mac and Debian VM. On Debian, HTTPS log catch-up took longer under a tight CPU cap and less time without the cap. Both releases kept 3,173 small JSON messages or 1,763 agent handoffs in a 1 MiB pool.

## What changed for Go and C

The first 2.0.3 candidate registered a callback before the first cancellable Go read. Even a reader that always had data ready paid for notifications on subsequent writes. We moved registration to the first empty read. The reader then checks the pool again to catch any messages that arrived during registration.

Each row shows messages per second for one write followed by one checked read. The figures give the median and range across seven alternating pairs. The first two rows compare 2.0.2 with the first candidate. The remaining rows compare 2.0.2 with the revised candidate.

| Host and workload | 2.0.2 | 2.0.3 candidate |
| --- | ---: | ---: |
| Mac, Go small JSON before fix | 139,909 [138,295–142,792] | 109,256 [108,562–113,149] |
| Debian VM, Go small JSON before fix | 197,498 [192,750–200,163] | 137,683 [136,215–140,512] |
| Mac, Go small JSON | 149,482 [147,288–149,845] | 149,979 [146,670–151,074] |
| Debian VM, Go small JSON | 184,981 [112,797–191,002] | 182,376 [177,722–187,335] |
| Mac, Go one tag | 144,223 [138,663–144,927] | 143,571 [141,419–145,997] |
| Debian VM, Go one tag | 181,043 [174,897–183,863] | 179,561 [167,542–181,340] |
| Mac, Go two tags | 142,314 [141,309–143,283] | 141,109 [138,844–142,744] |
| Debian VM, Go two tags | 181,262 [175,302–183,919] | 181,408 [166,693–183,185] |
| Mac, C 256 KiB text | 2,852 [2,840–2,867] | 2,477 [2,453–2,491] |
| Debian VM, C 256 KiB text | 2,672 [2,628–2,686] | 2,347 [2,237–2,376] |

### JSON parser check

We built 2.0.2 twice on the Mac, changing only `serde_json` from 1.0.149 to 1.0.157. The same C program ran against both libraries for seven alternating pairs. We kept the update because it addresses RustSec advisories.

| C workload, messages/s | Original parser | Updated parser |
| --- | ---: | ---: |
| 256 KiB text handoff | 2,760 [2,733–2,764] | 2,384 [2,133–2,401] |
| 256 KiB text replay | 6,625 [6,465–6,692] | 6,665 [6,470–6,749] |

## Throughput, latency and storage

The [physical Raspberry Pi 2 follow-up](raspberry-pi-2.md) compares 2.0.3 on 32-bit ARM with the saved Mac runs for bulk throughput, language loops and live delivery.

Each row gives the median and range across three paired rounds. The Rust writer uses the faster of single writes and batches of 64 for each build. The waiting reader checks five messages per second. Log catch-up measures how long the CLI takes to read and verify 10,000 saved 16 KiB lines.

| Host and workload | 2.0.2 | 2.0.3 |
| --- | ---: | ---: |
| Mac, Rust peak messages/s | 709,874 [694,628–734,376] | 702,119 [672,522–728,253] |
| Debian VM, Rust peak messages/s | 851,317 [843,377–859,827] | 845,949 [845,771–860,280] |
| Windows VM, Rust peak messages/s | 399,575 [373,494–420,659] | 372,464 [371,728–413,706] |
| Mac, CLI pipe messages/s | 929,696 [913,190–933,245] | 924,918 [891,702–927,408] |
| Debian VM, CLI pipe messages/s | 535,419 [534,564–573,997] | 506,766 [501,392–529,788] |
| Windows VM, CLI pipe messages/s | 108,329 [107,516–112,395] | 109,838 [103,964–110,710] |
| Mac, Waiting reader median, ms | 0.421 [0.419–0.437] | 0.437 [0.429–0.448] |
| Debian VM, Waiting reader median, ms | 0.642 [0.632–0.649] | 0.635 [0.612–0.646] |
| Windows VM, Waiting reader median, ms | 0.487 [0.368–0.729] | 0.575 [0.37–0.688] |
| Mac, Local logs, s | 0.346 [0.342–0.347] | 0.347 [0.343–0.354] |
| Debian VM, Local logs, s | 0.325 [0.32–0.329] | 0.322 [0.311–0.33] |
| Windows VM, Local logs, s | 0.887 [0.831–0.937] | 0.921 [0.881–0.946] |
| Mac, HTTPS logs, s | 0.335 [0.332–0.336] | 0.332 [0.331–0.333] |
| Debian VM, HTTPS logs, s | 0.351 [0.35–0.352] | 0.3 [0.299–0.305] |
| Windows VM, HTTPS logs, s | 1.52 [1.52–1.52] | 1.51 [1.48–1.55] |
| Mac, 1,024 HTTPS readers, 20 offered writes/s, committed/s | 20 [20–20] | 20 [20–20] |
| Debian VM, 1,024 HTTPS readers, 20 offered writes/s, committed/s | 20 [20–20] | 20 [20–20] |
| Windows VM, 1,024 HTTPS readers, 20 offered writes/s, committed/s | 8.94 [8.26–9.02] | 7.89 [7.57–9.09] |
| Capped Debian VM, local logs, s | 0.421 [0.403–0.628] | 0.410 [0.398–0.508] |
| Capped Debian VM, HTTPS logs, s | 3.602 [3.596–3.914] | 4.183 [3.984–4.797] |

We counted retained messages once per build for each pool size and payload. Both versions fit 793 messages of 1 KiB JSON, 60 of 16 KiB text or three 192 KiB PNGs in 1 MiB. An 8 MiB pool held 30 messages of 256 KiB text.

## Pool size and live delivery on Mac

The default 1 MiB pool delivered **8–9% fewer messages per second** and used **9–11% more CPU time per message** than the 64 MiB pool. The live reader verified all 1.2 million messages across both sets of trials.

On December 15, 2026 we ran the [wrap scenario](scorecard.md#workloads) on the physical M5 Pro Mac (48 GiB, macOS 27.2.1, APFS). Both sizes used 2.0.3. One Rust process wrote 100,000 small JSON messages individually at fast durability. A second process checked each sequence and payload. The throughput clock ends when both finish. CPU time sums the writer’s feed loop and the reader’s verification loop. Values are medians [minimum–maximum] of three rounds per set, reversing size order in the middle round.

| Set | Pool | Messages/s | CPU µs/message | Missed |
|---|---:|---:|---:|---:|
| First | 1 MiB | 94,270 [91,988–97,217] | 14.80 [14.19–15.15] | 0 |
| First | 64 MiB | 103,200 [103,002–103,464] | 13.38 [13.38–13.63] | 0 |
| Recheck | 1 MiB | 102,008 [97,595–103,624] | 14.13 [13.96–14.62] | 0 |
| Recheck | 64 MiB | 111,430 [109,974–114,196] | 12.98 [12.28–13.15] | 0 |

After the stop record at sequence 100,001, every 1 MiB pool started at 96,829. Every 64 MiB pool still started at 1. This comparison includes the work of overwriting old messages. It cannot isolate that cost from other effects of pool size.

Compare sizes within each set. The desktop was active, the power source changed around the first run and the recheck ran on battery in Low Power Mode. Absolute rates were below the earlier single-message release runs. The peak figure above uses batches of 64. The [catalog](catalog.json) dataset `release-scorecard-2.0.3 mac-wrap` includes both sets, the driver patch and the one-build invocation.

## Where the results varied

On the Debian VM, HTTPS log catch-up took 14% less time without a CPU cap. At a quarter of one CPU it took longer in all three pairs. Seven more capped pairs with the revised candidate gave 3.706 [2.891–4.609] seconds for 2.0.2 and 4.491 [3.894–4.883] for 2.0.3. The ranges overlap, but 2.0.3 took longer in all seven pairs. Keep the CPU limit in mind when estimating catch-up time.

On the Mac, Rust replayed 16 KiB text 11% slower in the first three rounds. The gap shrank to 0.6% over seven more pairs, from 152,645 [150,731–154,016] to 151,805 [149,923–152,890] messages per second. On Debian, the CLI pipe rate and tag-filtered delivery latency changed direction between the two runs with identical CLI binaries. We draw no conclusion about those changes.

## Windows rechecks

On the Windows VM, both builds hit the 45-second limit in all three rounds with 1,024 HTTPS readers and 100 offered writes per second. At the other five loads, each reader received every committed message. Late deliveries still count as received.

The first three rounds showed a 9.7% drop in Node replay with one tag. Five more pairs gave nearly equal rates. Model Context Protocol (MCP) calls over HTTPS took longer in four of five follow-up pairs, but the ranges overlap. The table shows only the five follow-up pairs.

| Windows ARM64 VM | 2.0.2 | 2.0.3 |
| --- | ---: | ---: |
| Node one-tag replay, messages/s | 134,553 [133,068–136,510] | 134,644 [132,662–136,754] |
| MCP HTTPS feed median, ms | 0.428 [0.352–0.485] | 0.471 [0.419–0.665] |
| MCP HTTPS fetch median, ms | 0.433 [0.339–0.48] | 0.447 [0.407–0.648] |

## Public package startup on Mac

We ran each pinned version with `--version` in five alternating pairs per runner. The first call used an empty cache and included the download. The second reused the cache. The ranges overlap in all four comparisons.

| Runner and cache, ms | 2.0.2 | 2.0.3 |
| --- | ---: | ---: |
| PyPI via `uvx`, empty | 4,325 [2,474–14,512] | 2,876 [1,931–5,648] |
| PyPI via `uvx`, warm | 59.9 [56.1–61.6] | 61.3 [59.9–62.6] |
| npm via `npx`, empty | 3,707 [3,483–4,495] | 3,783 [3,210–5,631] |
| npm via `npx`, warm | 323 [304–450] | 327 [298–399] |

## Builds and coverage

We ran the [release workloads](scorecard.md) on an Apple M5 Pro Mac with 48 GiB of memory and APFS. VMware Fusion hosted the Debian 13 ARM64 VM (four virtual CPUs, 8 GiB, ext4) and Windows 11 ARM64 VM (three virtual CPUs, 7 GiB, NTFS). For capped Debian, we gave Plasmite 25% of one guest CPU and 512 MiB and ran the log verifier on another CPU. HTTPS used loopback. We had no physical Wi-Fi pair or small board for this run.

We compared 2.0.2 (`1dd61ae9`, build 47431737501) with 2.0.3. Windows and the first capped Debian trials ran the first candidate (`1989a02f`, build 49006849747). The revised candidate (`f08a2588`, build 49017343142) changed only Go reader code, tests and release notes. The main Mac and uncapped Debian tables use the revision. Across the two candidates the Windows ARM64 CLI, library, Node addon and Python extension differed only in timestamps and debug identifiers. The Windows guest lacked an ARM64 cgo toolchain. We reran three Windows HTTPS workloads through VMware Guest Operations after Windows rejected credential access over SSH.

Restore the `all-hosts` and `startup-npm` datasets from `release-scorecard-2.0.3` in the [benchmark catalog](catalog.json) for samples, package checksums, OS versions and complete tables.
