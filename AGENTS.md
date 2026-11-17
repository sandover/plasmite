This repository adds Plasmite-specific instructions to the shared global policy
in `~/.config/AGENTS.md`.

## Project Docs Map
```
docs/
├── README.md                                  — Docs index; start here if you don't know what you need yet
│
│   Top-level reference
├── building.md                                — Build system + vendoring; read when touching build/release tooling
├── cli.md                                     — CLI operating model; read when resolving pool refs, input/output modes, or exits
├── cookbook.md                                — Task-oriented examples; read when you want copy/paste CLI workflows
├── performance/udp-transport.md               — Read when assessing UDP versus HTTP delivery, measured latency, or maximum datagram support
├── performance/udp-transport-bench.rs          — Read when reproducing the matched UDP and HTTP transport measurements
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
│   Design audits and proposals
├── proposals/text-pool-design/README.md       — Read when reviewing the proposed text-pool research, scope and adoption decision
├── proposals/text-pool-design/index-research.md — Read when choosing message-index placement, sizing and OS/cache experiments
├── proposals/text-pool-design/end-to-end.md  — Read when tracing each language/operation's computation, copies and ownership
├── proposals/text-pool-design/optimization.md — Read when choosing complete-path optimizations before freezing interfaces and layout
├── proposals/text-pool-design/preflight-results.md — Read when implementing the language, result, layout and wakeup choices selected by focused experiments
├── proposals/text-pool-design/technical-design.md — Read when interpreting the candidate UTF-8 file and its publication/value contract
├── proposals/text-pool-design/worked-example.md — Read when checking exact addresses and message bytes in the candidate reference file
├── proposals/text-pool-design/description-eval.md — Read when reproducing the blind Luna comprehension evaluation and its limits
├── proposals/text-pool-design/astra-review.md — Read when checking the independent review and the corrections it prompted
├── proposals/text-pool-design/implementation-plan.md — Read when executing the hard-cutover backlog and checking its dependencies
├── proposals/text-pool-design/implementation-review.md — Read when checking Astra feedback and the resulting backlog corrections
├── proposals/text-pool-design/eval/           — Read when checking frozen prompts, answer keys, exact fixture bytes and analytical oracles
├── proposals/language-boundary-performance.md — Read when removing conversion and runtime costs across bindings
├── proposals/language-boundary-performance-review.md — Read when checking Opus feedback and ticket revisions
├── proposals/implementation-distillation/      — Read when judging measured implementation simplification proposals
├── proposals/implementation-distillation/implementation.md — Read when checking review decisions and validation of the two implemented follow-ups
│   ├── README.md                              — Read when comparing the five recommendations and their limits
│   ├── service-settings.md                    — Read when considering complete persisted service settings
│   ├── message-path.md                        — Read when evaluating message models or tag-only binary filtering
│   ├── browser-state.md                       — Read when evaluating shared browser subscription state
│   ├── ordered-follow.md                      — Read when evaluating shared local and remote follow processing
│   └── http-handlers.md                       — Read when simplifying ordinary web-handler error propagation
├── proposals/cli-help-system.md               — CLI/help audit and reform model; read before redesigning command discovery
├── proposals/cli-surface.md                   — Proposed command surface; read when reviewing CLI naming, shared rules, or help
├── proposals/mcp-server.md                    — MCP design history; read when revisiting the MCP surface
├── proposals/serve-mcp-native.md              — Secure sharing; read when designing access keys, native connections, or MCP authorization
├── proposals/serve-access-mvp.md              — Earlier access proposal; read when tracing the preceding invitation design
├── proposals/udp-input.md                     — Read when designing User Datagram Protocol (UDP) input, its CLI, or delivery limits
├── proposals/udp-transport.md                 — Read when designing UDP feed and follow across the CLI and native APIs
│
│   Docs of record
├── record/README.md                           — Docs of record index; start here for stable policies and runbooks
├── record/vision.md                           — Product scope + principles; read when breaking scope ties
├── record/architecture.md                      — Implementation architecture; read when changing internals or layering
├── record/testing.md                           — Test strategy + commands; read when adding/fixing tests
├── record/releasing.md                         — Release policy + versioning; read for what/why (mechanics live in release skill)
├── record/upgrading-next-major.md             — Read when migrating duplex sessions, SDK playback, and HTTP tail limits
├── record/upgrading-1.2.md                     — Read when migrating CLI scripts to complete-message pipes and shared formats
├── record/upgrading-1.0.md                     — Read when updating scripts, remote configuration, or Rust clients to 1.0
├── record/distribution.md                      — Supported platforms, install channels, and SDK layout; read when adding a channel or platform
├── ../include/plasmite.h                       — C ABI header; read for stability contract, ownership rules, linking
├── record/windows-boot-validation.md           — Read when assessing native Windows service checks and their support boundary
├── record/debian-vm-validation/               — Read when inspecting collector code and raw VM observations
├── record/debian-vm-validation.md              — Read when checking Linux service startup, reboot recovery, failed writes, and sensor guidance
├── record/serving.md                           — Read when sharing pools, setting browser trust, or operating a secure server
│
├── images/README.md                            — Read when reproducing README diagrams or terminal/browser recordings
└── images/ui/                                  — UI screenshots; read when updating docs/UI references

spec/
├── README.md                                   — Spec index; start here for contract navigation
├── v0/SPEC.md                                  — Command-line interface (CLI) contract; read before changing CLI behavior
├── udp/v0/SPEC.md                              — User Datagram Protocol (UDP) input contract; read when changing UDP messages or listener behavior
├── udp/v1/SPEC.md                              — Read when changing UDP feed/follow controls, clients, subscriptions, or delivery events
├── api/v0/SPEC.md                               — Public API contract; read before changing the API surface
├── remote/v0/SPEC.md                            — Remote protocol contract; read before changing HTTP endpoints/semantics
└── mcp/2025-11-25/SPEC.md                       — MCP contract; read before changing local or direct MCP behavior
```

## Maintaining the Docs Map
When you add, rename, move, or delete a doc in `docs/` or `spec/`, update the tree above.

- Descriptions must answer “read this when…”, not restate the filename.
- Spell out acronyms on first use.

# CI hygiene (required before pushing code)
- Run `cargo fmt --all`.
- Run `cargo clippy --all-targets -- -D warnings`.
- Before push, run and pass `just check`; before merge/release, run and pass `just release-gate`.
- Do not add new `#[allow(clippy::...)]` without explicit justification in the commit body.

# Build hygiene
- Keep current debug artifacts during active development.
- Ensure scratch directories are removed after successful tests.
- Run `cargo clean` after release work. `just check` cleans `target/` itself when it exceeds 2 GB.
- Preserve release evidence, active Ergo state, and all source changes during cleanup.

# Guidance
- no pip in this project -- uv only
