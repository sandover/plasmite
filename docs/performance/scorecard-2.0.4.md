# Plasmite 2.0.4 performance scorecard

The single-message Rust test on the Mac delivered 68% more messages per second in a 1 MiB pool while using 47% less combined CPU time per message. CLI pipe throughput fell 13% on the Mac and rose 6% on Windows.

Each cell gives the median [minimum–maximum] of three matched rounds. Mac pipe throughput uses a separate seven-round repeat. Rates count checked messages per second. CPU is the sum of reader and writer time in microseconds per message. Handoff measures one write followed by one checked read. The [workloads](scorecard.md) use fixed pool sizes for both versions.

## Apple M5 Pro, macOS 27.2.1

| Workload | 2.0.3 | 2.0.4 candidate |
|---|---:|---:|
| Rust single, 1 MiB (messages/s) | 159,216 [151,867–163,544] | 266,956 [226,320–268,575] |
| Rust single, 1 MiB (CPU µs/message) | 9.1 [8.85–9.6] | 4.79 [4.79–5.9] |
| Rust single, 64 MiB (messages/s) | 214,092 [191,361–223,091] | 231,620 [221,584–234,027] |
| Rust single, 64 MiB (CPU µs/message) | 6.59 [6.27–7.59] | 5.73 [5.63–6.05] |
| CLI peak sustained pipe feed and follow (messages/s) | 929,156 [917,493–951,282] | 810,977 [798,790–820,958] |
| CLI small JSON handoff (messages/s) | 42,608 [41,676–43,852] | 43,730 [42,955–43,928] |
| CLI 16 KiB text handoff (messages/s) | 12,378 [11,923–13,138] | 12,223 [11,941–12,232] |
| Python small JSON handoff (messages/s) | 158,701 [158,440–159,140] | 170,575 [169,319–171,753] |
| Python 16 KiB text handoff (messages/s) | 57,596 [57,511–58,713] | 59,406 [58,217–59,896] |
| Async Python small JSON handoff (messages/s) | 101,723 [96,813–103,310] | 85,411 [83,498–85,961] |
| CLI 256 KiB text handoff (messages/s) | 674 [672–676] | 724 [721–725] |
| Python 256 KiB text handoff (messages/s) | 3,212 [3,196–3,224] | 3,270 [3,266–3,273] |
| Waiting reader p50 (ms) | 0.337 [0.335–0.354] | 0.364 [0.348–0.369] |

## Windows 11 ARM64 VM, 3 vCPUs and 7 GiB

| Workload | 2.0.3 | 2.0.4 candidate |
|---|---:|---:|
| Rust single, 1 MiB (messages/s) | 18,417 [17,295–19,688] | 18,478 [18,245–19,890] |
| Rust single, 1 MiB (CPU µs/message) | 50.9 [49.7–51.9] | 48.3 [46.1–52.3] |
| Rust single, 64 MiB (messages/s) | 17,324 [16,393–17,689] | 18,682 [17,424–19,907] |
| Rust single, 64 MiB (CPU µs/message) | 52.2 [51.7–53.8] | 49.8 [49.8–50.8] |
| CLI peak sustained pipe feed and follow (messages/s) | 113,934 [113,909–116,606] | 120,983 [120,323–127,202] |
| CLI small JSON handoff (messages/s) | 7,563 [7,502–8,224] | 7,693 [7,633–7,750] |
| CLI 16 KiB text handoff (messages/s) | 4,108 [3,881–4,181] | 4,164 [4,091–4,262] |
| Python small JSON handoff (messages/s) | 32,134 [22,432–32,347] | 32,240 [31,116–33,469] |
| Python 16 KiB text handoff (messages/s) | 5,229 [4,991–5,598] | 5,211 [5,036–5,811] |
| Async Python small JSON handoff (messages/s) | 20,108 [19,851–20,555] | 20,571 [20,259–20,627] |
| CLI 256 KiB text handoff (messages/s) | 235 [192–245] | 260 [210–265] |
| Python 256 KiB text handoff (messages/s) | 1,242 [1,181–1,290] | 1,210 [1,200–1,222] |
| Waiting reader p50 (ms) | 1.15 [0.398–1.22] | 0.873 [0.655–1.15] |

## Debian 13 ARM64 VM, 4 vCPUs and 8 GiB

| Workload | 2.0.3 | 2.0.4 candidate |
|---|---:|---:|
| Rust single, 1 MiB (messages/s) | 222,429 [219,682–224,149] | 279,760 [278,617–280,600] |
| Rust single, 1 MiB (CPU µs/message) | 5.3 [5.26–5.37] | 4.24 [4.22–4.25] |
| Rust single, 64 MiB (messages/s) | 249,157 [248,087–250,943] | 274,209 [270,333–274,239] |
| Rust single, 64 MiB (CPU µs/message) | 4.8 [4.77–4.83] | 4.27 [4.25–4.32] |
| CLI peak sustained pipe feed and follow (messages/s) | 498,157 [497,524–523,533] | 607,255 [430,382–689,206] |
| CLI small JSON handoff (messages/s) | 14,804 [13,874–15,055] | 15,765 [15,603–15,826] |
| CLI 16 KiB text handoff (messages/s) | 6,786 [6,762–6,792] | 7,002 [6,982–7,017] |
| Python small JSON handoff (messages/s) | 197,260 [195,009–199,742] | 215,604 [215,551–219,143] |
| Python 16 KiB text handoff (messages/s) | 63,278 [63,125–63,435] | 65,093 [64,778–65,610] |
| Async Python small JSON handoff (messages/s) | 94,407 [91,812–94,549] | 96,474 [95,281–96,620] |
| CLI 256 KiB text handoff (messages/s) | 573 [571–577] | 625 [612–625] |
| Python 256 KiB text handoff (messages/s) | 2,959 [2,937–2,962] | 3,026 [2,986–3,040] |
| Waiting reader p50 (ms) | 0.665 [0.66–0.713] | 0.625 [0.541–0.653] |

## Wi-Fi and CPU limits

Across two physical Macs on Wi-Fi, all three paired rounds delivered every test message in order without duplicates. The first setup attempt timed out during TLS verification. The table uses the complete rerun. The Debian log test reads 10,000 records with Plasmite limited to 25% of one guest CPU and 512 MiB. Verification ran on a separate guest CPU.

| Time in milliseconds | 2.0.3 | 2.0.4 candidate |
|---|---:|---:|
| Wi-Fi HTTPS round trip, p50 | 10.4 [10.2–10.8] | 10.8 [10.6–11.2] |
| Wi-Fi UDP round trip, p50 | 7.70 [7.31–8.73] | 7.84 [7.63–7.85] |
| Debian local log catch-up | 403.3 [398.6–731.3] | 408.6 [402.3–558.9] |
| Debian HTTPS log catch-up | 4,090 [3,999–4,804] | 3,874 [3,493–4,404] |

## Follow-up

The Mac async Python handoff varied across runs. Seven additional matched rounds measured 98,880 [90,692–102,109] messages/s on 2.0.3 and 103,702 [77,451–106,527] on the candidate. The initial slowdown did not repeat.

## Published Python package

Three matched rounds on the Mac used `uvx` with the public PyPI packages. Each cold start used an empty cache over Wi-Fi. Cold times varied enough to leave the comparison unsettled.

| Startup, milliseconds | 2.0.3 | 2.0.4 |
|---|---:|---:|
| Cold | 2,401 [1,365–3,977] | 1,584 [1,562–6,339] |
| Warm | 64.7 [64.3–66.0] | 64.1 [62.9–65.1] |

## Coverage

The [benchmark catalog](catalog.json) records the archive checksum under `release-scorecard-2.0.4`. The comparison uses 2.0.3 (`f08a2588`) and the 2.0.4 candidate (`20d989ee`). Subsequent release work changed packaging, CI and documentation. The core, CLI, Python and benchmark sources stayed the same. The final Node package layout uses raw WebAssembly with normalized source paths. These measurements do not cover startup of the repackaged reader.

Both VMs ran on the Mac under VMware Fusion. Windows denied the baseline permission to save a connection in the SSH session. That excluded the HTTPS agent, log and MCP comparisons. The npm registry lacked 2.0.3 and the 2.0.4 release excludes npm. No comparison is reported for those cases.
