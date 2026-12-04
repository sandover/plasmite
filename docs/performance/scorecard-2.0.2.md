# Plasmite 2.0.2 performance scorecard

After the review fixes, Rust writes and reads 256 KiB text at up to 2.1 times the 2.0.1 rate. Node replays small JSON 17–21% faster and messages with two tags 29–38% faster across the three hosts. The Windows ARM64 VM sustained 26% more individual Rust writes with a concurrent reader and 46% more synchronous Python read calls per second.

The broad [scorecard](scorecard.md) compares 2.0.1 with source revision `27150be11b089e2d7a7daa6be0cf4c89fd9576fb`. That revision includes the performance changes and predates the final round of correctness fixes. The runner checks sequence and payload and alternates the builds in three matched rounds for most workloads. It runs capacity once per build. The Mac recheck ran eight rounds per build. The reports show medians and observed ranges. The Linux and Windows measurements use ARM64 virtual machines. Physical Wi-Fi and unpublished package download times sit outside this comparison.

Use the [benchmark catalog](catalog.json) to restore the complete scorecard outputs and the commands that staged the builds. The archives for each host include build identities and CLI checksums.

## Public package startup on Mac

On the M5 Pro Mac, each runner installed the pinned public package into an empty cache and ran `plasmite --version`. The next call reused that cache. The table gives the median and range in milliseconds across five matched rounds. The ranges overlap for all four comparisons.

| Runner and cache | 2.0.1 | 2.0.2 |
| --- | ---: | ---: |
| npm via `npx`, empty | 2,907 [2,561–3,177] | 2,737 [2,525–3,117] |
| npm via `npx`, warm | 399 [391–415] | 416 [399–539] |
| PyPI via `uvx`, empty | 1,192 [1,054–2,970] | 1,377 [1,109–1,699] |
| PyPI via `uvx`, warm | 60.2 [52.0–62.1] | 58.5 [51.3–61.6] |

Restore `release-scorecard-2.0.2/startup-mac` for the commands, package runner versions and samples.

## Mac check after the review fixes

The M5 Pro Mac compared the archived 2.0.1 build with the post-review candidate at `fc127a261068ea4dcf570541cc3a1399d63d4334`. In three matched rounds, Node replayed small JSON 21% faster and two-tag messages 29% faster. Rust wrote and read 256 KiB text at 2.1× the previous rate, Go replayed 256 KiB text 12% faster, and async Python handed off small JSON 26% faster.

Go replay of 16 KiB text slowed in all eight pairs of a focused recheck. The median fell 17%, from 37,738 [34,342–38,341] to 31,413 [27,621–31,874] messages per second. Go handoff of the same text also slowed in eight of eight pairs, by 5% in the median, with overlapping ranges. Rust replay with one tag was 1% faster in the median of eight pairs, with overlapping ranges.

Restore `release-scorecard-2.0.2/mac-final-recheck` for the command, rounds, checksums and full results.

### What the Go replay slowdown measures

On macOS, the slower 16 KiB result followed the Go executable when we swapped the 2.0.1 and candidate native libraries. Using the same candidate library and compiling all workers with Go 1.27.3, the pre-review Go code replayed 38,270 messages per second and the post-review Go code replayed 30,742 over 12 matched rounds. The 256 KiB result still improved, from 1,642 messages per second with 2.0.1 Go code to 1,821 with the current Go code.

The typed UDP change reproduced the 16 KiB slowdown on its own. The empty-tag forwarding fix did not. The replay benchmark uses a local pool, so neither run sent UDP messages.

The verification method accounts for much of the gap. A separate 12-pair check ran the same local replay twice, once with the verifier decoding each payload as JSON and once with it comparing every payload byte. With JSON decoding, the pre-review and current workers ran at 35,063 and 28,840 messages per second. With byte comparison, they ran at 63,139 and 59,589, with overlapping ranges. On the Debian ARM64 VM, the ordinary JSON-verifying replay rose from 40,479 to 41,391 messages per second.

The Go linker moved the standard library function that parses JSON strings when the UDP change was present. A 12-round control using the ordinary JSON verifier put the default builds at 40,395 and 32,100 messages per second. Aligning functions the same way in both workers narrowed that gap to 1% with 64-byte alignment and 2% with 128-byte alignment. Both ranges overlapped. These controls point to a code layout effect in the benchmark executable. The package keeps the typed UDP fix and the default linker settings. Restore `release-scorecard-2.0.2/mac-go-isolation` for the build variants and samples.

## Debian check after the review fixes

The Debian ARM64 VM compared 2.0.1 with `454e83516e774325bb79c451c32ccee0febaf95f`. In three matched rounds, Rust wrote and read 256 KiB text 90% faster, Node replayed small JSON 20% faster and two-tag messages 32% faster, and local and HTTPS log catch-up stayed within 2% of 2.0.1.

The initial comparison showed Rust two-tag replay 6.8% slower and CLI handoff of 256 KiB text 7% slower. In eight alternating pairs, Rust two-tag replay was within 0.3% and CLI handoff was 2% faster. Both observed ranges overlapped. Restore `release-scorecard-2.0.2/debian-affected` for the full comparison and paired rechecks.

## Windows check after the review fixes

The Windows ARM64 VM compared the same two revisions as Debian. Rust wrote individual messages 26% faster with a concurrent reader. It wrote and read 256 KiB text 50% faster. Node replayed small JSON 17% faster and two-tag messages 38% faster. Individual synchronous Python read calls ran 46% faster. Local and HTTPS log catch-up were within 2% of 2.0.1.

- **CLI replay of 256 KiB text.** The checked loop was 8.5% slower in the median of eight pairs, with overlapping ranges. In 12 more pairs, collecting the full output from the pipe took 210 ms on 2.0.1 and 208 ms on the candidate. Decoding and checking the captured payloads then took 51 and 48 ms. The slowdown did not persist when the benchmark measured output and verification separately.
- **Node replay of 256 KiB text.** The eight-pair median was 18% slower with wide and overlapping ranges. A 12-round repeat put 2.0.1 at 116 ms, the candidate at 120 ms, and the same candidate with read-ahead disabled at 117 ms. All three ranges overlapped.
- **Async Python handoff.** In eight pairs, the read call median rose from 13.3 to 14.3 µs, while the write call fell from 67.4 to 36.1 µs. The whole checked handoff was 58% faster. A separate retained replay was 2% faster in three rounds.

Restore `release-scorecard-2.0.2/windows-affected` for the full comparison, read and write timings, and the focused controls. The Windows run covered the CLI, Rust, Python, Node and C.

## Mac (earlier candidate)

The Mac ran macOS 27.2.1 on an Apple M5 Pro with 48 GiB of memory and APFS. Each row shows the median and the observed range. The two starred rows use the eight-round recheck. The other rows use three matched rounds.

| Checked workload | 2.0.1 | Candidate |
| --- | ---: | ---: |
| Rust writes and reads 256 KiB text, messages/s | 2,157 [2,122–2,161] | 4,522 [3,467–4,583] |
| Node replays small JSON, messages/s | 326,355 [314,461–326,723] | 393,590 [368,446–394,569] |
| Node replays small JSON with two tags, messages/s | 208,519 [204,040–211,457] | 268,410 [265,318–272,836] |
| Async Python hands off small JSON, messages/s | 67,232 [66,483–67,622] | 103,821 [103,371–105,507] |
| Go replays 256 KiB text, messages/s | 1,635 [1,553–1,671] | 1,880 [1,823–1,965] |
| CLI peak pipe throughput, messages/s * | 793,058 [746,875–857,085] | 860,801 [825,429–880,900] |
| CLI catches up on 10,000 local 16 KiB logs, ms | 325 [312–328] | 311 [307–323] |
| CLI catches up on 10,000 HTTPS 16 KiB logs, ms | 369 [345–371] | 330 [324–341] |
| A waiting reader checks a message, p95 ms | 0.194 [0.167–0.219] | 0.202 [0.197–0.233] |
| Last of 16 local HTTPS readers checks a message, p95 ms * | 2.90 [1.37–24.11] | 1.58 [1.45–2.80] |
| Last of 1,024 HTTPS readers checks a message at 20 writes/s, p95 ms | 44.2 [43.0–44.9] | 40.9 [40.1–42.5] |

The first CLI pipe test put the candidate at 798,139 messages/s against 851,420 for 2.0.1. The longer recheck reversed the order and the ranges overlapped. In the first 16-reader HTTPS test, the last reader took 16.81 ms at p95 with the candidate against 1.79 ms in 2.0.1. The extra time came before the writer received its reply. In the recheck, the candidate stayed within 1.45–2.80 ms. These two comparisons leave both changes unsettled.

Each build kept 3,173 small JSON records in a 1 MiB pool. The time for one CLI feed process held at about 4.4 ms. The measured idle CPU per Node reader increased from 0.00115% to 0.00136% of one core with 16 readers waiting. MCP HTTPS feed p95 rose from 0.185 to 0.214 ms.

Restore `scorecard-27150be1/mac-arm64` for the full scorecard and recheck.

## Debian ARM64 VM (earlier candidate)

The Debian 13 guest ran in VMware Fusion with four virtual CPUs, 8 GiB of memory and ext4. Each row shows the median and observed range of three matched rounds.

| Checked workload | 2.0.1 | Candidate |
| --- | ---: | ---: |
| Rust writes and reads 256 KiB text, messages/s | 1,817 [1,778–1,836] | 3,377 [3,367–3,406] |
| Rust replays 16 KiB text, messages/s | 144,385 [139,949–145,855] | 160,544 [160,534–161,904] |
| Node replays small JSON, messages/s | 299,400 [284,714–307,764] | 346,304 [344,060–359,622] |
| Node replays small JSON with two tags, messages/s | 167,001 [164,801–180,123] | 233,782 [230,840–237,101] |
| Go replays 256 KiB text, messages/s | 1,744 [1,716–1,749] | 1,970 [1,940–1,990] |
| CLI peak pipe throughput, messages/s | 511,486 [498,669–548,012] | 591,199 [540,638–614,957] |
| CLI catches up on local 16 KiB logs, ms | 303 [301–306] | 308 [298–311] |
| CLI catches up on HTTPS 16 KiB logs, ms | 373 [368–378] | 368 [362–369] |
| Last of 16 local HTTPS readers checks a message, p95 ms | 1.53 [1.46–1.70] | 1.51 [1.42–1.57] |
| Last of 1,024 HTTPS readers checks a message at 20 writes/s, p95 ms | 34.08 [33.96–34.30] | 33.65 [33.24–33.72] |

Rust small-JSON replay fell from 1.21 million to 1.19 million messages/s. The median time for one new CLI feed process rose from 0.407 to 0.426 ms. The 1,024-reader p95 held near 34 ms. Both builds kept 3,173 small JSON records in a 1 MiB pool.

At 20 writes per second, the first 64-reader HTTPS comparison put last-reader delivery at 3.97 ms in 2.0.1 and 4.77 ms in the candidate at p95. In eight alternating pairs with the same executables, delivery took 11.48 ms [9.64–11.76] and 11.58 ms [9.89–12.52], respectively. The writer's HTTP reply took longer in all eight pairs, from 8.10 ms [6.24–9.15] to 8.90 ms [7.06–9.18] at p95. All 102,400 deliveries passed verification within the 50 ms send interval. The benchmark client handled writer replies and reader checks on one Python event loop.

### Isolating the HTTPS writer's reply

Another eight pairs per client setup used the same executables, 64 readers and 20 writes per second. The writer took longer in three of eight pairs when sharing the readers' event loop, and five of eight with a process of its own. The observed ranges overlap in both setups.

| Writer reply p95, ms | 2.0.1 | Candidate |
| --- | ---: | ---: |
| Writer and readers share an event loop | 8.01 [5.98–9.72] | 7.30 [6.17–9.31] |
| Writer runs in its own process | 3.87 [3.16–5.18] | 4.23 [3.34–4.87] |
| Writer runs with no readers | 3.47 [3.04–3.82] | 3.23 [3.12–3.78] |

Separating the writer roughly halved reply time for both builds. Parsing and checking the reply accounted for about 0.03 ms at p95 in both setups. All 204,800 reader checks passed. The original 10% gap changed direction in the shared-client rerun. With separate processes, the median paired difference was 0.10 ms. Without readers, the candidate took longer in two of eight pairs. The repeatable change came from giving the writer its own process. The build comparisons changed order across runs.

The capped trials gave Plasmite a quarter of one virtual CPU and 512 MiB of memory. The verifier for log catch-up ran on a different virtual CPU outside the cap.

| Capped workload | 2.0.1 | Candidate |
| --- | ---: | ---: |
| CLI catches up on local 16 KiB logs, ms | 401 [395–593] | 388 [379–440] |
| CLI catches up on HTTPS 16 KiB logs, ms | 1,308 [1,303–2,106] | 1,305 [1,298–1,483] |
| One MCP HTTPS feed call, p50 ms | 0.083 [0.073–0.095] | 0.075 [0.073–0.076] |

Restore `scorecard-27150be1/debian-arm64` for the full and capped runs, and `scorecard-27150be1/debian-slowdown-rechecks` for the 64-reader rechecks.

## Windows ARM64 VM (earlier candidate)

The Windows 11 guest ran build 26300 in VMware Fusion with three virtual CPUs, 7 GiB of memory and NTFS. Each row shows the median and observed range of three matched rounds.

| Checked workload | 2.0.1 | Candidate |
| --- | ---: | ---: |
| Individual Rust writes with a concurrent reader, messages/s | 13,757 [13,499–13,937] | 17,274 [15,801–17,373] |
| Peak Rust feed and follow, messages/s | 456,331 [441,434–465,014] | 536,038 [528,739–541,835] |
| Rust writes and reads 256 KiB text, messages/s | 1,197 [1,026–1,252] | 1,845 [1,805–1,858] |
| Python reads small JSON, calls/s | 83,106 [82,431–83,956] | 122,477 [121,104–124,371] |
| Node replays small JSON, messages/s | 184,139 [174,825–185,461] | 216,436 [216,035–217,958] |
| Node replays small JSON with two tags, messages/s | 97,177 [95,814–97,316] | 133,251 [133,246–137,770] |
| CLI peak pipe throughput, messages/s | 129,978 [124,696–130,944] | 128,010 [127,441–129,720] |
| CLI catches up on local 16 KiB logs, ms | 943 [873–946] | 753 [746–785] |
| CLI catches up on HTTPS 16 KiB logs, ms | 1,545 [1,533–1,568] | 1,548 [1,439–1,640] |
| A waiting reader checks a message, p95 ms | 1.05 [1.05–1.10] | 0.96 [0.95–0.99] |
| Last of 16 local HTTPS readers checks a message, p95 ms | 16.57 [14.02–18.79] | 15.29 [7.09–16.83] |
| Last of 1,024 HTTPS readers checks a message at 20 offered writes/s, p95 ms | 235.1 [233.0–260.6] | 227.8 [224.4–228.6] |

The first run hit a file-sharing error while reading the server's ready file for the 16-reader HTTPS test. The retry waited for the file before timing either build. All six retry rounds checked every delivery.

With 1,024 HTTPS readers, both builds committed about nine writes per second at an offered rate of 20, and every reader checked every committed message. Both builds timed out in all three trials at 100 offered writes per second. At idle, each of 16 Node readers used about 0.15% of a core in 2.0.1 and 0.12% in the candidate. Those ranges overlapped.

### Node replay and image handoff rechecks

The first three pairs put the candidate 31% behind on Node replay of 16 KiB text and 47% behind on image handoff at p95. In eight alternating pairs, the candidate was faster in five pairs for each workload. The observed ranges overlap.

| Checked workload | 2.0.1 | Candidate |
| --- | ---: | ---: |
| Node replays 16 KiB text, messages/s | 10,027 [4,480–12,010] | 9,748 [8,415–11,776] |
| Image handoff, p95 ms | 21.33 [19.90–22.56] | 20.52 [19.04–21.94] |

The Node rounds used the same runtime and fixture and verified all 2,400 records per round. The image recheck sent 50 images per round instead of 15 at the same pace of five per second. All 800 images passed verification. The 2.0.1 binaries matched the archived checksums. The candidate came from a rebuild of the same source revision, with different native binary checksums.

Restore `scorecard-27150be1/windows-arm64` for the full scorecard and first retry, and `scorecard-27150be1/windows-slowdown-rechecks` for the Node and image trials.
