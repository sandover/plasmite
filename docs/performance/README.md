# Plasmite performance

Plasmite is built for fast local messaging and recent history. These results show what it took to publish, deliver and read messages in specific workloads, and how 2.0 compares with 1.3. The linked reports give the payloads, hosts and run-to-run ranges.

## What we measured

| Workload | Result |
| --- | --- |
| **Read a local pool.** | On an Apple M5 Pro Mac, Rust and C read and checked more than a million small retained messages per second. [Language and command-line loops](plain-loops.md) |
| **Wake a waiting local reader.** | On the same Mac at 250 messages/s with 1 KiB payloads, delivery reached the sole reader in 0.13 ms at p95. Each quiet reader used less than 0.1% of a CPU core. [Local waits](language-boundary-results/wakeups/README.md) |
| **Keep an agent team up to date.** | In the Windows ARM64 VM, p99 delivery to 16 readers was 9.81 ms locally and 35.98 ms over HTTPS, down from 54.71 and 81.85 ms on 1.3. Hosted MCP delivered all 2,400 checked messages at 43.62 ms p99. [Agent workloads](2.0-vs-1.3.md#results) |
| **Collect device readings.** | On the Debian ARM64 VM without a CPU limit, four writers offered 4,000 readings/s in total. From the start of each feed to the reader's check, p99 was 0.78 ms with single feeds and 0.51 ms with batches, against 5.39 ms on 1.3. At 1,000 readings/s per device, filling a batch of eight adds up to 7 ms of waiting for the first reading. [Device measurements](2.0-vs-1.3.md#results) |
| **Catch up on CI logs over HTTPS.** | A Debian ARM64 VM limited to a quarter of a CPU replayed 10,000 logs of 16 KiB in 1.57 s at the median when the program checking every record ran on another CPU. A run sharing the quota with the checker took 5.19 s. [Log replay measurements](retained-reads.md#final-candidate-on-constrained-debian) |
| **Serve many live readers.** | Three hosts sustained 20 writes/s with 1,032 live reads. A Mac sustained 100 writes/s over either HTTP version and a Linux x64 guest did so over shared HTTP/2. The Windows x64 guest fell behind at 100 writes/s. [Watcher capacity](watcher-capacity/README.md) |

## Compared with 1.3

Most workloads got faster in 2.0, and a few got slower: Node reading small messages one at a time, pools full of images, and replaying a local log on Windows. [Plasmite 2.0 compared with 1.3](2.0-vs-1.3.md) gives the results on Mac, Debian and Windows. [Language interface measurements](language-interfaces.md) compare reading selected fields, decoding entire messages, forwarding and batches.

To reproduce a result or measure a change, use the [benchmarking guide](benchmarking.md), [workload strategy](strategy.md) and [benchmark catalog](catalog.json).
