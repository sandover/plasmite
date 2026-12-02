# Release scorecard for 1.3.0 and 2.0.0

Three matched rounds compare the release tags `v1.3.0` (`04db8c01`) and `v2.0.0` (`061c2e10`). The Mac runs on physical hardware. The Debian and Windows guests run under VMware Fusion on that Mac. The tables show the median, range, and number of rounds. For capacity, we check one full pool per build and size. Lower is better for time, waiting CPU, and dropped messages.

In the local latency test, one CLI sends five messages per second. The clock starts at feed and stops after a waiting reader checks the payload. The Wi-Fi delivery clock starts on the sending Mac and includes an acknowledgement from the checking Mac. Bare TCP echo runs at the same ten messages per second as LAN delivery, once per round.

[Workloads and commands](scorecard.md) · [Evidence catalog](catalog.json) · [Restore instructions](benchmarking.md)

## Mac

Physical Mac, Apple M5 Pro (Mac17,9), macOS 27.2.1, 48 GiB, APFS.

The LAN peer was a physical Apple M3 MacBook Air (Mac15,12) on macOS 27.2.1. Both Macs used Wi-Fi.

| Measure | baseline | candidate | network | Candidate change |
| --- | --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 60,226 [58,906–60,517], n=3 | 540,713 [538,697–547,291], n=3 | — | 9× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 42,477 [42,341–42,843], n=3 | 527,279 [482,190–543,240], n=3 | — | 12× faster |
| Waiting reader p50 (ms) | 27.77 [26.82–27.92], n=3 | 0.38 [0.37–0.39], n=3 | — | 73× faster |
| Waiting reader p95 (ms) | 51.21 [49.86–51.79], n=3 | 0.48 [0.47–0.52], n=3 | — | 107× faster |
| CLI feed process p50 (ms) | 5.67 [5.59–5.68], n=3 | 4.99 [4.06–5.21], n=3 | — | 12% less time |
| uvx cold start p50 (ms) | 3,358 [1,401–5,153], n=3 | 8,446 [4,815–8,703], n=3 | — | 152% longer |
| npx cold start p50 (ms) | 3,412 [3,025–4,807], n=3 | 4,481 [4,414–5,259], n=3 | — | 31% longer |
| MCP stdio feed call p50 (ms) | 0.08867 [0.08625–0.0931], n=3 | 0.09019 [0.07802–0.09817], n=3 | — | 1.7% longer |
| MCP HTTPS feed call p50 (ms) | 0.33 [0.31–0.33], n=3 | No benchmark Client ID Metadata Document supplied | — | — |
| LAN TCP echo p50 (ms) | — | — | 9.63 [9.11–9.77], n=3 | — |
| LAN TCP echo p95 (ms) | — | — | 141.12 [116.7–144.28], n=3 | — |
| LAN HTTPS delivery round trip p50 (ms) | 45.61 [41.04–47.03], n=3 | 12.17 [11.72–12.32], n=3 | — | 3.7× faster |
| LAN HTTPS delivery round trip p95 (ms) | 170.28 [168.48–199.84], n=3 | 136.62 [128.73–151.95], n=3 | — | 20% less time |
| LAN UDP delivery round trip p95 (ms) | 171.53 [168.07–183.75], n=3 | 138.78 [127.41–141.85], n=3 | — | 19% less time |
| LAN HTTPS catch-up p50 (ms) | 263.38 [202.24–281.28], n=3 | 107.2 [100.96–241.78], n=3 | — | 2.5× faster |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.04295 [0.03095–0.04557], n=3 | 0.06029 [0.05708–0.06165], n=3 | — | 40% more CPU |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | — | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | — | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 60,226 [58,906–60,517], n=3 | 127,438 [119,055–127,706], n=3 | 2.1× faster |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 540,713 [538,697–547,291], n=3 | — |
| Retained CI logs, local (s) | 0.46 [0.46–0.46], n=3 | 0.49 [0.46–0.53], n=3 | 5.6% longer |
| Retained CI logs, HTTPS (s) | 2.86 [2.73–5.56], n=3 | 2.11 [1.71–3.52], n=3 | 26% less time |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| PYTHON small JSON handoff (messages/s) | 29,664 [29,147–29,990], n=3 | 97,269 [96,934–97,898], n=3 | 3.3× faster |
| PYTHON small JSON feed call (calls/s) | 37,912 [37,104–38,332], n=3 | 162,815 [162,700–163,976], n=3 | 4.3× faster |
| PYTHON small JSON read call (calls/s) | 143,439 [142,760–144,876], n=3 | 384,177 [381,897–386,115], n=3 | 2.7× faster |
| NODE small JSON replay (messages/s) | 140,319 [136,798–141,967], n=3 | 74,456 [73,611–75,213], n=3 | 47% slower |
| NODE small JSON feed call (calls/s) | 38,594 [38,399–38,750], n=3 | 72,081 [71,849–72,780], n=3 | 87% faster |
| NODE small JSON read call (calls/s) | 145,361 [145,057–145,854], n=3 | 138,405 [134,538–139,071], n=3 | 4.8% slower |
| GO small JSON replay (messages/s) | 281,719 [281,182–283,613], n=3 | 333,522 [331,934–339,995], n=3 | 18% faster |
| uvx warm start p50 (ms) | 127.92 [114.93–146.69], n=3 | 116.4 [105.13–162.48], n=3 | 9.0% less time |
| npx warm start p50 (ms) | 613.97 [608.73–639.3], n=3 | 569.45 [546.8–600.87], n=3 | 7.3% less time |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.04675 [0.04119–0.05082], n=3 | 0.07303 [0.0561–0.11], n=3 | 56% more CPU |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0.04097 [0.03658–0.05554], n=3 | 0.05426 [0.04348–0.09655], n=3 | 32% more CPU |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0.04788 [0.03912–0.04801], n=3 | 0.05169 [0.04353–0.05589], n=3 | 8.0% more CPU |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 0.07246 [0.06634–0.07508], n=3 | 0.12 [0.1–0.12], n=3 | 59% more CPU |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 0.05001 [0.04447–0.05217], n=3 | 0.06635 [0.06606–0.0706], n=3 | 33% more CPU |
| LAN HTTPS delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip p50 (ms) | 42.35 [39.07–44.92], n=3 | 10.02 [9.76–10.23], n=3 | 4.2× faster |
| LAN UDP delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |

Restore `release-scorecard-2.0.0/mac` for the complete tables and checked samples.

## How to read the release claims

- **Sub-millisecond delivery.** At five messages per second on the Mac, local delivery went from 51.21 ms to 0.48 ms at p95. Sixteen local readers reached 0.84 ms at p95, while sixteen HTTPS readers reached 3.86 ms. Both figures stop after the last reader checks the message. The image workload took 5.01 ms at p95.
- **More history.** The default pool held 3,173 small readings versus 1,826, or 1.74 times as many. It held 1,763 agent handoffs versus 1,223. A 64 MiB pool held 251 PNGs versus 334 because 2.0 stores the bytes as Base64.
- **Throughput.** The Mac verified 527,279 piped CLI messages per second in 2.0, up from 42,477. Rust reached 540,713 with batches of 64 and 127,438 one at a time. Node reading small retained messages one at a time fell from about 140,000 to 74,000 messages per second on the Mac.
- **Wi-Fi delivery.** The paced link alone reached 141 ms at p95. In the same runs, 2.0 reached 137 ms over HTTPS and 139 ms over UDP. Across both releases, each transport delivered all 180 sent messages in order. These figures describe this Wi-Fi link.

## Coverage

The scorecard includes HTTPS MCP timings for 1.3.0. A timed 2.0.0 HTTPS MCP session needs a public benchmark client metadata document. The physical small-device result waits for a separate Raspberry Pi check.
