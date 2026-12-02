# Release scorecard for 1.3.0 and 2.0.0

Three matched rounds compare the release tags `v1.3.0` (`04db8c01`) and `v2.0.0` (`061c2e10`). The Mac runs on physical hardware. The Debian and Windows guests run under VMware Fusion on that Mac. The tables show the median, range, and number of rounds. For capacity, we check one full pool per build and size. Lower is better for time, waiting CPU, and dropped messages.

The CLI and native workers use optimized tag builds. Python and Node use the versioned packages where available. The 1.3.0 ARM64 Python guests and Debian Node use their tag source.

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

## Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, kernel 6.12.118+deb13-arm64, 4 vCPUs, 8 GiB, ext4, uncapped by the harness.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 98,032 [97,906–103,176], n=3 | 868,255 [863,466–871,326], n=3 | 8.9× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 79,719 [78,707–80,206], n=3 | 410,918 [401,641–534,362], n=3 | 5.2× faster |
| Waiting reader p50 (ms) | 3.44 [3.32–3.91], n=3 | 0.54 [0.22–0.67], n=3 | 6.4× faster |
| Waiting reader p95 (ms) | 5.56 [5.51–5.92], n=3 | 0.73 [0.72–0.81], n=3 | 7.6× faster |
| CLI feed process p50 (ms) | 0.55 [0.52–0.61], n=3 | 0.53 [0.46–0.54], n=3 | 4.4% less time |
| uvx cold start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 1,036 [1,010–1,117], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 2,840 [2,771–3,449], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.05858 [0.05686–0.06167], n=3 | 0.08117 [0.07423–0.08196], n=3 | 39% longer |
| MCP HTTPS feed call p50 (ms) | 0.22 [0.22–0.24], n=3 | No benchmark Client ID Metadata Document supplied | — |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.01875 [0–0.03125], n=3 | 0 [0–0.00625], n=3 | Candidate median zero |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 98,032 [97,906–103,176], n=3 | 214,000 [213,602–214,280], n=3 | 2.2× faster |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 868,255 [863,466–871,326], n=3 | — |
| Retained CI logs, local (s) | 0.29 [0.28–0.32], n=3 | 0.31 [0.3–0.32], n=3 | 8.1% longer |
| Retained CI logs, HTTPS (s) | 0.43 [0.4–0.85], n=3 | 0.35 [0.34–0.45], n=3 | 18% less time |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| PYTHON small JSON handoff (messages/s) | 52,482 [50,239–54,757], n=3 | 190,182 [187,939–194,637], n=3 | 3.6× faster |
| PYTHON small JSON feed call (calls/s) | 72,015 [68,326–75,153], n=3 | 355,839 [355,155–364,114], n=3 | 4.9× faster |
| PYTHON small JSON read call (calls/s) | 203,768 [200,213–212,602], n=3 | 662,297 [647,487–676,614], n=3 | 3.3× faster |
| NODE small JSON replay (messages/s) | 209,558 [192,240–215,398], n=3 | 99,782 [98,928–104,416], n=3 | 52% slower |
| NODE small JSON feed call (calls/s) | 73,083 [70,798–73,724], n=3 | 101,027 [95,108–113,005], n=3 | 38% faster |
| NODE small JSON read call (calls/s) | 211,063 [210,775–211,879], n=3 | 178,215 [178,095–199,785], n=3 | 16% slower |
| GO small JSON replay (messages/s) | 502,573 [502,021–502,807], n=3 | 537,372 [509,907–537,712], n=3 | 6.9% faster |
| uvx warm start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 27.98 [25.67–33.17], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 279.06 [259.45–306.44], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.3 [0.2–0.4], n=3 | 0 [0–0], n=3 | Candidate median zero |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0.01875 [0.0125–0.03124], n=3 | 0.0125 [0–0.0125], n=3 | 33% less CPU |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 0.2 [0.2–0.3], n=3 | 0.3 [0.09998–0.3], n=3 | 50% more CPU |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 0.03749 [0.01874–0.0375], n=3 | 0.06248 [0.05624–0.07498], n=3 | 67% more CPU |

Restore `release-scorecard-2.0.0/debian-arm64` for the complete tables and checked samples.

## Windows ARM64 VM

Windows 11 ARM64 VMware Fusion VM, build 26300, 3 vCPUs, 7 GiB, NTFS.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 10,530 [10,517–10,613], n=3 | 301,057 [291,558–305,145], n=3 | 29× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 8,448 [8,414–8,496], n=3 | 84,508 [83,829–85,804], n=3 | 10× faster |
| Waiting reader p50 (ms) | 25.13 [24.95–27.53], n=3 | 1.31 [1.18–1.33], n=3 | 19× faster |
| Waiting reader p95 (ms) | 49.47 [48.64–49.51], n=3 | 1.7 [1.65–1.82], n=3 | 29× faster |
| CLI feed process p50 (ms) | 24.59 [24.58–24.91], n=3 | 24.87 [24.71–25.26], n=3 | 1.2% longer |
| uvx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 2,129 [1,958–2,215], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 4,647 [4,471–5,596], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.28 [0.27–0.28], n=3 | 0.3 [0.3–0.31], n=3 | 9.6% longer |
| MCP HTTPS feed call p50 (ms) | 0.6 [0.59–0.64], n=3 | No benchmark Client ID Metadata Document supplied | — |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0 [0–0.01953], n=3 | 0 [0–0.02929], n=3 | Both medians zero |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 10,530 [10,517–10,613], n=3 | 9,185 [9,069–9,245], n=3 | 13% slower |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 301,057 [291,558–305,145], n=3 | — |
| Retained CI logs, local (s) | 1.35 [1.23–1.35], n=3 | 1.22 [1.09–1.26], n=3 | 10% less time |
| Retained CI logs, HTTPS (s) | 1.3 HTTPS replay did not finish before its server was stopped at 166 s | 1.54 [1.48–1.55], n=3 | — |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| PYTHON small JSON handoff (messages/s) | 8,325 [8,239–8,408], n=3 | 13,098 [12,854–13,260], n=3 | 57% faster |
| PYTHON small JSON feed call (calls/s) | 9,751 [9,623–9,826], n=3 | 17,945 [17,589–18,150], n=3 | 84% faster |
| PYTHON small JSON read call (calls/s) | 59,231 [58,750–60,373], n=3 | 54,603 [53,518–55,405], n=3 | 7.8% slower |
| NODE small JSON replay (messages/s) | 1.3.0 only published an x64 Windows package | 55,044 [54,739–58,578], n=3 | — |
| NODE small JSON feed call (calls/s) | — | 16,545 [16,516–16,747], n=3 | — |
| NODE small JSON read call (calls/s) | — | 53,486 [53,167–54,540], n=3 | — |
| GO small JSON replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| uvx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 418.91 [391.68–505.16], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 1,162 [1,096–1,186], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0 [0–0.16], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.78 [0.47–0.78], n=3 | — |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.39 [0.35–0.59], n=3 | — |

In a separate pipe round, the 2.0 writer exited after 0.50 s and the last of 100,000 checked messages arrived after 0.92 s. The checker used 0.55 s of CPU. The 1.3 writer and reader both finished in 8.83 s. The headline includes the wait for the last check.

Restore `release-scorecard-2.0.0/windows-arm64` for the complete tables and checked samples.

## Capped Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, ext4, Plasmite on 25% of guest CPU 2 with 512 MiB, verifier on guest CPU 3.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Retained CI logs, local (s) | 1.29 [1.15–1.58], n=3 | 0.47 [0.43–0.56], n=3 | 2.7× faster |
| Verifier CPU time, local (ms) | 415.52 [386.01–469.56], n=3 | 373.8 [363.19–445.36], n=3 | 10% less time |
| Server and reader CPU time, local (ms) | 310 [280–370], n=3 | 100 [90–130], n=3 | 3.1× faster |
| Retained CI logs, HTTPS (s) | 7.21 [6.92–9.3], n=3 | 1.71 [1.61–1.89], n=3 | 4.2× faster |
| Verifier CPU time, HTTPS (ms) | 640.16 [620.73–644.6], n=3 | 468.2 [406.78–470.16], n=3 | 27% less time |
| Server and reader CPU time, HTTPS (ms) | 1,730 [1,650–2,270], n=3 | 420 [390–440], n=3 | 4.1× faster |

The verifier checked every record on a separate guest CPU, outside the Plasmite quota. The tables separate its CPU time from the server and reader process CPU time. Both scoped runs reached the 512 MiB ceiling and completed without an out-of-memory kill.

Restore `release-scorecard-2.0.0/debian-capped` for the complete tables and checked samples.

## How to read the release claims

- **Local delivery.** With one local reader at five messages per second, p95 went from 51.21 ms to 0.48 ms on the Mac, 5.56 ms to 0.73 ms on Debian ARM64 and 49.47 ms to 1.70 ms on Windows ARM64. On the Mac, sixteen local readers reached 0.84 ms at p95, while sixteen HTTPS readers reached 3.86 ms and the image workload took 5.01 ms.
- **More history.** The default pool held 3,173 small readings versus 1,826, or 1.74 times as many. It held 1,763 agent handoffs versus 1,223. A 64 MiB pool held 251 PNGs versus 334 because 2.0 stores the bytes as Base64.
- **Throughput.** The Mac verified 527,279 piped CLI messages per second in 2.0, up from 42,477. Rust reached 540,713 with batches of 64 and 127,438 one at a time. Node reading small retained messages one at a time fell from about 140,000 to 74,000 messages per second on the Mac and from 209,558 to 99,782 on Debian ARM64.
- **Node build profile.** Both published Mac addons use Cargo’s debug profile. Swapping only the 2.0 addon for an optimized build cut the checked replay of 14,000 small records from 120 ms to 78 ms. Published 1.3.0 took 66 ms in that trial. [Build profile and follow-up changes](plain-loops.md#small-node-replay-after-the-200-release)
- **Waiting.** Sixteen quiet CLI readers used about 0.96% of one core in total in 2.0 on the Mac. On Debian, the median CLI counter reading was zero. On Windows, the median CLI and Python counter readings were zero. Sixteen Node readers used about 6.25% of one core.
- **Wi-Fi delivery.** The paced link alone reached 141 ms at p95. In the same runs, 2.0 reached 137 ms over HTTPS and 139 ms over UDP. Across both releases, each transport delivered all 180 sent messages in order. These figures describe this Wi-Fi link.

## Coverage

The 1.3.0 native Windows ARM64 Node package and the 1.3.0 ARM64 `uvx` and `npx` packages for Linux and Windows are absent. The Windows Go cgo binding has no supported SDK integration.

The first capped Debian run used RAM-backed scratch storage and hit the 512 MiB ceiling while filling pools. Restore `release-scorecard-2.0.0/debian-tmpfs-cap` for the runner and the kernel's memory-limit logs.

The scorecard includes HTTPS MCP timings for 1.3.0. A timed 2.0.0 HTTPS MCP session needs a public benchmark client metadata document. The physical small-device result waits for a separate Raspberry Pi check.
