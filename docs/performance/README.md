# Plasmite performance

- [Raspberry Pi 2](raspberry-pi-2.md) covers the physical 32-bit ARM board, SD card and Wi-Fi link.
- [Compare 2.0.4 with 2.0.3](scorecard-2.0.4.md) for full pools, CPU per message and CLI pipe throughput.
- [Compare 2.0.3 with 2.0.2](scorecard-2.0.3.md) for the cost of large C writes, Go reader results and storage capacity.
- [Read the 2.0.1 release scorecard](scorecard-2.0.1.md) for measured results on the Mac, Debian and Windows.
- [Compare 2.0.2 with 2.0.1](scorecard-2.0.2.md) for the broad follow-up on the same scorecard workloads.
- [Compare 2.0.1 with 1.3.0](2.0-vs-1.3.md) to see what got faster, where it got slower and what the tests cover.
- [Run the release scorecard](scorecard.md) to compare two builds on the same host.
- [Read the benchmark rules and restore samples](benchmarking.md) using the [evidence catalog](catalog.json).

## 2.0.1 results

| Workload | Checked result |
| --- | --- |
| Pipe JSON into a pool | One CLI producer and reader sustained 915,000 messages per second on the Apple M5 Pro Mac, up from 65,000. [Throughput](2.0-vs-1.3.md#throughput) |
| Deliver to a team | Sixteen local readers received each message in 0.76 ms at the median on the Mac and 3.0 ms in the Windows ARM64 VM, down from 54 ms and 44 ms. [Delivery](2.0-vs-1.3.md#delivery-to-a-waiting-reader) |
| Catch up on logs | The Debian ARM64 VM with Plasmite capped at a quarter of one CPU checked 10,000 retained 16 KiB records over HTTPS in 1.89 s, down from 9.01 s. [Capped Debian results](2.0-vs-1.3.md#on-a-small-slow-machine) |
| Serve many live readers | At 20 offered writes/s, 2.0.1 delivered all 100 writes to 1,024 HTTPS readers in one round on each host. It sustained 20 writes/s on the Mac and Debian ARM64 VM and 8.8 writes/s on the Windows ARM64 VM. The 1.3.0 servers admitted 64 streams. [Many HTTPS readers](scorecard-2.0.1-follow-up.md#many-https-readers) |

## Instruction counts

GitHub Actions counts instructions to prepare and export checked JSON, append a plaintext record and replay a retained record. Each run builds the same probe for both revisions. Callgrind counts work on the CPU and leaves fixture setup, verification, disk waits and live wake-ups outside the count. Use the scorecard for elapsed time.

The job summary reports counts and percentage changes for each operation. Use the figures when reviewing performance changes. In three GitHub-hosted comparisons of the same source, the largest change was 1.02% for small JSON replay. JSON feed preparation varied by at most 0.12%, append by 0.04%, and JSON export by less than 0.01%. Repeat the comparison when the runner, compiler or Valgrind changes. [Run 1](https://github.com/sandover/plasmite/actions/runs/47214076550) · [Run 2](https://github.com/sandover/plasmite/actions/runs/47214124157) · [Run 3](https://github.com/sandover/plasmite/actions/runs/47214129220)

The initial trial used a 3% warning threshold. Two hosted runs with unchanged Rust code cleared it. A temporary change that added work to the JSON checker crossed the threshold in 10 of 20 rows. Restore `instruction-counts/github-calibration` for the counts and runner details. [Unchanged core](https://github.com/sandover/plasmite/actions/runs/47215220912) · [Slower control](https://github.com/sandover/plasmite/actions/runs/47215434310) · [Restored branch](https://github.com/sandover/plasmite/actions/runs/47215563701)

The first push to `main` compared with the previous commit and cleared all 20 rows. The job took 10 minutes 43 seconds, including 7 minutes 49 seconds to install Valgrind. The measured pull request and calibration jobs each finished in under seven minutes. [First push to main](https://github.com/sandover/plasmite/actions/runs/47218260656)

On Linux with Valgrind installed, build the same probe against each revision and pass the two binaries to the runner:

```sh
cargo build --locked --release --example bench_instructions
python3 -B scripts/bench_instructions.py target/release/examples/bench_instructions \
  --baseline /path/to/base/bench_instructions
```

[Investigations](benchmarking.md#focused-measurements)
