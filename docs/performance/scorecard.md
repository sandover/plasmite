# Release performance scorecard

Run the scorecard to compare two builds on the same host. The report starts with the fastest sustained feed and read rate, waiting-reader latency, quiet CPU cost, and retained history per pool. The detail tables show the median, the observed range, and the number of matched rounds.

```bash
uv run --no-project --python 3.12 --with psutil python -B scripts/bench_scorecard.py \
  --baseline v1.3.0 /path/to/baseline-release \
  --candidate v2.0.0 /path/to/candidate-release \
  --host 'Physical Mac, Apple M5 Pro, macOS, APFS' \
  --output .scratch/scorecard-mac
```

Use Python 3.11 or newer and a new output directory. Add `--scenario capacity` to run one scenario, or list several by repeating the option. `--smoke --rounds 1` shrinks the workload to check the setup. Label a guest as a VM, with its architecture, CPU and memory limits, and filesystem. Run the measurements without competing builds or benchmarks on the host.

The runner creates temporary fixtures and pools inside the output directory. Put it on the filesystem you want to measure.

## Build inputs

Give each build its own directory with the release CLI and shared library at the top level. Add the matching Python package under `python/plasmite` and the npm package under `node`. Use the release packages where the platform has them. If you build from a tag, record the source commit in `revision.txt`. The runner records the CLI version and checksum.

Build the same Rust load driver for both releases under `examples/performance_driver` in the release directory. The [benchmarking guide](benchmarking.md#shared-workloads) gives the commands and the 1.3 adapter. For the language loops, put the matching Rust, C, and Go workers in `workers/` as `plain-rust`, `plain-c`, and `plain-go` (add `.exe` on Windows). On macOS and Linux, use [the worker build script](../../scripts/performance/build_plain_loop.sh). Build and stage the 2.x versioned shared library name as well when a binding links against it. Use an ordinary CPython interpreter if you want to measure the native 2.x Python backend.

Use `--unavailable baseline node 'No native 1.3 npm addon for Linux ARM64'` to report a verified platform gap. A runner error appears separately in the summary and makes the command exit with an error.

## Workloads

| Scenario | What it measures and checks |
| --- | --- |
| `bulk` | One Rust or CLI producer sends small JSON as fast as it can. A live reader checks every sequence and payload. Rust runs one message at a time and, when the API allows it, in batches of 64. The CLI receives JSON lines through a pipe into `pls feed`. |
| `loops` | Single feeds with checked reads and retained replay across language bindings. The report puts Python and Node ahead of C and Go. Python and Node also report timed feed and read calls separately. |
| `tagged-loops` | Repeat the small-message loops with `handoff`, then with `handoff` and `from:tests`. Check each tag in order. |
| `tag-wait` | Send five agent handoffs a second. The CLI, Python and Node readers select every tenth message by tag. Time from feed to the verifier's check and record each reader's CPU. Separately, time a CLI fetch of the last 20 matches in a full 1 MiB pool. |
| `large-text-loops`, `large-text` | Feed and replay a 256 KiB UTF-8 string across the bindings. Pace CLI delivery at five messages a second, and check how many records an 8 MiB pool retains. |
| `latency` | One CLI writer sends five messages per second. The reader checks every committed message. p50 and p95 start when the feed begins and end after the reader's check. |
| `agent-team`, `agent-team-https` | Sixteen readers receive and check each handoff. HTTPS runs on loopback. |
| `device-hub`, `fan-in`, `image-handoff` | Four device writers, four fan-in writers and readers, and a writer sending image-sized byte fields. Results count checked messages and show any scheduled writes that never committed. |
| `logs-local`, `logs-https` | One CLI reads and checks 10,000 retained 16 KiB lines, then receives a live line. The headline stops at the last retained record. |
| `cli-call` | A fresh process feeds or reads one checked record. The first call warms executable and filesystem caches. |
| `runner-start` | Run the pinned CLI's version check with `uvx` and `npx` once with an empty cache and again with the package cached. Pass `--network` to describe the download link. |
| `mcp-stdio`, `mcp-https` | Feed and fetch one checked record per tool call on a running server. Both builds use MCP 2025-11-25. For 2.x over HTTPS, pass `--mcp-client-id` with the [public scorecard client document](https://cdn.jsdelivr.net/gh/sandover/plasmite@main/scripts/performance/fixtures/scorecard-mcp-client.json). |
| `capacity` | A writer fills each pool until records roll out. The reader checks every retained record and compares the same-size pools for readings, agent handoffs, 1 KiB JSON, 16 KiB text, and PNGs. |
| `idle` | Start one or sixteen CLI, Python, or Node readers on a quiet pool. Give each group its own ten-second window, measure each reader's user and system CPU, then check that every reader receives the next message. |
| `lan` | Over a physical network, compare bare TCP echo, HTTPS and UDP delivery, and HTTPS catch-up for a full 1 MiB pool. Echo runs once per round at the same ten messages per second as delivery. The sender times its feed through the acknowledgement sent after the other Mac checks the record, on one clock. UDP includes loss, duplicates and reordering. |

For `lan`, run on the serving Mac with `--lan-ssh PEER --lan-bind PRIVATE_IPV4 --lan-link 'Wi-Fi on both Macs'`. The SSH peer must be a second Mac of the same architecture with Python 3 and working key-based login. The harness copies the two CLIs into a temporary directory on the peer and removes them afterward. Add `--lan-ssh-config PATH` when the peer uses a dedicated SSH configuration. A single-host run reports a LAN gap. Physical ARM board measurements need a board and stay separate from VM measurements.

Keep the generated `summary.json`, `summary.md`, and raw samples together. Archive them in the evidence store and record their checksum in the catalog. [Recording and restoring samples](benchmarking.md)

In `bulk.jsonl`, the feed exit and last reader check mark the two ends of the timed work. The later of the two sets the reported rate. The reader also records its own CPU time. A zero median in the idle CPU table means the process counters recorded zero CPU time in at least half the observation windows.

In three matched Mac rounds, putting all idle reader groups in the same windows lowered the measured CPU for every group. The scorecard uses separate windows to compare groups at the same reader count. Restore `scorecard-idle-methods/mac` for the raw samples and prototype patch.
