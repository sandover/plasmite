# Plasmite on a Raspberry Pi 2

On a Raspberry Pi 2, Plasmite 2.0.3 delivered **19,080 small JSON messages per second** in batches of 64. An M5 Pro Mac reached 702,119/s in the same test. Both machines handled 4,000 sensor readings per second and delivered five image-sized messages per second. The Pi took much longer to deliver each image.

## Test machine

On December 14, 2026, we ran the Linux ARMv7 preview on a physical Raspberry Pi 2 Model B Rev 1.1. It ran 32-bit Raspbian 13 (armhf), Linux 6.18.65+rpt-rpi-v7 and glibc 2.41. Linux reported 920 MiB of usable RAM. The 7.4 GiB SD card held a 6.9 GiB ext4 root partition. A MacBook Air supplied USB power. Before the trials, the Pi reported 37.9 °C and no throttling or undervoltage since boot.

These trials cover one board and card. They leave power loss, boot recovery and ARM64 hardware open. ARMv7 stays in preview.

## Pi 2 and M5 Pro at full speed

The fastest configuration on the Pi delivered about **19,000 small messages/s**. We used Plasmite 2.0.3 on both hosts and reused the [Mac release scorecard](scorecard-2.0.3.md) from the physical M5 Pro laptop (48 GiB, macOS 27.2.1, APFS). We matched the saved fixtures, message counts and verification work. Each cell shows the median and range of three rounds. These measurements include the OS, filesystem, runtimes and verification work on each host.

One writer sent 100,000 small JSON readings into a 64 MiB pool without a rate limit. An independent reader checked every sequence and payload. The clock stops once both finish. The CLI writer accepts a continuous stream of JSON lines. The paced CLI tests later in this report wait for each receipt before sending the next reading, which limits how fast the sender can go.

| Local feed and follow | Pi 2 messages/s | M5 Pro messages/s |
|---|---:|---:|
| Rust, one at a time | 6,050 [6,032–6,087] | 207,162 [202,712–210,621] |
| Rust, batches of 64 | 19,080 [18,901–19,082] | 702,119 [672,522–728,253] |
| CLI, piped JSON lines | 10,768 [10,662–11,042] | 924,918 [891,702–927,408] |

The Pi CLI writer finished its part at 15,224 readings/s [15,187–15,424] with a concurrent reader. The reader needed more time to finish checking the messages. In both Rust cases the reader finished by the time the writer exited. These rates describe the tested pipelines. Other batch sizes, message sizes and reader counts can change them.


## Delivery at a fixed rate

Both hosts delivered every scheduled message to every reader in these trials. The table shows milliseconds from the start of a write to the last reader checking the entire message. Each cell gives the median and range of three round p95s. Within a round, 95% of messages reached all readers within the p95 time. The clock excludes time waiting for the writer to start. The archived comparison also reports delay from the scheduled send time, which includes scheduling and queueing.

| Local workload | Pi 2 ms | M5 Pro ms |
|---|---:|---:|
| CLI, one waiting reader, 5 small readings/s | 1.627 [1.608–1.637] | 0.542 [0.533–0.554] |
| Four writers and four readers, 1,000 small messages/s total | 0.584 [0.581–0.584] | 0.092 [0.088–0.128] |
| Four device writers, one reader, 4,000 readings/s, 16 bytes of sensor data each | 1.438 [1.423–1.442] | 0.123 [0.123–0.147] |
| Same device workload with batched operations | 3.179 [3.082–3.261] | 0.238 [0.199–0.246] |
| One writer, 16 readers, five 16 KiB code changes/s | 10.738 [9.544–12.883] | 0.935 [0.790–1.114] |
| One writer and reader, five 769 KiB image-sized byte fields/s | 130.029 [129.503–143.382] | 4.467 [1.463–4.598] |

The first row uses the CLI. The others use Rust. At five images per second, the writer has 200 ms between sends. The Pi delivered all 45 images, but a 130 ms delivery leaves much less time for processing than the Mac does. This test moves bytes and checks their contents. It does no image processing.


## One write, one read, and catch-up

Each handoff writes one message and checks it before writing the next. Replay starts with a full set of messages already in the pool. A reader checks the sequence, tags and entire payload in both tests. The table gives messages per second, with the median and range of three rounds after warm-up. Each round uses 14,000 small messages, 2,400 medium texts or 96 large texts.

C led the small-message handoff on this Pi. C and Rust overlapped on small-message replay. Rust led both text sizes for both operations. Python used the native extension and outpaced C on text in these loops. The C example exports and parses JSON to check it. Each language pays for its own decoding and verification work, so these results apply to the example programs. We did not measure Go or Node on the Pi.

| Language | Payload | Operation | Pi 2 per second | M5 Pro per second |
|---|---|---|---:|---:|
| C | Small JSON | handoff | 4,934 [4,931–4,992] | 257,239 [255,246–259,418] |
| C | Small JSON | replay | 16,680 [16,485–16,770] | 1,292,109 [1,273,769–1,295,337] |
| C | 16 KiB text | handoff | 527 [525–528] | 49,802 [49,389–50,248] |
| C | 16 KiB text | replay | 1,214 [1,213–1,217] | 106,980 [106,605–109,210] |
| C | 256 KiB UTF-8 text | handoff | 33 [33–33] | 2,472 [2,469–2,481] |
| C | 256 KiB UTF-8 text | replay | 68 [67–68] | 6,667 [6,663–6,691] |
| Python | Small JSON | handoff | 2,344 [2,325–2,369] | 155,691 [148,733–160,044] |
| Python | Small JSON | replay | 7,254 [7,141–7,269] | 586,128 [584,093–593,868] |
| Python | 16 KiB text | handoff | 590 [584–595] | 55,430 [52,912–55,485] |
| Python | 16 KiB text | replay | 1,341 [1,312–1,347] | 118,427 [102,564–118,857] |
| Python | 256 KiB UTF-8 text | handoff | 36 [36–36] | 3,088 [3,057–3,092] |
| Python | 256 KiB UTF-8 text | replay | 77 [77–77] | 6,760 [6,628–6,953] |
| Rust | Small JSON | handoff | 4,528 [4,472–4,557] | 230,749 [230,747–231,560] |
| Rust | Small JSON | replay | 16,498 [16,270–16,527] | 1,056,145 [1,019,495–1,097,182] |
| Rust | 16 KiB text | handoff | 746 [746–748] | 59,335 [59,013–59,693] |
| Rust | 16 KiB text | replay | 1,708 [1,695–1,714] | 134,594 [134,407–138,854] |
| Rust | 256 KiB UTF-8 text | handoff | 45 [45–46] | 4,670 [4,583–4,676] |
| Rust | 256 KiB UTF-8 text | replay | 100 [100–101] | 10,059 [9,708–10,075] |

## Python and CLI with JSON pipes

The 2.0.3 test controller sent a JSON line to a writer and waited for the receipt and a separate reader’s output. It checked the sequence and payload before sending the next line. Each pair stayed open. Python used the native extension and standard JSON module. The CLI returned complete message envelopes and Python returned sequence and data. Throughput includes the controller. CPU time sums the writer and reader only. The table gives the median and range of three rounds with alternating order after one warm-up message.

| Payload and count | Python messages/s | CLI messages/s | Python CPU ms/message | CLI CPU ms/message |
|---|---:|---:|---:|---:|
| Small JSON, 3,000 | 1,016 [1,004–1,026] | 1,816 [1,798–1,820] | 1.16 [1.15–1.18] | 0.46 [0.45–0.46] |
| 16 KiB text, 420 | 240 [229–248] | 296 [288–300] | 3.93 [3.79–4.10] | 2.76 [2.71–2.79] |
| 256 KiB text, 30 | 11.3 [10.9–11.5] | 15.9 [15.3–16.0] | 65.33 [64.67–68.00] | 41.00 [41.00–41.33] |

Restore the `python-cli` dataset and point `run.sh` at the ARMv7 SDK and the Python and scripts directories from the scorecard language harness. CPU time alone cannot establish power draw.

## CPU, memory and storage at 100 readings per second

We ran a writer and follower as separate processes with Plasmite 2.0.3. Both used JSON pipes. The Python programs used CPython 3.13.5 with the native extension. A separate controller paced and checked 1,000 small readings per trial. We excluded the controller from CPU and memory figures. Linux reported process CPU time in 10 ms ticks and resident memory at the end of each ten-second interval. Shared pages can count toward both processes. Values give medians and ranges across three alternating rounds.

| Pair | Combined CPU, % of one core | Writer MiB | Reader MiB |
|---|---:|---:|---:|
| CLI | 8.0 [7.9–8.0] | 6.66 [6.54–6.66] | 6.18 [6.06–6.18] |
| Python | 17.3 [17.1–17.5] | 16.09 [15.99–16.10] | 16.47 [16.41–16.50] |

Neither pair accumulated a CPU tick during five seconds of waiting after warm-up. After 6,000 CLI writes, all three 1 MiB pools held readings 2,832 through 6,000. The Pi reported no throttling or undervoltage. We did not measure watts. Restore the `resource-cost` dataset and adjust the SDK and Python paths in `run.sh` to repeat the test.

## Release checks

We checked the published ARMv7 archive checksums for [2.0.3](https://github.com/sandover/plasmite/releases/tag/v2.0.3) (`f08a2588`) and [2.0.2](https://github.com/sandover/plasmite/releases/tag/v2.0.2) (`1dd61ae9`). On 2.0.3, both CLI names and the shared library used the 32-bit ARM hard-float ABI. The CLI returned all 450 receipts. After the 64 KiB pool wrapped, it held messages 394–450 and reported a gap for an expired sequence. A follower resumed after 449, read 450 and received 451 from another process. A C program compiled on the Pi linked the packaged library and fetched from that pool.

## Local CLI measurements

We alternated release order for three rounds per case. Each range shows the minimum and maximum around the median. Counts sum all three trials. The benchmark queues readings on a fixed schedule. A rejection means the sender queue filled before the CLI could accept that reading. Readers verified every committed message. Rates include time to drain the queue. The 100 ms column uses a reporting threshold we chose to show backlog. The p99 column gives the time from the scheduled send until the reader checked 99% of delivered readings.

### Quiet CLI readers

We sampled the CLI processes over ten seconds, then checked that each follower received a new reading. One reader accumulated no measurable CPU ticks. At 16 readers the CPU ranges overlap. Resident memory (RSS) includes shared pages, so adding the figures would overstate private memory.

| Readers | Build | % of one core | RSS per reader, MiB | Peak RSS per reader, MiB | Wake checks |
|---:|---|---:|---:|---:|---:|
| 1 | 2.0.2 | 0.00 [0.00–0.00] | 6.14 [6.14–6.14] | 6.14 [6.14–6.14] | 3/3 |
| 1 | 2.0.3 | 0.00 [0.00–0.00] | 5.76 [5.76–5.76] | 5.76 [5.76–5.76] | 3/3 |
| 16 | 2.0.2 | 0.30 [0.10–0.60] | 6.14 [6.11–6.14] | 6.14 [6.11–6.14] | 48/48 |
| 16 | 2.0.3 | 0.50 [0.30–0.60] | 5.76 [5.66–5.76] | 5.76 [5.66–5.76] | 48/48 |

### Sustained local delivery

One writer and one reader, small JSON, 64 MiB pool, 20-second offered windows. The 1,000/s trials followed the main sweep as a separate matched run.

| Offered/s | Build | Durability | Verified/s | Rejected / offered | Missed / committed | Checked within 100 ms / offered | Schedule-to-check p99, ms |
|---:|---|---|---:|---:|---:|---:|---:|
| 500 | 2.0.2 | fast | 500.0 [500.0–500.0] | 0 / 30,000 | 0 / 30,000 | 30,000 / 30,000 | 1.61 [1.58–1.64] |
| 500 | 2.0.3 | fast | 500.0 [500.0–500.0] | 0 / 30,000 | 0 / 30,000 | 30,000 / 30,000 | 1.64 [1.63–1.68] |
| 1,000 | 2.0.2 | fast | 1,000.0 [999.9–1,000.0] | 0 / 60,000 | 0 / 60,000 | 60,000 / 60,000 | 2.42 [2.36–2.60] |
| 1,000 | 2.0.3 | fast | 1,000.0 [819.3–1,000.0] | 1,302 / 60,000 | 0 / 58,698 | 57,673 / 60,000 | 2.66 [2.48–4,276.62] |
| 2,000 | 2.0.2 | fast | 1,224.7 [1,218.2–1,252.6] | 43,344 / 120,000 | 0 / 76,656 | 1,038 / 120,000 | 1,058.22 [843.35–1,525.72] |
| 2,000 | 2.0.3 | fast | 1,214.1 [1,184.2–1,216.9] | 44,902 / 120,000 | 0 / 75,098 | 967 / 120,000 | 875.14 [871.06–1,025.34] |
| 5,000 | 2.0.2 | fast | 1,189.1 [1,133.4–1,192.0] | 227,059 / 300,000 | 0 / 72,941 | 476 / 300,000 | 885.36 [885.12–1,850.01] |
| 5,000 | 2.0.3 | fast | 1,163.4 [1,153.9–1,177.3] | 227,426 / 300,000 | 0 / 72,574 | 467 / 300,000 | 914.20 [898.65–1,079.80] |

At 1,000/s, one 2.0.3 trial took 4.28 seconds to return a single write receipt. The sender rejected 1,302 readings during that trial. The trace leaves the cause open. The two other rounds kept up. At 2,000/s and above, neither build sustained the offered rate. These limits apply to the whole CLI pipeline, including the Python driver.

### Fast and explicit flush on SD storage

One writer and one reader, small JSON, 8 MiB pool, six-second offered windows. Each flush requests the release's explicit durability mode for one write.

| Offered/s | Build | Durability | Verified/s | Rejected / offered | Missed / committed | Checked within 100 ms / offered | Schedule-to-check p99, ms |
|---:|---|---|---:|---:|---:|---:|---:|
| 50 | 2.0.2 | fast | 50.0 [50.0–50.0] | 0 / 900 | 0 / 900 | 900 / 900 | 2.01 [1.95–2.04] |
| 50 | 2.0.2 | flush | 50.0 [50.0–50.0] | 0 / 900 | 0 / 900 | 900 / 900 | 28.41 [21.27–31.63] |
| 50 | 2.0.3 | fast | 50.0 [50.0–50.0] | 0 / 900 | 0 / 900 | 900 / 900 | 1.93 [1.91–1.99] |
| 50 | 2.0.3 | flush | 50.0 [48.7–50.0] | 0 / 900 | 0 / 900 | 896 / 900 | 20.34 [20.01–174.04] |
| 500 | 2.0.2 | fast | 500.0 [500.0–500.0] | 0 / 9,000 | 0 / 9,000 | 9,000 / 9,000 | 1.55 [1.50–1.56] |
| 500 | 2.0.2 | flush | 192.1 [191.1–192.5] | 2,491 / 9,000 | 0 / 6,509 | 74 / 9,000 | 5,350.17 [5,316.07–5,379.88] |
| 500 | 2.0.3 | fast | 500.0 [500.0–500.0] | 0 / 9,000 | 0 / 9,000 | 9,000 / 9,000 | 1.59 [1.56–1.60] |
| 500 | 2.0.3 | flush | 190.9 [188.3–192.4] | 2,524 / 9,000 | 0 / 6,476 | 93 / 9,000 | 5,390.94 [5,361.79–5,454.05] |


## Physical Wi-Fi link

The Mac ran a CLI writer and follower against a 2.0.3 Pi server over Wi-Fi. Both endpoints ran 2.0.3. Each round offered three seconds of readings and allowed time to drain the queue. We alternated transport order across three rounds. We checked payloads and sequence numbers, then fetched the pool over HTTPS to check what reached storage.

The table gives the median and range of the three round p95s in milliseconds. Each p95 marks the time within which 95% of live deliveries arrived. The Mac used one monotonic clock. The first timing starts at the scheduled send time and includes writer backlog. The second starts when the worker begins the feed. Both end when the Mac reader receives the message. Neither measures one-way network latency.

| Payload and offered rate | Transport | Live / sent | Stored | From schedule (ms) | From feed (ms) |
|---|---|---:|---:|---:|---:|
| Small JSON, 100/s | HTTPS | 900/900 | 900 | 4,503 (4,262–4,534) | 88 (87–89) |
| Small JSON, 100/s | UDP | 900/900 | 900 | 103 (97–115) | 101 (95–113) |
| 62 KiB string in JSON, 5/s | HTTPS | 45/45 | 45 | 419 (392–420) | 417 (391–419) |
| 62 KiB string in JSON, 5/s | UDP | 43/45 | 45 | 299 (280–504) | 294 (277–499) |

The HTTPS writer waited for each receipt and fell behind at 100/s. The UDP writer submitted each datagram without waiting. The large UDP follower missed one message in each of the first two rounds despite a one-second drain period. Both messages reached the pool. We saw no duplicates or reordering. For a consumer that needs every reading, use a retained read to recover gaps.

## ARMv7 CPU profile and optimization trial

We compared a source build of 2.0.3 (`f08a2588`) with the same build plus two changes in [text_pool.rs](../../src/core/text_pool.rs). The earlier scorecard and Python and CLI tables describe the release. This experiment uses Rust programs on the same Pi. We left the installed release untouched.

On this ARMv7 board, the software checksum loop processes one byte at a time. Linux perf sampled the single writer at 799 Hz in user mode. Encoding the pool control record took 9.39% of samples, publishing records took 8.99%, and loading the two controls took 7.37%. Instruction samples in the encoder concentrated on the checksum table lookup and the shifts between bytes. Single writes also format fixed-width decimal fields for sequence numbers, offsets and lengths.

The candidate uses four independent table lookups per four bytes. It reuses the table generator from the ARM64 implementation and adds 3 KiB of lookup data to the software path. It fills decimal fields with zeros and converts only the significant digits. Both changes preserve the file format. The paired trials measure the combined effect.

### Throughput and CPU time

Each cell gives the median and range across three rounds with alternating build order. CPU time sums user and kernel time across child processes, in microseconds per message. Live tests include pool setup and shutdown in CPU accounting. The throughput clock covers the producer and the last checked delivery. Separate writes and replay time the full driver process. All runs used 64 MiB pools on ext4, default fast durability and full sequence and payload checks.

Live trials used 100,000 messages per round. Separate write and replay trials used 30,000 small messages, 1,024 texts or 96 binary fields. The original build read both pools of 100,000 candidate writes and the candidate read 5,000 original writes. The Pi reported no throttling before or after the timed runs.

| Messages per second | 2.0.3 | Candidate | Change |
|---|---:|---:|---:|
| Small JSON, live | 6,049.9 [6,031.0–6,068.4] | 6,629.0 [6,610.9–6,633.7] | +9.6% |
| Small JSON, live batches of 64 | 19,080.2 [18,721.6–19,080.2] | 20,244.3 [20,243.6–20,244.6] | +6.1% |
| Small JSON, write | 8,492.5 [8,472.0–8,596.2] | 9,466.9 [9,460.0–9,671.8] | +11.5% |
| Small JSON, replay | 20,388.4 [20,331.1–20,634.3] | 21,579.0 [21,296.2–21,645.2] | +5.8% |
| 16 KiB text, write | 1,422.5 [1,399.3–1,427.1] | 1,624.9 [1,612.8–1,672.9] | +14.2% |
| 16 KiB text, replay | 1,623.6 [1,612.9–1,624.7] | 1,890.5 [1,882.5–1,892.7] | +16.4% |
| 192 KiB bytes, write | 64.8 [64.6–65.6] | 71.0 [70.9–71.9] | +9.5% |
| 192 KiB bytes, replay | 73.2 [72.5–73.5] | 81.1 [80.6–81.1] | +10.8% |

| CPU microseconds per message | 2.0.3 | Candidate | Change |
|---|---:|---:|---:|
| Small JSON, live | 272.4 [271.8–272.7] | 255.5 [255.5–256.0] | -6.2% |
| Small JSON, live batches of 64 | 111.5 [111.0–112.2] | 106.8 [106.3–107.0] | -4.2% |
| Small JSON, write | 117.7 [116.2–118.0] | 105.5 [103.3–105.6] | -10.3% |
| Small JSON, replay | 49.0 [48.4–49.1] | 46.3 [46.2–46.9] | -5.5% |
| 16 KiB text, write | 701.6 [697.9–713.1] | 613.8 [596.5–618.7] | -12.5% |
| 16 KiB text, replay | 614.7 [614.3–616.9] | 527.8 [527.1–529.8] | -14.1% |
| 192 KiB bytes, write | 15,415.8 [15,230.4–15,458.2] | 14,069.3 [13,899.8–14,077.3] | -8.7% |
| 192 KiB bytes, replay | 13,631.8 [13,594.9–13,772.0] | 12,310.5 [12,305.0–12,389.8] | -9.7% |

### Remaining costs

Control encoding fell from 9.39% to 4.27% of user-mode samples for the single writer. Memory copies accounted for 7.89% and decimal parsing for 6.94% in the candidate. In the batch writer, memory copies accounted for 7.26%, JSON parsing for 6.15%, and allocation and deallocation together for 7.67%. These shares show where to investigate. They do not establish how much work a change could eliminate.

A separate system-call trace of 1,000 single writes counted 2,002 file lock calls, 1,009 file metadata checks and 1,000 reader wake calls. These cover writer serialization, detection of a replaced pool and reader notification. Batching shares those costs across messages. This patch keeps all three behaviors.

Restore the `cpu-profile` dataset in the [benchmark catalog](catalog.json) for sample reports, worker checksums, source patch, reproduction instructions and raw trials. The counters measure CPU time. We did not measure energy or rerun the Python and CLI workloads with this candidate.

## ARMv7 hot path follow-up

With batches of 64, live throughput rose from 19,838 to 25,091 messages/s (+26.5%). CPU time fell 17.7% per message. Single-message delivery gained 8.2% and used 11.3% less CPU.

**Previous** means the checksum and decimal formatting candidate from the first trial. **Combined** adds four changes to that build. Both use the 2.0.3 Rust driver. These results cover local Rust calls only. We did not measure watts or run new CLI or Python trials.

- Readers keep the message body in its original buffer. Objects with up to four unique keys skip the temporary hash table for duplicate detection.
- The pool reuses the header it validated when choosing the active control block. The decimal parser skips groups of four leading zeros.
- Unix readers reuse the open file’s device and inode numbers when checking for a replacement at the path.
- Local Rust writers that return only a receipt skip building a read snapshot. They still check JSON and byte fields before appending.

We repeated the same eight workloads on the same Pi with three alternating pairs per workload. Each cell shows the median [minimum–maximum]. The live reader checked every sequence and payload. CPU time includes both live processes and their setup and shutdown.

| Messages per second | Previous | Combined | Change |
|---|---:|---:|---:|
| Small JSON, live | 6,588.8 [6,588.7–6,608.0] | 7,131.4 [7,006.0–7,157.1] | +8.2% |
| Small JSON, live batches of 64 | 19,837.9 [19,779.9–20,036.1] | 25,091.2 [25,089.4–25,411.4] | +26.5% |
| Small JSON, write | 9,584.3 [9,336.6–9,682.2] | 10,485.3 [10,440.8–10,540.5] | +9.4% |
| Small JSON, replay | 21,504.0 [21,119.8–21,613.1] | 26,359.5 [26,260.8–26,418.8] | +22.6% |
| 16 KiB text, write | 1,661.7 [1,607.7–1,668.5] | 1,704.6 [1,642.7–1,704.7] | +2.6% |
| 16 KiB text, replay | 1,895.4 [1,889.9–1,905.3] | 2,003.3 [2,003.1–2,010.3] | +5.7% |
| 192 KiB bytes, write | 72.0 [70.8–72.0] | 72.2 [71.6–72.5] | +0.4% |
| 192 KiB bytes, replay | 80.5 [80.3–81.5] | 83.5 [47.1–83.9] | +3.7% |

| CPU microseconds per message | Previous | Combined | Change |
|---|---:|---:|---:|
| Small JSON, live | 256.9 [256.6–257.9] | 228.0 [227.7–231.5] | -11.3% |
| Small JSON, live batches of 64 | 107.7 [107.0–108.1] | 88.6 [88.3–89.2] | -17.7% |
| Small JSON, write | 104.1 [103.1–107.0] | 95.2 [94.6–95.5] | -8.5% |
| Small JSON, replay | 46.4 [46.2–47.3] | 37.9 [37.8–38.0] | -18.4% |
| 16 KiB text, write | 597.8 [595.9–619.8] | 585.4 [585.3–607.5] | -2.1% |
| 16 KiB text, replay | 526.0 [523.8–527.8] | 498.0 [496.4–498.1] | -5.3% |
| 192 KiB bytes, write | 13,875.7 [13,873.5–14,108.0] | 13,818.9 [13,770.5–13,948.9] | -0.4% |
| 192 KiB bytes, replay | 12,396.4 [12,251.1–12,430.4] | 11,958.4 [11,901.5–12,267.0] | -3.5% |

One binary replay dropped to 47.1 messages/s. Three more pairs gave 80.4 [80.3–81.3] versus 83.3 [83.1–83.7] messages/s. Binary write throughput changed by +0.4% in the first comparison and −0.4% in the repeat. The Pi reported no throttling before or after the main trials.

### Which changes mattered?

- **Small objects.** In three 15,000-message pairs, skipping the hash table raised median replay from 21,403 [21,291–21,458] to 26,142 [26,109–26,172] messages/s. CPU fell from 46.65 [46.52–46.90] to 38.17 [38.13–38.23] µs/message.
- **Receipt writes.** Skipping the snapshot raised median writes from 9,590 [9,574–9,598] to 10,646 [10,302–10,647] messages/s. CPU fell from 104.14 [103.68–104.31] to 93.79 [93.76–96.88] µs/message.
- **System calls.** A probe that checked the pool path 1,000 times cut file metadata calls from 2,007 to 1,007. A real replay of 1,000 messages saved just one call (15 to 14). Both builds made 2,002 file lock calls, 1,009 metadata checks and 1,000 reader wake calls for 1,000 single writes. Batches of 64 reduced those counts to 34, 25 and 16.

In the combined batch writer, publishing records took 9.03% of user-mode CPU samples, JSON parsing 6.84% and memory copies 6.67%. On replay, parsing took 6.48% and copies 6.25%. The profiles include driver work such as payload checks.

The previous build verified two pools of 100,000 combined writes. The combined build verified 5,000 previous writes. Restore the [catalog](catalog.json) dataset `raspberry-pi-2 hot-path` for the patches, raw samples, build hashes and reproduction commands.

## Python and CLI preview for 2.0.4

We ran the Python and CLI JSON pipe workloads on the Pi 2 again. The first preview applies the Rust hot path changes to 2.0.3. The second also computes the largest record prefix from its fixed width, formats timestamps with integer nanoseconds, recognizes the exact empty metadata prefix and writes JSON values directly into the message buffer. The CLI still checks integer tokens before a JSON parser can round them. Neither preview represents a released build.

Each cell gives the median [minimum–maximum] of three runs, or six for Python text. We rotated the three builds so each ran first, second and third once. The CPU and memory tests alternate 2.0.3 and the second preview. The Python native extension stayed the same. Each Python process loaded the matching shared library.

| Messages/s | 2.0.3 | First preview | Second preview | Change vs 2.0.3 |
|---|---:|---:|---:|---:|
| Small JSON, Python | 991.1 [987.3–993.5] | 1,068.1 [1,063.4–1,080.4] | 1,121.4 [1,111.6–1,122.7] | +13.1% |
| Small JSON, CLI | 1,738.8 [1,730.0–1,748.4] | 1,923.0 [1,899.9–1,936.5] | 2,071.8 [1,942.7–2,086.8] | +19.2% |
| 16 KiB text, Python | 241.7 [234.7–250.4] | 264.1 [248.0–267.1] | 250.0 [244.3–271.6] | +3.4% |
| 16 KiB text, CLI | 279.3 [271.3–284.5] | 300.8 [300.5–313.6] | 360.1 [351.8–364.3] | +28.9% |
| 256 KiB text, Python | 11.2 [10.9–12.0] | 12.7 [11.6–13.0] | 11.8 [11.2–12.4] | +5.5% |
| 256 KiB text, CLI | 16.0 [15.9–16.3] | 16.9 [16.8–17.1] | 17.9 [17.8–18.4] | +11.8% |

| At 100 messages/s | CPU, % of one core | Writer MiB | Reader MiB |
|---|---:|---:|---:|
| Python, 2.0.3 | 17.5 [17.4–19.0] | 16.05 [16.04–16.27] | 16.54 [16.44–16.57] |
| Python, second preview | 16.8 [16.2–16.8] | 16.13 [16.05–16.21] | 16.32 [16.23–16.35] |
| CLI, 2.0.3 | 8.3 [8.2–8.6] | 6.61 [6.61–6.61] | 6.12 [6.11–6.12] |
| CLI, second preview | 6.7 [6.6–6.8] | 6.80 [6.80–6.83] | 6.45 [6.38–6.51] |

We repeated the Python text comparisons in the three remaining build orders. The table includes all six runs for those two rows. At 16 KiB the second preview went from 244.8 versus 247.4 messages/s in the original set to 270.7 versus 235.2 in the repeat. At 256 KiB it went from 11.4 versus 11.6 to 11.9 versus 11.0. The medians for both sizes fell below the first preview, and the ranges overlap. These trials do not establish a consistent Python text gain.

At 100 small messages/s, the second preview used 19% less CPU for the CLI pair and 4% less for Python than 2.0.3. Each CLI process used about 0.2–0.3 MiB more resident memory. Neither pair accumulated a CPU tick during the five-second wait. The Pi reported no throttling. We did not measure power draw.

For 16 KiB text, JSON parsing took 43.7% of the second preview CLI reader’s user CPU samples and the checksum took 18.4%. The Python reader spent 13.5% on the parser and 5.4% on the checksum. These shares include application work and do not predict speedups. Restore the [catalog](catalog.json) dataset `raspberry-pi-2 preview-2.0.4` for the source patches, sample reports, build hashes and trial scripts.

## SD card writes and interrupted connections

On December 15, 2026 we tested the second 2.0.4 preview on the same Pi 2. The [catalog](catalog.json) dataset `raspberry-pi-2 resilience` contains the scripts, hashes, traces and [crash simulation results](../validation/plaintext-recovery.md#raspberry-pi-2-wrap-padding).

### SD card traffic

For 64-byte readings with flush durability, sending 16 lines before waiting for receipts cut card traffic by 83% in an 8 MiB pool. The CLI can split a group into multiple commits. Applications that need a receipt before sending the next reading cannot use this grouping.

We measured the change in [Linux sectors written](https://docs.kernel.org/block/stat.html) on the entire SD card, at 512 bytes per sector. This includes filesystem overhead and unrelated writes. It cannot measure the flash controller’s internal writes or predict card life. Three two-second idle windows recorded 0, 0 and 77,824 bytes. We made no background adjustment.

Each row gives the median [minimum–maximum] of three bursts with rotating order. The writer sent 128 small objects, 64 medium objects or 16 large objects. Group size counts JSON lines sent before reading receipts. We warmed each 8 MiB pool with one record and each 64 KiB pool with 256 to force wraparound. We checked every receipt and fetched the retained range to verify sequences and payloads. We synced the filesystem before and after each burst. Card traffic includes the final sync. Elapsed time ends at the last receipt, before that sync. Fast receipts do not promise persistence.

| JSON bytes | Wrapped | Durability | Group | Card bytes/message | Card/input | Burst ms |
|---:|---|---|---:|---:|---:|---:|
| 64 | no | fast | 1 | 512 [512–512] | 8.00× | 69 [57–70] |
| 64 | no | flush | 1 | 8,608 [8,608–8,608] | 134.50× | 590 [589–607] |
| 64 | no | flush | 16 | 1,504 [1,504–1,504] | 23.50× | 97 [92–114] |
| 64 | yes | fast | 1 | 480 [480–480] | 7.50× | 63 [51–64] |
| 64 | yes | flush | 1 | 8,320 [8,320–8,320] | 130.00× | 3,596 [3,586–3,606] |
| 64 | yes | flush | 16 | 1,504 [1,504–1,504] | 23.50× | 973 [930–1,384] |
| 16,384 | no | fast | 1 | 17,024 [17,024–17,024] | 1.04× | 142 [138–150] |
| 16,384 | no | flush | 1 | 25,152 [25,152–25,152] | 1.54× | 500 [500–536] |
| 262,144 | no | fast | 1 | 263,936 [263,936–263,936] | 1.01× | 337 [336–341] |
| 262,144 | no | flush | 1 | 271,872 [271,872–271,872] | 1.04× | 792 [791–818] |

### Why some flushes took 400 ms

**For individual flush receipts on this card, start with an 8 MiB pool.** The 3.60 s and 0.59 s bursts above changed two things at once, pool size and whether the writer had wrapped. Holding size constant, even a fresh 64 KiB pool stalled. A full 8 MiB pool stayed fast in the same test.

We timed each 64-byte JSON line from send to receipt, with one outstanding write. Fresh pools started with two records. Full pools had already overwritten the oldest record. We reversed the order in the middle of three rounds, checked every receipt and read back the retained sequences and payloads. Each timing column gives the median [minimum–maximum] of three 96-write trials. Counts and maxima cover all three trials. Traced runs are separate.

| Pool | Start | Median ms | Mean ms | Over 100 ms | Max ms |
|---|---|---:|---:|---:|---:|
| 64 KiB | Fresh | 4.0 [3.9–4.3] | 61.0 [57.3–61.5] | 38/288 | 435.7 |
| 64 KiB | Full | 3.9 [3.9–4.0] | 30.4 [30.0–30.4] | 18/288 | 425.2 |
| 8 MiB | Fresh | 4.1 [4.0–4.4] | 4.5 [4.3–5.0] | 0/288 | 23.1 |
| 8 MiB | Full | 4.1 [4.1–4.5] | 5.0 [4.6–5.3] | 0/288 | 24.4 |

We repeated the fresh-pool test with the 2.0.3 default of 1 MiB and two larger sizes in the same rotation. Larger pools stalled less often. Even the largest had a 630 ms pause.

| Pool | Median ms | Mean ms | Over 100 ms | Max ms |
|---|---:|---:|---:|---:|
| 1 MiB | 4.1 [3.9–6.4] | 61.1 [46.9–61.4] | 34/288 | 655.7 |
| 4 MiB | 4.1 [4.1–5.6] | 21.6 [4.8–56.9] | 15/288 | 636.8 |
| 8 MiB | 4.6 [4.4–5.5] | 9.8 [4.7–21.6] | 4/288 | 630.3 |

Linux spent the long pauses inside `msync(MS_SYNC)`. Without Plasmite, we dirtied the same two regions in ordinary mapped files and timed just Python’s `mmap.flush()`. At 64 KiB, 76 of 288 flushes exceeded 100 ms. At 8 MiB, none did. Shrinking an open 8 MiB file to 64 KiB brought stalls back (6/96), and some persisted after growing it again (3/96). File size alone cannot predict latency. These tests isolate a delay in the storage stack but cannot separate ext4, the kernel and the card controller.

The [catalog](catalog.json) dataset `raspberry-pi-2 flush-follow` contains the December 15 follow-up runs on the second preview with the wrap padding fix, including intermediate sizes, traces, ordinary-file controls and the Python reader tests below.

### Choosing a pool size

**New pools default to 4 MiB, up from 1 MiB in 2.0.3. For individual flush receipts on this Pi, start at 8 MiB.** Every pool allocated its full size at creation on both machines. Larger pools took longer to create, with no consistent gain in ordinary feed or fetch times. Moving from 1 to 8 MiB reduced average flush time on the Pi and increased it on the Mac.

On December 15 we tested released 2.0.3 on the Pi 2 and M5 Pro Mac. Each trial created a pool, piped 2,048 untagged 64-byte JSON objects through a single CLI writer at default durability, then used a second writer for one warm-up flush and 96 individually timed flush receipts. A single fetch read all 2,145 records. We checked every receipt, sequence and payload. Create, feed and fetch include CLI startup. Flush measures one line through its receipt. The three rounds used ascending, descending and mixed size order.

Values are medians [minimum–maximum] across rounds. Flush columns summarize each round’s mean in milliseconds. Slow counts cover all 288 timed receipts per size on the Pi. None exceeded 100 ms on the Mac.

| MiB | Pi create ms | Mac create ms | Pi flush ms | Mac flush ms | Pi over 100 ms |
|---:|---:|---:|---:|---:|---:|
| 1 | 29 [24–33] | 11 [11–13] | 47.82 [47.80–48.33] | 0.18 [0.16–0.26] | 33 |
| 2 | 29 [29–35] | 13 [9–16] | 48.00 [47.51–48.40] | 0.19 [0.17–0.21] | 33 |
| 4 | 39 [39–40] | 14 [13–16] | 4.53 [4.49–4.83] | 0.23 [0.22–0.23] | 0 |
| 8 | 60 [60–63] | 18 [17–20] | 5.23 [4.67–6.12] | 0.34 [0.29–0.42] | 0 |
| 16 | 102 [102–121] | 21 [18–22] | 4.72 [4.42–5.22] | 0.34 [0.33–0.50] | 0 |
| 32 | 186 [186–219] | 32 [27–34] | 5.05 [4.43–5.25] | 0.79 [0.56–1.51] | 0 |
| 64 | 356 [355–357] | 55 [51–71] | 4.95 [4.71–5.08] | 1.11 [0.87–2.28] | 0 |

The 4 MiB pool did well here. In the separate fresh-pool preview test above, 4 MiB had 15 slow receipts versus 4 at 8 MiB. The build and amount written before timing differed. We favor 8 MiB as a starting point across both workloads. Neither test establishes a threshold for other cards.

| Host | MiB | Feed ms | Fetch ms | Peak writer RSS, MiB | Peak reader RSS, MiB |
|---|---:|---:|---:|---:|---:|
| Pi | 1 | 131 [131–162] | 102 [86–109] | 7.04 [7.04–7.04] | 5.91 [5.91–5.91] |
| Pi | 8 | 134 [130–141] | 95 [95–103] | 7.05 [7.05–7.05] | 6.04 [6.04–6.04] |
| Mac | 1 | 13.7 [13.1–14.3] | 9.9 [9.9–16.9] | 6.31 [6.28–6.33] | 5.36 [5.31–5.36] |
| Mac | 8 | 14.9 [10.8–15.0] | 10.6 [10.6–12.0] | 6.30 [6.30–6.31] | 5.34 [5.33–5.36] |

Resident set size (RSS) covers the CLI process for this fixed workload. On the Pi a separate launcher measured 2,048 writes and reads per trial to exclude the Python runner’s memory. A reader scanning an entire large pool may touch more pages.

In a separate wrap check on the Pi, 1, 4 and 8 MiB retained [3,172, 12,852 and 25,756 records](../devices.md#retention-and-recovery) after 5,000, 20,000 and 40,000 writes respectively. Starting at the oldest retained sequence returned the complete suffix. Starting one record earlier returned `RetentionGap` and no records in all three cases. The [catalog](catalog.json) dataset `raspberry-pi-2 pool-sizes` contains the scripts, hashes, full timings and gap checks.

### Resuming a Wi-Fi reader

Save the last **contiguous** sequence you processed. After an interruption, resume with `--after` that sequence. A UDP reader that sees 12 after 1 must keep its checkpoint at 1 until it fills the gap. Handle duplicates if you already acted on 12. If the pool has overwritten a missing record, [handle the retention gap](../cli.md).

A 2.0.3 Mac CLI followed a temporary Pi pool over Wi-Fi through a local relay. After the reader verified sequence 1, the relay closed the HTTPS connection or discarded UDP traffic for two seconds. A separate SSH channel wrote 2–11 on the Pi during the interruption, then 12 after it. We alternated transport order across three rounds. The Wi-Fi radios stayed connected.

| Test | Live result | Fresh fetch with `--after 1` |
|---|---|---|
| HTTPS disconnect, three trials | Follower exited 8 each time | 2–12 in order each time |
| UDP loss for two seconds, three trials | Follower stayed open and delivered 12 only | 2–12 in order each time |
| UDP loss for 34 seconds, one trial | Follower exited 8 after losing contact | 2–12 in order |

We checked every replayed payload against the original and compared each sequence list with an independent HTTPS fetch. The long UDP trial used the build with the wrap fix. The relay tested stream interruption and packet loss while the server continued writing. It did not test Wi-Fi reassociation or a new IP address.

The [Python reconnect example](../cookbook.md#reconnect-a-python-reader) handled the same two-second interruption in three HTTPS and three UDP trials. Each trial delivered 1–17 in order, once each, with payloads checked against an independent fetch after sequence 1. HTTPS retried four times per trial. UDP lost ten messages per trial and switched to HTTPS. In one trial we withheld 12 until the reader recovered 2, so only a UDP progress update could reveal the missing tail.

In two more trials, we wrote through sequence 320 during the outage in a 64 KiB pool. Both readers stopped with `RetentionGapError` after 1 and delivered nothing past the gap.

## Repeat the measurements

Use a dedicated directory on the SD card. Follow the [archive instructions](../record/distribution.md#raspberry-pi-and-linux-armv7) and verify the checksum before running each binary. Use `ssh -o BatchMode=yes pi uname -a` to confirm access if the Mac has the `pi` SSH alias.

Restore the [catalog](catalog.json) datasets for the scripts and raw results. The scorecard subset includes the ARMv7 driver build instructions, Pi traces and comparison scripts. Its README explains how to compare against the archived Mac release results.

```sh
uv run --no-project python scripts/benchmark_catalog.py restore raspberry-pi-2 trials /tmp/pi-trials
uv run --no-project python scripts/benchmark_catalog.py restore raspberry-pi-2 scorecard /tmp/pi-scorecard
```

The restored `release/README.md` gives the checksum and native smoke command. Copy `local/harness` to the Pi. From the parent of the two release directories on the Pi, run the following with a fresh output directory.

```sh
bash harness/run.sh "$PWD/results" "$PWD/pools" "$PWD/release-2.0.2/bin" "$PWD/release-2.0.3/bin"
```

For the 1,000/s follow-up, use the same harness with the paths in `local/analysis/run_follow_up.sh` adjusted to your test directory.

Run [bench_wifi.py](../../scripts/bench_wifi.py) from the Mac on a trusted private IPv4 network. The SSH session starts a temporary server with authenticated HTTPS and unauthenticated UDP for synthetic data. Set `PI_CLI` to the absolute path of the Pi binary and `MAC_CLI_DIR` to the local release bin directory.

```sh
revision=$(git rev-parse 'v2.0.3^{commit}')
uv run --no-project python scripts/bench_wifi.py --ssh pi --client-bin-dir "$MAC_CLI_DIR" \
  --server-bin "$PI_CLI" --client-revision "$revision" --server-revision "$revision" \
  --rounds 3 --output trials.jsonl
```

For a short restart check, copy the restored `soak/pi_soak.py` to the Pi and run `python3 pi_soak.py release-2.0.3/bin/plasmite --seconds 8 --rate 40`. The reader checked all 320 messages, including reading 161, which the writer sent while the reader was offline. The 64 KiB pool retained readings 172–320 at the end. This check covers restart and wrap only.
