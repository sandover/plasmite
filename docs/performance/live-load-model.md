# Estimating live delivery under load

For small JSON over the local Rust API, three measured writer and reader
pairings predict how much work a fourth can deliver at a modest rate. The
same estimates can miss latency by more than run-to-run variation. Use
them to choose the next benchmark and measure any latency you plan to
promise.

## What the model uses

Each fit covers one host, build and offered rate. It uses the median p95
delay from a scheduled write to the last reader finishing its payload
check. The one-writer, one-reader run gives the starting delay. The
four-writer, one-reader run gives the change for three extra writers. The
one-writer, four-reader run gives the change for three extra readers. Divide
each change by three, then add it for every extra writer or reader in the
workload. For four writers and four readers the estimate simplifies to:

```text
p95(4, 4) = p95(4, 1) + p95(1, 4) - p95(1, 1)
```

The rate estimate assumes every reader keeps up. It divides the scheduled
message count by one second plus the predicted p95 as an approximation
for the drain after scheduling ends. The measured rate uses the actual
time until the last checked receipt or completed write.

The script checks that all fitted trials delivered every message with no
errors, duplicated deliveries or reordering. It reports estimates only
at 1,000 and 10,000 writes per second and from one to four writers and
readers. The inputs describe fast durability, a 64 MiB pool, no tag filter,
and a one-second schedule. The changes per writer or reader describe
whole workflows. They include timers, contention and process scheduling.

## Hold out the busiest topology

The model fit only three topologies on each host. This check uses twelve
combinations it never fit, crossing four writers and four readers with
the two rates, three builds and two hosts. The Mac results use two trials
per cell. The Debian guest results use one.

| Host | Build | 1,000 writes/s p95 estimate / measured | 10,000 writes/s p95 estimate / measured |
| --- | --- | ---: | ---: |
| Mac | Binary 1.3.0 | 54.15 / 53.96 ms | 53.09 / 53.46 ms |
| Mac | Binary 2.0 | 0.95 / 0.97 ms | 0.087 / 0.065 ms |
| Mac | Plaintext 2.0 | 0.98 / 0.96 ms | 0.091 / 0.077 ms |
| Debian | Binary 1.3.0 | 19.56 / 20.30 ms | 9.87 / 9.24 ms |
| Debian | Binary 2.0 | 0.38 / 0.36 ms | 0.083 / 0.081 ms |
| Debian | Plaintext 2.0 | 0.38 / 0.38 ms | 0.080 / 0.083 ms |

All twelve combinations delivered every scheduled message. Throughput
estimates differed from the measured rates by at most 3.8% of the offered
rate. The 2.0 latency estimates missed by up to 23 microseconds. Every
Mac estimate fell outside the range of its two measured trials. The
largest relative miss was 34% for Binary 2.0 on Mac at 10,000 writes/s.
The short trials support planning a test range. They supply little
evidence about variation over longer runs.

At 50,000 writes/s, the measured Mac 2.0 p95 climbed to about 0.6 ms in
binary and 1.1 ms in plaintext with four writers and four readers.
Neither rose above 0.08 ms in the 10,000 writes/s run. At 150,000 writes/s
none of the six host and build combinations both admitted every scheduled
write and verified every delivery. The script declines estimates at both
rates. The [local load report](local-load.md) follows the actual backlog
and delivery failures.

## Reproduce and extend

Restore the matched samples and run the fit. The output includes each
starting p95, the changes per extra writer and reader, and the held-out
results. Add `--workload scripts/performance/local-rust.json` to print
predictions for a workload file.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load mac /tmp/load-model-mac
python3 scripts/benchmark_catalog.py restore local-rust-load debian-arm64 /tmp/load-model-debian
python3 scripts/bench_live_cost.py /tmp/load-model-mac/mac-trials.jsonl \
  /tmp/load-model-debian/results/single.jsonl
```

The live fit uses one payload size. The named workloads change payload
and offered rate together. To estimate the
size effect, hold the rate, writer and reader counts, and public API path
fixed while changing only the payload within the same encoding. To
estimate the cost of scanning, hold the workload fixed and vary the
fraction of messages that match a tag. HTTPS, UDP, other bindings and
other machines need their own matched samples before they qualify for
this model.

## Estimate the cost of larger byte payloads

The checked Lite3 handoff archives vary payload size while keeping the
operation fixed. One process publishes a message and checks it through
the reader before moving to the next. Fit time per handoff as a fixed
cost plus a cost per payload byte. Use the 64-byte and 16 KiB runs for
the fit, and hold out the 196,992-byte PNG. Each value uses the median
of seven trials.

| Interface and host | Binary 1.3.0 PNG time, estimated / measured | Plaintext 2.0 PNG time, estimated / measured |
| --- | ---: | ---: |
| Python, Mac | 155 / 140 µs | 230 / 209 µs |
| Python, Debian VM | 154 / 147 µs | 230 / 282 µs |
| Rust, Mac | 271 / 257 µs | 234 / 210 µs |
| Rust, Debian VM | 286 / 268 µs | 281 / 198 µs |

The estimates missed measured image times by 5–42%. The fit underestimates the Debian Python plaintext handoff by 19% and
overestimates the Debian Rust plaintext handoff by 42%. A small-message
fit can miss in either direction. Measure real image handoffs before
choosing a pool format for them. These figures cover serial Lite3 handoffs.
Live fan-out and other transports require separate fits.

```sh
python3 scripts/benchmark_catalog.py restore pool-formats python-receipt-byte-reuse /tmp/python-handoff
python3 scripts/benchmark_catalog.py restore pool-formats rust-receipt-byte-reuse /tmp/rust-handoff
python3 scripts/bench_live_cost.py --byte-handoff /tmp/python-handoff/{mac,debian}.jsonl \
  /tmp/rust-handoff/{mac,debian}-rust.jsonl
```

## Separate the interfaces and transports

At 1,000 offered small JSON writes per second, the same additive fit
predicts the four-writer, four-reader case from the other three
topologies. The CLI data covers local access, HTTPS loopback, UDP
ingress with local readers, and UDP on both sides. Each fit uses the
same host and build for all three anchors. A fit requires every anchor
to verify all deliveries and reach at least 90% of the offered rate
after drain. That cutoff screens the inputs to the model.

- The CLI model tested 33 held-out combinations on Mac and the Debian
  and Windows guests. For the 30 combinations it estimated, verified
  throughput stayed within 1.9% of the offered rate of the prediction.
  Twenty-nine p95 estimates stayed within 30% of measurement. One
  Windows emulated UDP-to-UDP estimate was 19 times the measured p95.
  The Windows HTTPS anchors fell behind and the script declined all
  three estimates on that path, even though every message arrived.
- The Mac binding run held out the four-writer, four-reader case in
  Rust, C, Go, Python, and Node, on 1.3 binary and both 2.0 formats.
  Throughput estimates for those 15 cases differed by at most 1.7%
  of the offered rate and p95 estimates by at most 4.2%. Each cell
  used one short trial. Repeat before relying on those latency errors.

These estimates use the same binding on both sides. Mixed languages,
MCP, larger payloads, other topologies, and native Windows require
their own calibration. The CLI results use guest and shared-host
diagnostics. They establish where the model stops giving an estimate.

## Estimate a retained tag scan

On the Mac, the CLI scanned 65,536 retained records with either small
JSON or a 2.4 KiB prompt. Seven interleaved trials per case timed
checks of 0.1%, 1%, and 10% match rates on 1.3 binary and 2.0 plaintext.
Every timed output matched a previously verified sequence and payload.
Use the two sparse cases to fit a per-record scan term and an extra
cost per match, then predict the 10% case.

| Payload | 1.3 binary estimate / measured | 2.0 plaintext estimate / measured |
| --- | ---: | ---: |
| Small JSON | 192 / 136 ms | 53 / 33 ms |
| 2.4 KiB prompt | 151 / 193 ms | 97 / 85 ms |

All four estimates fell outside their seven-trial measured ranges.
The 1.3 prompt fit inferred a negative cost per match because the two
sparse timings were close and went in the opposite order. Use results
from a workload with the tag density you expect. The archive records
the fixture, build hashes, output checks and all samples.

```sh
python3 scripts/benchmark_catalog.py restore local-rust-load model-holdouts /tmp/plasmite-model
python3 scripts/bench_live_cost.py /tmp/plasmite-model/binding-fan-in/*.jsonl.gz
python3 scripts/bench_live_cost.py --tag-scan /tmp/plasmite-model/tag-fit.jsonl
```
