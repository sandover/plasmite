# Performance

Search the [benchmark catalog](catalog.json) before starting a run. It brings
together the project's published measurements and recovered sample files across
versions, languages and platforms. Existing reports keep their links. The
[results directory](results/) holds archives of runs that lived outside Git.

```sh
python3 scripts/benchmark_catalog.py find Python Windows
python3 scripts/benchmark_catalog.py show pool-formats
python3 scripts/benchmark_catalog.py restore pool-formats mac /tmp/plasmite-saved-mac
python3 docs/performance/pool-formats/summary.py /tmp/plasmite-saved-mac
```

`find` searches collection names, descriptions and labels. `show` lists the
report, original evidence paths and any named datasets. Omit search terms to
list every collection. `restore` checks the archive and leaves existing samples
in place if they match.

Start with the result your application needs. Sparse field access, full native
objects and unchanged forwarding perform different work; a faster route for one
can cost more for another.

| Question | Read |
| --- | --- |
| How does current 2.0 compare with 1.3.0? | [2.0 performance and pool formats](2.0-decision.md) |
| Which language interface should I use? | [Language interfaces](language-interfaces.md) |
| How do binary and plaintext pools compare for Python? | [Pool format benchmarks](pool-formats/README.md) |
| How do views affect Rust, Python, Go and Node? | [Owned-view measurements](language-boundary-results/owned-views/README.md) |
| What does HTTP encoding and forwarding cost? | [HTTP views](language-boundary-results/http-views/README.md) |
| How fast can Python publish over HTTPS? | [Async HTTPS publishing](async-https-feed.md) |
| How does portable JavaScript compare with JSON? | [Portable views](language-boundary-results/portable-views/README.md) |
| How do plaintext and binary pools compare? | [Pool formats](pool-formats/README.md), [Cross-language plaintext trials](results/plaintext-cross-language.md) |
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

For the [pool-format suite](pool-formats/README.md), restore the named dataset
into the output directory. When you run the same configuration there, the
driver checks the archived settings and fixture bytes, fills in missing samples
and prints how many it reused. Keep older runs with incomplete provenance for
historical reference. The `recovered-benchmarks` collection includes such runs.

## Measure a change

Compare the same requested result with fixed before/after builds, alternating
run order and checking output correctness. Include complete producer/consumer
work where it matters. Separate startup from warmed loops and allocation probes
from ordinary timing. Report slower cases, retained memory and noisy controls
alongside improvements. The [testing guide](../record/testing.md) covers checks;
each report links its harness and readable results.

Runnable benchmarks live in [scripts](../../scripts/),
[examples](../../examples/), and the language bindings. After a run that informs
a decision, keep the individual samples, harness revision and command, workload,
builds, and environment together. Link the report and the evidence in an
existing catalog collection or add one if the workload is new. Keep one copy of
each dataset. For large sets of samples, put a compressed archive in
[`results/`](results/) and register its path, SHA-256 and the directory prefix
for each dataset it contains. Git ignores compressed files by default. Stage
each registered archive by name with `git add -f -- PATH`. Run
`python3 scripts/benchmark_catalog.py verify` to check that the catalog covers
the evidence and that archives can be restored.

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
