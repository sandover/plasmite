This repository adds Plasmite-specific guidance to the shared global policy in `~/.config/AGENTS.md`.

## What we're building

Plasmite is easy interprocess communication for programs, people and agents: named, bounded pools of JSON messages on disk, with the same three verbs (`feed`, `fetch`, `follow`) in the CLI and every language. [docs/record/vision.md](docs/record/vision.md) holds the scope and principles. When choices pull in different directions, favor:

- **Approachable and transparent.** A person should understand a pool with `grep`, `jq` and `pls follow`, and a newcomer should grasp the model in a minute.
- **Simple over easy,** in Rich Hickey's sense: few concepts that don't braid together. Add an abstraction or option only when it pays for its complexity now.
- **Fast enough, measured.** Performance claims rest on measurements of the named scenarios in [docs/performance/strategy.md](docs/performance/strategy.md), not on intuition or a single microbenchmark.
- **Built to last.** File formats, wire formats, public names and error kinds become permanent at release. Change them deliberately, with Brandon's approval, before release rather than after.
- **A good citizen everywhere.** macOS, Linux (including ARM) and Windows behave alike and follow each platform's conventions.

## Hazards

- **The repository is public.** Commits, docs and the Ergo backlog are published when pushed. Keep secrets, private correspondence and personal details about users out of them; describe a user's workload, not their life.
- **Pushed files are forever.** Every clone carries every file ever pushed. Keep archives, raw sample dumps, recordings and build output out of the repository. Raw benchmark evidence belongs in the evidence store, with its checksum in the catalog ([docs/performance/README.md](docs/performance/README.md)). A file that trips the size check in `just check` is almost always in the wrong place.
- **Claims without evidence.** A speedup or a "works on X" needs a reproducible check that records the build, host and settings, and says what it ran on: a VM or emulator is not the hardware it imitates.
- **Other people's work.** Several agents may work in this checkout. Commit only your own change, keep unrelated edits, never discard uncommitted work, and keep release evidence and active Ergo state when cleaning up.
- **Hidden configuration.** Environment variables are for secrets. Settings come from explicit options or defaults Plasmite can derive, and test hooks stay out of release builds, so a stray variable can't change how an installed server behaves.
- **Silent scope growth.** Speculative robustness, extra configuration and new layers cost every future reader. Before adding them, explain the concrete failure they prevent and how likely it is.

## Working practices

- **Keep main green.** `just check` covers formatting, Clippy with warnings denied, the tests and the repository checks; run it before pushing, and run `just release-gate` before merging release work. Justify any new `#[allow(clippy::…)]` in the commit body.
- **Reuse before you measure.** Search the benchmark catalog first. When you do measure, compare builds in matched, alternating rounds on the same host, check every delivered message, and report the spread as well as the median.
- **Clean up after yourself.** Put scratch output in `.scratch/` or `tmp/` and remove it once it has served its purpose. `just check` trims `target/` when it grows past 2 GB.
- **One coherent change per commit,** with a message that says what changed and why.
- **Python tooling uses `uv`,** never `pip`.

## Ergo tasks

Write tasks for someone who hasn't read the planning discussion: the goal, why it matters, and how to tell it's done. Replace shorthand from the conversation before saving. Separate what Brandon decided from what the writer suggests, and label suggested numbers and approaches as starting points.

When you carry out a task, treat Brandon's decisions and the done criteria as binding. Treat approaches, examples, file names and numbers that a task offers as suggestions: if something else serves the stated goal better, do that and say why. If a decision itself looks wrong once you have evidence, bring the evidence to Brandon instead of working around it.

## Project Docs Map
```
docs/
├── README.md                                  — Docs index; start here if you don't know what you need yet
│
│   Top-level reference
├── building.md                                — Build system + vendoring; read when touching build/release tooling
├── cli.md                                     — CLI guide; read when predicting how reads start, gaps, input/output formats, or exit codes
├── cookbook.md                                — Task-oriented examples; read when you want copy/paste CLI workflows
├── agents.md                                  — Read when connecting AI agents through MCP or designing agent handoffs
├── setup-with-an-agent.md                     — Read when setting up Plasmite in a project and showing the person live progress
├── performance/README.md                      — Read before scheduling a benchmark, reusing a result, or saving new evidence
├── performance/strategy.md                    — Read when choosing workloads, load levels, platform coverage, or regression checks
├── performance/local-load.md                  — Read when comparing local writer contention and live delivery under load
├── performance/live-load-model.md              — Read when estimating local delivery for new writer and reader counts
├── performance/retained-reads.md              — Read when timing sequence or timestamp fetch, catch-up, or the first live message
├── performance/catalog.json                   — Read when locating saved results by workload, language, platform, or version
├── performance/2.0-decision.md                — Read when deciding which pool format to ship or comparing 2.0 with 1.3
├── performance/pool-formats/README.md         — Read when comparing plaintext and binary pools or reproducing the matched suite
│   ├── layout-study.md                          — Read when comparing plaintext record layouts or planning large pools
│   └── compression.py                          — Run when measuring compressed backups and JSON-line exports
├── performance/async-https-feed.md            — Read when measuring latency or connection reuse for Python async HTTPS writes
├── performance/results/                        — Read when evaluating plaintext trials and their recorded reports
│   ├── plaintext-cross-language.md             — Read when comparing plaintext and binary application paths across languages
│   ├── plaintext-stored-json.md                — Read when choosing a Python or Node decoder for plaintext reads
│   └── plaintext-optimization.md               — Read when evaluating the plaintext writer experiments against Binary 1.3
├── performance/watcher-capacity/              — Read when measuring idle watchers, delivery or competing short requests
├── performance/udp-transport.md               — Read when assessing UDP versus HTTP delivery, measured latency, or maximum datagram support
├── performance/udp-transport-results/          — Read when checking the raw runs and host setup behind the UDP measurements
├── performance/transport-comparison.md        — Measured transport throughput; read when comparing native API and MCP paths
├── performance/1.0-release.md                  — Read when assessing 1.0 read costs, writer contention, or benchmark results
├── performance/windows-access-1.0.md          — Read when comparing local, HTTP, and MCP access costs on Windows
├── performance/consumer-latency.rs             — Read when reproducing the full-consumer latency measurements
├── performance/language-interfaces.md          — Read when choosing owned views, native copies or explicit batches from measured complete paths
├── performance/language-boundary-results/    — Read when reproducing per-binding ownership and conversion measurements
│   ├── owned-views/README.md                 — Read when comparing owned views, local/UDP streams, forwarding, and runtime costs
│   ├── owned-views/python/README.md          — Read when comparing Python views, native input, owned UDP streams, or wheel coverage
│   │   ├── batches/README.md                — Read when comparing explicit Python batches, forwarding, paced costs, or owner retention
│   │   └── callback-guards/README.md        — Read when checking Python callback closure and physical byte-buffer lengths
│   ├── owned-views/go/README.md              — Read when assessing Go snapshot ownership, typed decoding, sizing, or cgo costs
│   ├── owned-views/go/streams/README.md       — Read when measuring Go view-stream ownership, delivery, and forwarding
│   ├── node-views/README.md                  — Read when assessing JavaScript view access, conversion costs, and native ABI checks
│   ├── portable-views/README.md              — Read when measuring portable Node startup, sparse/full work, copies, or retained WebAssembly (Wasm) memory
│   ├── http-views/README.md                  — Read when comparing HTTP owned views, retained append encodings, receipts, and client/server CPU
│   ├── c-json/README.md                      — Read when assessing direct JSON reads and stored-float correctness
│   ├── wakeups/README.md                     — Read when assessing shared-address waits and independent-reader wakeups
│   ├── append-descriptors/README.md           — Read when assessing borrowed append locking and removed descriptor calls
│   ├── encoding/README.md                     — Read when comparing parse-once encoding and structural size estimates
│   ├── append-receipts/README.md              — Read when evaluating numeric receipts versus complete producer results
│   ├── core-binary/README.md                  — Read when comparing binary validation and writer-handle measurements
│   └── node-owned/README.md                   — Read when evaluating raw buffer transfer and JSON compaction
├── performance/pipe-comparison.md              — Read when comparing a Python pipe with ordinary Plasmite calls
├── performance/pipe-comparison-results/         — Read when checking the raw pipe runs and append timing evidence
│
│   Text-pool proposal
│
│   Docs of record
├── record/vision.md                           — Product scope + principles; read when breaking scope ties
├── record/architecture.md                      — Implementation architecture; read when changing internals or layering
├── record/vocabulary.md                        — Read when reviewing proposed 2.0 names and behavior across interfaces
├── record/testing.md                           — Test strategy + commands; read when adding/fixing tests
├── record/releasing.md                         — Release policy + versioning; read for what/why (mechanics live in release skill)
├── record/upgrading-2.0.md                    — Read when moving any 1.x application, script, HTTP or MCP client to 2.0
├── record/plaintext-format-review.md          — Read when deciding long-lived plaintext limits, JSON semantics, or independent recovery
├── record/distribution.md                      — Supported platforms, install channels, and SDK layout; read when adding a channel or platform
├── ../include/plasmite.h                       — C ABI header; read for stability contract, ownership rules, linking
├── record/serving.md                           — Read when sharing pools, setting browser trust, or operating a secure server
│
│   Dated platform checks
├── validation/README.md                       — Read when finding dated platform checks and their support limits
├── validation/platform-conventions-2026-11-23.md — Read when deciding where 2.0 stores data and how it fits OS conventions
├── validation/mcp-clients.md                   — Read when checking which MCP clients and versions connected over stdio and HTTPS
├── validation/mcp-wake-up.md                   — Read when evaluating resource notifications, sequence catch-up or agent wake-up evidence
├── validation/mcp-wake-up/                     — Run the disposable subscription fixture for the evidence above
├── validation/windows-boot-validation.md           — Read when assessing Windows service and macOS LaunchDaemon checks and their limits
├── validation/debian-vm-validation/               — Read when inspecting collector code and raw VM observations
├── validation/debian-vm-validation.md              — Read when checking Linux service startup, reboot recovery, failed writes, and sensor guidance
│
├── images/README.md                            — Read when reproducing README diagrams or terminal/browser recordings
└── images/ui/                                  — UI screenshots; read when updating docs/UI references

spec/
├── README.md                                   — Spec index; start here for contract navigation
├── v2/SPEC.md                                   — Current contract; read before changing the CLI, API, HTTP, UDP, or Model Context Protocol
├── plaintext/v1/SPEC.md                         — Read when interpreting the plaintext file layout, recovery rules, or extension policy
├── v0/SPEC.md                                  — 1.x CLI contract; read when checking migration behavior
├── udp/v0/SPEC.md                              — User Datagram Protocol (UDP) input contract; read when changing UDP messages or listener behavior
├── udp/v1/SPEC.md                              — Read when changing UDP feed/follow controls, clients, subscriptions, or delivery events
├── api/v0/SPEC.md                               — 1.x public API contract; read when checking migration behavior
├── remote/v0/SPEC.md                            — 1.x HTTP contract; read when checking migration behavior
└── mcp/2025-11-25/SPEC.md                       — 1.x Model Context Protocol (MCP) contract; read when checking migration behavior
```

## Maintaining the Docs Map

Documentation should help readers use or change the current system. Lasting design decisions belong with the architecture, exact behavior in the specifications, and performance claims beside the measurements and runnable benchmarks that support them. Git history preserves superseded plans and investigation diaries, so docs needn't.

Keep the tree above current when docs in `docs/` or `spec/` come and go. Each description tells a reader when to open the doc rather than restating its name, and spells out acronyms on first use.
