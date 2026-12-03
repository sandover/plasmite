# Plasmite performance

Plasmite measures how fast programs can write, deliver and read messages, what a waiting reader costs, and how much history a pool holds.

- [Read the release scorecard for 2.0.1 and 1.3.0](scorecard-2.0.1.md) for the latest release comparison runs.
- [Compare 2.0 with 1.3](2.0-vs-1.3.md) for the performance trade-offs and their context.
- [Run the release scorecard](scorecard.md) to compare two builds with the same checked workloads.
- [Read the benchmark rules and restore samples](benchmarking.md) using the [catalog](catalog.json).

## What we measured

| Workload | Result |
| --- | --- |
| **Read a local pool.** | On an Apple M5 Pro Mac, Rust and C read and checked more than a million small retained messages per second. [Language and command-line loops](plain-loops.md) |
| **Wake a waiting local reader.** | On the Mac, one waiting CLI reader at five messages per second checked its message in 0.56 ms at p95, down from 56 ms. Each quiet CLI reader used under 0.01% of one CPU core. [Release scorecard](scorecard-2.0.1.md#mac) |
| **Keep an agent team up to date.** | Sixteen local readers waiting for handoffs at 5 per second received each one in 0.76 ms at the median on an Apple M5 Pro Mac, against 54 ms on 1.3. In the Windows ARM64 VM, they took 3.0 ms against 44 ms. [Delivery to a waiting reader](2.0-vs-1.3.md#delivery-to-a-waiting-reader) |
| **Collect device readings.** | On the Debian ARM64 VM, four devices sent 4,000 readings/s in total. From the start of each feed to the reader's check, p95 was 0.40 ms, against 5.3 ms on 1.3. [Delivery to a waiting reader](2.0-vs-1.3.md#delivery-to-a-waiting-reader) |
| **Catch up on CI logs over HTTPS.** | A Debian ARM64 VM limited to a quarter of a CPU replayed 10,000 logs of 16 KiB in 1.89 s at the median, against 9.01 s on 1.3. The verifier ran on another CPU. [Capped Debian results](2.0-vs-1.3.md#on-a-small-slow-machine) |
| **Serve many live readers.** | Three hosts sustained 20 writes/s with 1,032 live reads. A Mac sustained 100 writes/s over either HTTP version and a Linux x64 guest did so over shared HTTP/2. The Windows x64 guest fell behind at 100 writes/s. [Watcher capacity](watcher-capacity/README.md) |

## Investigate a workload

The [workload strategy](strategy.md) explains why we measure each workload. [Language interface measurements](language-interfaces.md) compare selected fields, full decoding, forwarding and batching. The [benchmarking guide](benchmarking.md#focused-measurements) links focused investigations and older release results.
