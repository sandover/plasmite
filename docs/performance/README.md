# Performance

Search the [benchmark catalog](catalog.json) before starting a run. It brings
together the project's published measurements and recovered sample files across
versions, languages and platforms. Reports and the catalog live in the
repository. Raw sample archives live in an evidence store outside it, so clones
stay small and cleanup can't delete them: `plasmite-evidence/archives/` beside
the main checkout, which every worktree finds. The catalog records each archive's
SHA-256, so a restore checks the bytes before using them.

```sh
python3 scripts/benchmark_catalog.py find Python Windows
python3 scripts/benchmark_catalog.py show pool-formats
python3 scripts/benchmark_catalog.py restore pool-formats mac /tmp/plasmite-saved-mac
python3 scripts/benchmark_catalog.py restore release-2.0-decision debian /tmp/plasmite-format-runner
python3 /tmp/plasmite-format-runner/summary.py /tmp/plasmite-saved-mac
```

`find` searches collection names, descriptions and labels. `show` lists the
report, original evidence paths and any named datasets. Omit search terms to
list every collection. `restore` checks the archive and leaves existing samples
in place if they match.

When a shared runner replaces an earlier script, the catalog records the
original path, source revision and SHA-256. Use that revision to repeat a
historical measurement, or use the report's shared runner with a matching
library and binding to exercise the same workload.

Start with the result your application needs. Sparse field access, full native
objects and unchanged forwarding perform different work; a faster route for one
can cost more for another.

| Question | Read |
| --- | --- |
| What workloads, platforms and load levels should we measure? | [Performance strategy](strategy.md) |
| Can a device hub or shell pipe keep up during bursts? | [Local live load](local-load.md) and [batch receipts](local-load.md#local-batches-and-piped-feeds) |
| Can we estimate delivery for an untested count of writers and readers? | [Live load model](live-load-model.md) |
| How quickly can a CI log viewer catch up, then receive live messages? | [Reading retained history](retained-reads.md), including [binding comparisons](retained-reads.md#read-stored-json-through-language-bindings) |
| How fast are the documented language and CLI loops? | [Plain feed and read loops](plain-loops.md). Read when comparing one-at-a-time handoff and retained reads with 1.3. |
| What did the 2.0 candidates improve over 1.3.0? | [2.0 performance and pool formats](2.0-decision.md) |
| Which language interface should I use? | [Language interfaces](language-interfaces.md) |
| How do views affect Rust, Python, Go and Node? | [Owned-view measurements](language-boundary-results/owned-views/README.md) and [Go reads and forwarding](language-boundary-results/owned-views/go/README.md) |
| What does HTTP encoding and forwarding cost? | [HTTP views](language-boundary-results/http-views/README.md) |
| How fast can Python publish over HTTPS? | [Async HTTPS publishing](language-interfaces.md#python-async-publishing-over-https) |
| How does portable JavaScript compare with JSON? | [Portable views](language-boundary-results/portable-views/README.md) |
| How do plaintext and binary pools compare? | [Pool formats](pool-formats/README.md), [Cross-language plaintext trials](pool-formats/README.md#earlier-cross-language-plaintext-trials) |
| How does Plasmite compare with a Python pipe? | [Pipe comparison](pipe-comparison.md) |
| How many live watchers can a server support? | [Live watcher capacity](watcher-capacity/README.md) |

## Reuse a result

Reuse a sample when it answers the same question under the same conditions.
Check the workload and output validation, payload and pool settings, source
revisions and build artifacts, runtime and binding, and host conditions
including the OS, native or emulated architecture, CPU limits and storage.
Keep an unchanged release baseline when those details match. Measure only the
new candidate or the missing workloads. Rerun a paired baseline when measurement
conditions changed or when the comparison needs interleaved trials to control
run-to-run variation.

For the [historical pool-format suite](pool-formats/README.md#reproduce),
restore the runner and the named dataset. Run the original configuration
against the restored dataset. The driver checks the settings and fixture
bytes, fills in missing samples and reports how many it reused. Keep older runs with incomplete provenance for
historical reference. The `recovered-benchmarks` collection includes such runs.

## Measure a change

Compare the same requested result with fixed before/after builds, alternating
run order and checking output correctness. Include complete producer/consumer
work where it matters. Separate startup from warmed loops and allocation probes
from ordinary timing. Report slower cases, retained memory and noisy controls
alongside improvements. The [testing guide](../record/testing.md) covers checks;
each report links its harness and readable results.

Runnable benchmarks live in [scripts](../../scripts/), [examples](../../examples/), and the language bindings. A result is worth keeping when it informs a decision, and it is only useful if someone can trust and reproduce it: keep the samples together with the harness revision, command, workload, builds and environment, and register them in the catalog under an existing collection or a new one. The repository keeps what a reader needs, the report with its tables and conclusions, the runnable harness and small summaries. Raw samples go in a compressed archive in the evidence store, registered in the catalog by file name, SHA-256 and the directory prefix of each dataset. `python3 scripts/benchmark_catalog.py verify` checks that the catalog covers the evidence, and checks every archive when the store is present.

## Focused measurements

These reports explain individual costs when changing the implementation:

- [C JSON formatting](language-boundary-results/c-json/README.md).
- [Notification waits](language-boundary-results/wakeups/README.md).
- [Append locking](language-boundary-results/append-descriptors/README.md).
- [Encoding and sizing](language-boundary-results/encoding/README.md).
- [Append receipts](language-boundary-results/append-receipts/README.md).
- [Binary validation](language-boundary-results/core-binary/README.md).
- [Node buffer ownership](language-boundary-results/node-owned/README.md).

## Historical measurements

- [UDP and HTTP on loopback](udp-transport.md) measures the earlier UDP receiver, which dropped late and duplicate packets.
- [Native and MCP transports](transport-comparison.md) includes the remote stdio bridge that Plasmite removed.
- [Plasmite 1.0 release measurements](1.0-release.md) compares 1.0 with 0.8.0 on macOS.
- [Plasmite 1.0 on Windows](windows-access-1.0.md) compares local and remote access in a Windows VM.

## Shared workloads

Use the workload profiles for measurements of agent teams, CI log catch-up,
small binary messages, image handoff and device hubs. The
[performance strategy](strategy.md) names the relevant measurements and links
each profile.

| Job | Runner |
| --- | --- |
| Check delivery from an independently scheduled producer to live readers | [Local load](../../scripts/bench_local_load.py) |
| Check a saved range and its transition to the first live message | [Retained reads](../../scripts/bench_retained_reads.py) |
| Compare the same checked Python work through a pipe and a pool | [Pipe comparison](../../scripts/bench_pipe_comparison.py) |
| Isolate encoding, memory ownership, or sparse reads in a binding | Use the worker and options in its [focused report](#focused-measurements) |

Use the scenario report to recover the runner and build for an older result.

### Workload and result format

Workload version 1 uses one JSON object. A workload gives a scenario name,
one fixture, and separate `writers` and `readers` objects. Each role names
the language, transport and list of participant counts to try. Readers also
declare how much of each message they verify and may specify tags. The
current live runner verifies full messages and rejects tag filters.
`pools.bytes` sets the capacity of each pool. `rates`, `seconds` and
`durability` set the offered messages per second, duration and write
durability. `quiet_rate` supplies the low rate for the quiet pool. The run
selects the topology, product revisions and pool formats, so every build
can receive the same workload.

Results use versioned gzip JSON Lines. The header names the host, OS, CPU
architecture, workload, runtime versions, exact artifacts and pool formats.
Label the host and link as physical, virtual or emulated in `--host`. For
example, Mac-to-VM HTTPS exercises a virtual link. Each driver lists the
transports, roles, operations and fixtures it can exercise with that build.
A trial with an unsupported operation records `unsupported`. A trial with
a missing executable or binding records `missing_driver`. The header also
records the byte length and SHA-256 of each generated text or byte fixture.

Each measured trial includes its topology, result summaries and checked
events. Pair resource measurements with that trial by build, repeat,
topology and offered rate. Name the process or group, measurement method
and observation interval. Report elapsed CPU in nanoseconds, peak resident
memory in bytes, and idle wakeups as a count during the stated idle
interval. Omit metrics the host cannot measure. The setup, raw results and
resource samples can share a dataset in the [benchmark catalog](catalog.json).

The [local Rust workload](../../scripts/performance/local-rust.json) exercises
one and four writers and one and four readers in separate processes. It names
the fixture, pool size, access path, durability, offered rates and duration.
The pilot verifies the entire small JSON object at each reader. Build
selection is a run input so the same workload file applies to each release.

The driver schedules arrivals on a timer thread while a separate thread
writes. It records late enqueue times and counts scheduled writes that found
the bounded queue full. An admission failure stays in the offered work
count. Readers keep a record of the payload identity, stored sequence and time
they finished checking the object. A sentinel ends the follow after the
writers have drained their queues. It stays outside the measured messages.
For Rust drivers, the summary also totals writer and reader process CPU
through the timed work. It excludes the runner, setup and result serialization.

Build the CLI and driver with
`cargo build --locked --release --bin plasmite --example performance_driver`.
For both 2.0 formats, copy `examples/performance_driver.rs` and its adjacent
`performance_driver/` directory to a scratch checkout of the build under
test. For 1.3.0, copy the same files, then replace the scratch checkout's
`performance_driver/local.rs` with `performance_driver/v1_3.rs`. The adapter
uses that release's public append and tail methods. Compile
`examples/performance_driver/v1_3_bytes.c` against the 1.3 checkout's
`vendor/lite3/include` with `cc -O2 -std=gnu11`, then pass its absolute
object path to `cargo rustc --locked --release --example performance_driver -- -C link-arg=/path/to/fixture.o`
in the 1.3 checkout. This lets the 1.3 adapter write and verify the IMU
fixture's native byte field. To repeat a historical 2.0 sweep from before the current Rust surface, use the exact measured driver
source in its catalog archive.

```sh
python3 scripts/bench_local_load.py \
  --build old 04db8c0 /tmp/old/target/release binary \
  --build candidate REV /tmp/current/target/release plaintext \
  --host 'Physical Mac ARM64, APFS' --output /tmp/local-load.jsonl.gz
```

For the device hub, list the current build twice with different names and
give the batch lane to `--batch-build`. The runner interleaves all three lanes
on the same burst schedule. The batch writer commits each burst together, and
the reader checks every reading with `recv_many`. Both single-feed lanes
commit and read one message at a time.

```sh
python3 scripts/bench_local_load.py --workload scripts/performance/device-hub.json \
  --build old 04db8c0 /tmp/old/target/release binary \
  --build single REV /tmp/current/target/release plaintext \
  --build batch REV /tmp/current/target/release plaintext --batch-build batch \
  --host 'Physical Mac ARM64, APFS' --output /tmp/device-hub.jsonl.gz
```

The runner schedules the arrival of each burst at the hub. Device fill time
starts with the first sample, before that arrival. Model it separately as
seven sample intervals for the eight-reading workload.

The first JSONL record records the workload, host label, release revisions,
artifact hashes and the driver's supported path. A record for each trial
follows. Its `pools` field holds the summary. `write_events` lists scheduled
`[id, due, enqueued, admitted]` and completed
`[id, sequence, started, returned]` writes. The time of return is the first
point when the producer can observe the stored result. `read_events` lists
each reader's verified `[id, sequence, checked]` tuples and any read error.
Time fields use same-host nanoseconds. When both roles use the CLI, all
workers share the runner's monotonic clock. Use `--windows-rust-monotonic`
when both roles use Rust on Windows. It checks both drivers against the runner's performance counter
before scheduling work. Other driver pairs anchor their own monotonic
clocks to wall time. Results name the clock and keep enqueue lateness,
writer lateness and queue rejections separate.

Use `--layout neighbor` to add a low-rate second pool and
`--layout split` to split the offered writes across independent pools.
Split readers attach to each active pool. Keep the reader count per pool in
the trial record when comparing these layouts. Use `--layout quiet` for the
quiet pool on its own. Run only comparable access paths on the same host,
with a quiet system and the same fixtures and pool settings.

### Measure a running CLI pipe

Use the [CLI workload](../../scripts/performance/local-cli.json) to exercise
`plasmite feed` and `plasmite follow` as long-running local processes.
Set either participant's language to `cli` to mix a shell pipe with a
binding. The runner uses the CLI from each build and its release-specific
lookback flag. It verifies every JSON payload and matches the sequence seen
by each reader to the writer's receipt.

Each pipe receives a warm-up record before timed traffic starts. Its worker
result records `cli_start_to_first_warmup_receipt_ns` from launch through the
first checked receipt. This interval includes the warm-up write or read.
The load statistics count only the scheduled messages. They include the
cost of writing and reading JSON through the running pipes.

```sh
python3 scripts/bench_local_load.py --workload scripts/performance/local-cli.json \
  --build old 04db8c0 /tmp/old/target/release binary \
  --build candidate REV /tmp/current/target/release plaintext \
  --host 'Physical Mac ARM64, APFS' --output /tmp/local-cli-load.jsonl.gz
```

Use the [HTTPS workload](../../scripts/performance/https-cli.json) to run
the same CLI pipes through HTTPS. Each trial starts a private loopback
server on an operating-system-assigned port. The runner uses a disposable
access key and the CLI's normal connection and certificate checks. Setup
and connection enrollment happen before the first timed work. Set either
side's transport to `https` to compare it with a local participant. The
runner marks unsupported binding/transport pairs separately from missing
driver executables. Loopback measures the software path on one host.

The [agent-team workload](../../scripts/performance/agent-team.json) sends
five 16 KiB diffs per second to one or sixteen readers. Each reader checks the
full payload, including the line breaks and quotes in the synthetic diff.
The CLI matrix runs that profile over local access, HTTPS, and UDP where supported.

### Measure UDP delivery

Use the [UDP workload](../../scripts/performance/udp-cli.json) for live UDP
send and follow over loopback. The 1.3 adapter supports UDP sending. To
compare UDP ingress with 1.3, set the reader transport to `local`. The
runner records `unsupported` for a 1.3 UDP reader and for image payloads
that exceed the datagram limit.

For UDP sends, `submitted_to_cli` counts messages that entered the CLI's
input pipe during a successful sender run. The send notice records startup
separately. Both the notice and the pipe trace carry no storage receipt.
The runner counts missing messages against submitted IDs and ends the
observation window one second after the last writer finishes. It reports
duplicate IDs and first arrivals below each reader's highest seen sequence.
Latency percentiles use only the messages every expected reader verified.
Raw `submitted` rows carry the ID and the start and return times of the pipe
write. Results for these sends omit commit fields.

### Mix language bindings

Each local workload can use a different public binding on each side. Set
`writers.language` and `readers.language` to `rust`, `python`, `go`, `c`, or `node`.
Give each build a Python source tree and native library directory with
`--python BUILD BINDINGS_DIR SDK_LIB`. Run the harness with the Python
interpreter you want to measure. The evidence records which Python backend
loaded. To measure the native backend, build the extension alongside the
Python package as described in [Building](../building.md).

Build the Go worker in `bindings/go` with
`go build -o /path/to/go-performance-driver ./cmd/performance-driver` against
the matching SDK. For 1.3.0, copy the worker directory to a scratch checkout,
then replace its `backend.go` with
[`go_backend_v1_3.go.txt`](../../scripts/performance/go_backend_v1_3.go.txt).
Give each build its worker and shared library directory with
`--go BUILD DRIVER SDK_LIB`. A trial records `missing_driver` if a build
has no driver for one of the requested participants.

On macOS or Linux, build the C worker against the matching C SDK.

```sh
cc -std=c11 -O2 -pthread $(pkg-config --cflags plasmite) \
  scripts/performance/c_driver.c scripts/performance/c_driver_api.c \
  $(pkg-config --libs plasmite) -o /path/to/c-performance-driver
```

On Windows, use a Visual Studio developer PowerShell for the same
architecture as the matching SDK. Link its import library.

```powershell
cl /nologo /std:c11 /O2 /W4 /D_CRT_SECURE_NO_WARNINGS /I"C:\sdk\include" `
  scripts\performance\c_driver.c scripts\performance\c_driver_api.c `
  "C:\sdk\lib\plasmite.dll.lib" /Fe:"C:\bench\c-performance-driver.exe"
```

Pass each worker and runtime library directory with `--c BUILD DRIVER SDK_LIB`.
The 2.0 worker uses the public C value readers to verify the payload and
the public builder to feed native bytes. For 1.3.0, add
`-DPLASMITE_DRIVER_V1_3` (MSVC `/DPLASMITE_DRIVER_V1_3`), set the include
path to cover that checkout's `vendor/lite3/lib/yyjson` directory, and
compile its `yyjson.c` along with the driver. The 1.3.0 worker parses the
JSON envelopes with yyjson.

Give each build a Node executable and matching local package with
`--node BUILD NODE BINDINGS_DIR`. Build the package's [native addon](../building.md)
and stage the matching library beside it. Pass the package directory that
contains `index.js` and `native/`. The driver uses public object feed and
follow calls, and 1.3.0's public append and JSON stream calls. A Node worker
thread runs the arrival timer independently of the JavaScript feed loop.
The evidence records both the Node and V8 versions.

The runner keeps startup outside the timed interval. Whole-message checks use
the binding's native application types where available. The 1.3 adapters decode
JSON from the public stream.

### Run the live workload matrix

[Fan-in](../../scripts/performance/fan-in.json) uses small JSON and changes the
number of writers and readers. [Agent team](../../scripts/performance/agent-team.json)
uses 16 KiB text. [Small binary](../../scripts/performance/small-binary.json)
carries 256 bytes, and [image handoff](../../scripts/performance/image-handoff.json)
carries 256 KiB. The latter uses synthetic bytes sized like an image.

The portable byte workloads prepare a Base64 string before the clock starts.
They measure sending and receiving that JSON message through the CLI or an
ordinary binding call. Readers compare the entire string. The binding matrix
also uses the same raw content in two 2.0-only fixtures, `small-native-bytes`
and `image-native-bytes`. In those trials the caller passes a byte field and
the reader checks every returned byte.

`bench_live_matrix.py` runs the checked-in workload files with either the
`cli` transport pairs or the `bindings` language pairs. It saves every
expanded workload, raw trace and failure log. Give each invocation a new
output directory and put the normal runner options after `--`. Use
`--smoke` for one-second checks and `--repeat` after `--` for matched repeats.
To run only
one profile, add `--scenario` with its filename stem.

```sh
python3 -B scripts/bench_live_matrix.py cli /tmp/plasmite-cli-matrix -- \
  --build old 04db8c0 /tmp/old/target/release binary \
  --build candidate REV /tmp/current/target/release binary \
  --host 'Physical Mac ARM64, APFS' --repeat 1
```

The [retained-history harness](retained-reads.md) measures draining saved
records and receiving the next live record. Use its `--surface cli --lane
follow-lookback --seed-records 10000 --depth 10000` options for the log
catch-up scenario.

### Count codec instructions on Linux

The advisory **Benchmark instructions** workflow counts instructions to
prepare a JSON feed and to export the checked data as JSON. For a pull
request, it builds the same probe against the base and proposed merge, then
compares each operation using the same runner, compiler, fixtures and
Valgrind version.
A positive change means the proposed merge executes more instructions.
When the base revision predates the JSON message view API, the workflow
reports candidate counts.

Callgrind counts the codec work. Fixture setup, disk access, live wakeups
and latency stay outside the measured region. Check live latency and
throughput on an idle Mac before a release or after changing a live path.
A manual run of the workflow also checks the live CLI workload shapes
on native Linux and Windows x64 runners.

```sh
cargo build --locked --release --example bench_instructions
python3 -B scripts/bench_instructions.py target/release/examples/bench_instructions
```

Pass `--baseline /path/to/bench_instructions` to compare with a second
release build. Build both executables from the same probe source and
use the same toolchain and target.

The older Debian counts cover JSON-to-Lite3 and Lite3-to-JSON. The
`local-rust-load/debian-codec-instructions` dataset preserves that probe
and runner. Its probe matches `3082eea5` and the measured library came
from `bc3d78ac`. [Restore the historical run](local-load.md#restore-the-workload-traces)
to repeat those operations.
