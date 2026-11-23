# Local Rust load sweep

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

A separate low-rate neighbor smoke ran at 1,000 offered writes per second
on the active pool and 25 per second on the quiet pool. All three builds
verified all 1,025 messages. A matched busy-neighbor, split-pool and quiet-only
sweep and the Debian run remain open. The pilot results establish an
overload point between 50,000 and 150,000 for this short four-writer case.
They do not resolve the rate where the transition starts.

## Reproduce and inspect the evidence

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
```
