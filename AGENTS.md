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
- **Pushed files are forever.** Every clone carries every file ever pushed. Keep archives, raw sample dumps, recordings and build output out of the repository. Raw benchmark evidence belongs in the evidence store, with its checksum in the catalog ([benchmarking guide](docs/performance/benchmarking.md)). A file that trips the size check in `just check` is almost always in the wrong place.
- **Claims without evidence.** A speedup or a "works on X" needs a reproducible check that records the build, host and settings, and says what it ran on: a VM or emulator is not the hardware it imitates.
- **Other people's work.** Several agents may work in this checkout. Commit only your own change, keep unrelated edits, never discard uncommitted work, and keep release evidence and active Ergo state when cleaning up.
- **Hidden configuration.** Environment variables are for secrets. Settings come from explicit options or defaults Plasmite can derive, and test hooks stay out of release builds, so a stray variable can't change how an installed server behaves.
- **Silent scope growth.** Speculative robustness, extra configuration and new layers cost every future reader. Before adding them, explain the concrete failure they prevent and how likely it is.

## Working practices

- **Keep main green.** `just check` covers formatting, Clippy with warnings denied, the tests and the repository checks; run it before pushing, and run `just release-gate` before merging release work. Justify any new `#[allow(clippy::…)]` in the commit body.
- **Reuse before you measure.** Search the benchmark catalog first. When you do measure, compare builds in matched, alternating rounds on the same host, check every delivered message, and report the spread as well as the median.
- **Clean up after yourself.** Put scratch output in `.scratch/` or `tmp/` and remove it once it has served its purpose. `just check` trims `target/` when it grows past 5 GiB.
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
├── building.md                                — Build system, vendoring + release target baselines; read when touching build/release tooling
├── cli.md                                     — CLI guide; read when predicting how reads start, gaps, input/output formats, or exit codes
├── api-examples.md                             — Read when opening a pool, resuming a read, or waiting for a tagged reply
├── cookbook.md                                — Task-oriented examples; read when you want copy/paste CLI workflows
├── agents.md                                  — Read when connecting AI agents through MCP or designing agent handoffs
├── setup-with-an-agent.md                     — Read when setting up Plasmite in a project and showing the person live progress
├── devices.md                                 — Read when sending readings from a microcontroller over UDP or serial, or keeping a pool host running
├── performance/README.md                      — Read for the latest scorecard, release comparison, and links to focused measurements
├── performance/raspberry-pi-2.md               — Read when checking physical ARMv7, SD card and Wi-Fi measurements
├── performance/benchmarking.md                — Read when choosing a benchmark runner, restoring samples, or saving evidence
├── performance/scorecard.md                    — Read when running the matched release workloads or interpreting the headline numbers
├── performance/scorecard-2.0.4.md              — Read when comparing full pools, CPU per message and CLI pipe rates with 2.0.3
├── performance/scorecard-2.0.3.md              — Read when comparing 2.0.3 with 2.0.2 for Go, large C writes or CPU-limited log replay
├── performance/scorecard-2.0.2.md              — Read for the 2.0.2 performance comparison with 2.0.1
├── performance/scorecard-2.0.1.md              — Read when checking the measured 1.3.0 and 2.0.1 release headlines
├── performance/scorecard-2.0.1-follow-up.md    — Read for the large-text, npm startup, and HTTPS reader tests after 2.0.1
├── performance/scorecard-2.0.0.md              — Read when checking the measured 1.3.0 and 2.0.0 release headlines
├── performance/strategy.md                    — Read when choosing workloads, load levels, platforms, or checks
├── performance/catalog.json                   — Read when finding saved results and exact source revisions
├── performance/local-load.md                  — Read when comparing writer contention, batch receipts, device bursts, or live delivery
├── performance/plain-loops.md                  — Read when comparing the documented single-message feed and read loops across languages
├── performance/retained-reads.md               — Read when comparing log catch-up, time-based starts, or binding read costs
├── performance/language-interfaces.md          — Read when comparing how bindings feed, read, and forward
├── performance/2.0-vs-1.3.md                  — Read when comparing 2.0 with 1.3 or checking which workloads got slower
├── performance/live-load-model.md             — Read when estimating local delivery for new writer and reader counts
├── performance/pool-formats/README.md         — Read when comparing pool formats or repeating the matched trials
├── performance/pool-formats/layout-study.md    — Read when comparing record layouts or planning large pools
├── performance/watcher-capacity/README.md      — Read when measuring idle watchers, delivery, or competing requests
├── performance/udp-transport.md                — Read when comparing UDP and HTTPS or checking datagram limits
├── performance/transport-comparison.md        — Read when comparing native and Model Context Protocol paths
├── performance/pipe-comparison.md              — Read when comparing a Python pipe with ordinary Plasmite calls
├── performance/results/2.0-batches.md         — Read when comparing batch throughput and piped feed latency
├── performance/1.0-release.md                  — Read when checking historical read costs and writer contention
├── performance/windows-access-1.0.md          — Read when checking historical local, HTTPS, and Model Context Protocol costs on Windows
├── performance/consumer-latency.rs             — Read when reproducing full-consumer latency measurements
│
│   Docs of record
├── record/vision.md                           — Product scope + principles; read when breaking scope ties
├── record/architecture.md                      — Implementation architecture; read when changing internals or layering
├── record/vocabulary.md                        — Read when looking up API names and behavior across interfaces
├── record/testing.md                           — Test strategy + commands; read when adding/fixing tests
├── record/releasing.md                         — Read when preparing, publishing, verifying or recovering a release, or changing support tiers or versioning
├── record/upgrading-2.0.md                    — Read when copying messages from a 1.x pool to 2.0
├── record/distribution.md                      — Read when installing Plasmite, checking platform requirements, or linking the C SDK
├── ../include/plasmite.h                       — C ABI header; read for stability contract, ownership rules, linking
├── record/serving.md                           — Read when sharing pools, setting browser trust, or operating a secure server
│
│   Dated platform checks
├── validation/README.md                       — Read when finding dated platform checks and their support limits
├── validation/plaintext-recovery.md           — Read when checking evidence for crashed writers, interrupted writes, or independent recovery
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
├── udp/v2/SPEC.md                              — Read when changing User Datagram Protocol (UDP) or serial feeds, subscriptions, or framing
├── api/v0/SPEC.md                               — 1.x public API contract; read when checking migration behavior
├── remote/v0/SPEC.md                            — 1.x HTTP contract; read when checking migration behavior
└── mcp/2025-11-25/SPEC.md                       — 1.x Model Context Protocol (MCP) contract; read when checking migration behavior
```

## Maintaining the Docs Map

Documentation should help readers use or change the current system. Lasting design decisions belong with the architecture, exact behavior in the specifications, and performance claims beside the measurements and runnable benchmarks that support them. Git history preserves superseded plans and investigation diaries, so docs needn't.

Keep the tree above current when docs in `docs/` or `spec/` come and go. Each description tells a reader when to open the doc rather than restating its name, and spells out acronyms on first use.
