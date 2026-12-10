# Testing

Run the cheapest check that covers your change while you work, then widen the net before you push, merge and release.

## What to run

| When | Command | What it adds |
| --- | --- | --- |
| While editing | `cargo check`, then `cargo test --lib <name>` or `cargo test --test <target> <name>` | The one module or target that covers the change. |
| Before every push | `just check` | The repository file-size check, `cargo fmt --all --check`, Clippy with warnings denied, the Rust tests, the plaintext crash and torn-snapshot probes, the standalone Python and Go pool readers, the benchmark-harness and dev-server script tests, version alignment, release-target checks and yyjson integrity. Pull requests run the same command. |
| When a change touches bindings, the C ABI, packaging or cookbook examples | `just integration` | The OSC example, cookbook examples, C ABI smoke and misuse checks, all binding suites, the native-library contract smoke, cross-language artifact checks and the browser UI smoke. Needs Go, Node, Python and `uv`. |
| Before merging, tagging or publishing | `just release-gate` | `check` plus `integration`, a release build of the shared library and the Python wheel install smoke. CI runs it on Linux and macOS for full checks on `main` and on a schedule. |
| Before a release | `just audit` | RustSec advisories, using a database kept under `.scratch/`. `just release-check` runs `release-gate` and `audit` together. |

Run `just fmt` to apply Rust formatting. `just check` reports formatting differences and leaves the source alone. Before compiling, it runs `cargo clean` when `target/` has grown past 5 GiB.

For local checks, install `just`, `jq`, Python 3, Go and the Rust and C toolchains from the [build guide](../building.md). Run `npm ci` in `bindings/node` before the integration checks. Install `cargo-audit` before `just audit`, and give it network access to refresh the advisory database.

GitHub skips CI when a push to `main` only changes prose on the workflow's ignore list. For other pushes, CI checks the paths changed by the whole push. Backlog changes run the repository file check. Allowlisted benchmark reports and catalog changes also run the benchmark catalog verifier.

A small list of platform-specific files adds the existing checks for the affected platforms. Linux includes x64, ARM64 and ARMv7, and Windows includes x64 and ARM64. If the push touches shared code or any unlisted file, or CI cannot read the diff, it runs the full suite. The independent dependency audit runs whenever CI starts and on a daily schedule. To request full CI for the current `main`, open the `ci` workflow in GitHub Actions and choose **Run workflow**.

## Rust test targets

`cargo test --lib` runs the library's unit tests for stored records, append planning, pool I/O and locking, cursor overwrite safety, error mapping, JSON validation, message views and the C ABI. `cargo test --bin plasmite` runs the unit tests for the CLI and server modules.

The integration targets in `tests/` run the real `plasmite` binary or the public Rust API. They share process, terminal, JSON, temporary-pool and server helpers in `tests/support/`. Tests that launch a server can use an OS-assigned port to avoid collisions.

| Target | Covers |
| --- | --- |
| `cli_pool` | Pool lifecycle, metadata, `doctor`, permissions and corrupt files. |
| `cli_feed_fetch` | Local and remote `feed`, input framing, receipts and exact lookup. |
| `cli_follow_duplex` | Local and remote `follow`, filters, positions and cancellation. |
| `cli_duplex` | `duplex` input, independent replies and session end. |
| `cli_history` | Finite history selection and local/remote parity. |
| `cli_pipes` | Complete-message pipes between commands, closed pipes and stream failures. |
| `cli_yaml`, `cli_yaml_stream` | YAML reports and messages, and live YAML delivery. |
| `cli_syntax`, `cli_global_options` | Accepted spellings and the placement of shared options. |
| `cli_help_output` | Help, completions, color, JSON output, error envelopes and exit codes. |
| `cli_tap` | `tap` is rejected as an unknown command. |
| `cli_remote_inspection` | Local and remote pool inspection. |
| `cli_access_output` | `access` output and offline connection discovery. |
| `cli_service`, `cli_service_logs` | Foreground and installed servers, and `serve logs`. The [Windows](#windows) upgrade tests are opt-in. |
| `serve_status` | `serve status` discovery, stale entries and private registry files. |
| `secure_serving` | Server validation, limits, TLS, response headers and MCP over stdio. |
| `secure_sharing` | An access key across a server restart and a fresh client. |
| `access_lifecycle` | Key listing, revocation of open streams and persistence. |
| `browser_access` | Browser sessions against the same access records. |
| `oauth_access` | OAuth discovery and registration policy at the HTTPS endpoint. |
| `remote_integration` | The HTTP protocol and Rust remote client, including errors and continuation across server limits. |
| `udp_input`, `udp_client`, `udp_transport`, `udp_transport_cli` | UDP input, the client, the full transport through a lossy proxy, and the CLI over UDP. |
| `conformance_v2` | The shared 2.0 read cases through the CLI and the Rust API. |
| `public_rust_api` | The public Rust handles: one handle feeding and following, idle readers sharing a handle, pool replacement and UDP option checks. |
| `plaintext_pool` | Plaintext sequence identity, damaged or mixed control records, unknown required features, typed bytes through pipes and forwarding, and batches across a wrap. |
| `serial_bridge` | The Unix serial bridge at 1 kHz, command delivery and oversized frames. |
| `owned_view_streams` | Retained view snapshots across ring overwrite. |
| `lock_smoke` | Several `feed` processes on one pool serialize their writes. |
| `build_version`, `build_version_cargo` | Build identity from Git tags, commits and local changes. |

## Contract checks

`tests/fixtures/conformance/reads.json` defines the 2.0 read cases: starting history, a `since` or `last` selection, optional tags, messages added after the reader opens, and the expected sequences or error kind. `just conformance` runs them through the CLI and the Rust API. The Go, Python and Node suites read the same file. One case checks that 2.0 identifies the Plasmite 1.3.0 fixture and preserves every byte when it refuses to open the file.

The Rust, Go, Node and Python UDP tests share `tests/fixtures/conformance/udp-source.json` for accepted and rejected source labels. They send through a local server and check the stored label. The binding tests also verify that forwarding keeps the message's original source.

`tests/fixtures/owned_views.json` states the intended input rules for message views, and `uv run python tests/owned_view_contract.py` checks that the cases agree with each other. No binding suite reads this file yet; each binding tests views through its own cases. Measurements live in the [language-boundary results](../performance/language-boundary-results/owned-views/README.md).

Run `just mcp-smoke` to check MCP interoperability with the pinned Python SDK. It builds the CLI and checks automatic discovery, then exercises tool calls and resource reads over stdio with both protocol revisions. CI runs it on Linux. When OAuth or client setup changes, repeat the HTTPS sign-in and pool read with Claude Code and Codex using their default protocol settings. See the [agent setup guide](../agents.md#connect-an-agent).

Release package checks open both loopback listeners, verify HTTPS health, stop the foreground server, check its exit status and output, and confirm that both ports close. They also interrupt live readers and check errors such as a missing pool, a busy listener, and a retention gap. The checks exercise both documented cache paths that locate Plasmite before starting a foreground command. On Windows, they send Ctrl+C in a private console. On Unix, they send SIGTERM to the native executable or launcher PID and send Ctrl+C to the runner's process group. ARMv7 runs the native checks under QEMU.

### Damaged plaintext pools

`just check` runs two probes against the debug CLI. `scripts/check_plaintext_process_recovery.py` kills writers mid-append and checks every retained receipt after each reopen. `scripts/check_plaintext_persisted_sectors.py` mixes old and new 4 KiB chunks of a pool across one wrapped append and checks that the CLI and the independent extractor open the intact snapshots and report damage in the rest. Pass `target/release/plasmite` to probe a release build.

`just plaintext-reader-test` checks the independent Python and Go readers against known pool files, including records whose checked length exceeds the file. To run the Python extractor against 256 reproducible mutations, use `python3 -B scripts/check_plaintext_mutations.py`. Each read has a time limit. On Linux the runner also caps the extractor's address space.

The CI `plaintext-fuzz` job generates seed pools from the same fixtures, checks the Python reader, and runs the Rust fuzzer with time and memory limits. To repeat it locally with Rust nightly and cargo-fuzz installed:

```sh
python3 -B scripts/check_plaintext_mutations.py --corpus tmp/plaintext-corpus
cargo +nightly fuzz run plaintext_pool tmp/plaintext-corpus -- -max_len=32768 -timeout=3 -rss_limit_mb=512 -max_total_time=60
```

## Bindings and the C ABI

Each binding loads the major-versioned native library (`libplasmite.so.2`, `libplasmite.2.dylib` or `plasmite2.dll`). The `just` recipes build the library and stage that name with `scripts/stage_versioned_library.sh`, so run binding tests through them:

```bash
just bindings-go-test
just bindings-python-test
just bindings-node-test      # also packs the npm package and runs the remote-only smoke
just bindings-test           # all three plus the Node type check
just bindings-go-contract-test   # Go API contracts without cgo
```

Each suite covers message data and tags, structured errors, retention gaps, views, streams and its UDP client against a child server. Node's suite also checks that runtime exports match `types.d.ts`, and `npm run test:portable` in `bindings/node` checks the bundled WebAssembly core.

`just cross-artifact-smoke` runs after the bindings and CLI are built: Go creates a pool, Node streams a message written by a separate CLI process, and Node, Python and the CLI read each other's messages from one file.

`just abi-smoke` links a small C program against the library and runs `tests/abi_adversarial.c`, which checks documented failure and cleanup behavior such as null arguments and repeated cleanup. On Linux with Clang, `just test-json-sanitizers` runs that harness and the Rust JSON view and C ABI tests with AddressSanitizer and UndefinedBehaviorSanitizer at `-O0` and `-O2`. The harness exercises the documented caller contract in `include/plasmite.h`.

## Windows

To run the Windows private-state and secure-sharing checks locally, use PowerShell:

```powershell
cargo test --release --lib windows_private::tests -- --test-threads=1
cargo test --release --bin plasmite serve_service::windows::tests -- --test-threads=1
cargo test --release --test secure_sharing --test access_lifecycle --test browser_access --test oauth_access -- --test-threads=1
```

The service upgrade tests register and remove disposable native services, so they need an administrator terminal:

```powershell
cargo test --test cli_service windows_upgrade:: -- --ignored --test-threads=1
```

To test an upgrade from an earlier build, pass its executable as a test argument:

```powershell
cargo test --test cli_service windows_upgrade:: -- --ignored --test-threads=1 'previous-exe=C:\path\to\plasmite.exe'
```

## What automated tests cannot show

Tests can check saved service settings, status output and error recovery, but not that a server starts before anyone logs in after a reboot, or that an archive works on physical Raspberry Pi hardware. Those claims need a dated manual check; [validation reports](../validation/README.md) describe how to run and record one.

## Benchmarks

The [benchmarking guide](../performance/benchmarking.md) explains how to run workloads, find reports, and restore sample archives.
