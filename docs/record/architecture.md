# Architecture

This document explains how the Plasmite implementation is organized and why. The [2.0 contract](../../spec/v2/SPEC.md) defines the public CLI, library, HTTP, UDP and MCP behavior; the [spec index](../../spec/README.md) lists the versioned wire contracts.

## Design principles

Each principle states a condition that would violate it.

**Local-first.** The core layer must compile and pass all tests with no network dependencies. Pool operations never make network calls. A dependency in `src/core` that needs network access is a violation.

**Contract-first.** Public API types, CLI flag shapes and HTTP endpoint paths are frozen within a major version. Internal refactors that preserve observable behavior are always allowed. A change to observable behavior needs a spec update first. Merging a behavior change without the matching spec update is a violation.

**Shared core.** The CLI, API and HTTP server invoke pool and message operations through `src/core` or `src/api`. Duplicating correctness logic across interface adapters is a violation. Shared interface helpers (`pool_paths.rs`, `pool_info_json.rs`, `interface_wire.rs`) exist to prevent parallel implementations.

**Explicit failure modes.** Every error a public interface returns maps to a stable `ErrorKind`. A new failure case adds or reuses an `ErrorKind`. Returning a generic internal error for a condition that has a more specific kind is a violation.

## Layer model

```
Interface layer  →  Core domain layer  →  Platform layer
```

**Interface layer** (`src/main.rs`, `src/cli/`, `src/api/`, `src/serve.rs`, `src/http_v2.rs`, `src/mcp.rs`, `src/udp_input.rs`, `src/abi*.rs`):

- Parses and validates input, invokes core operations and maps results to user-facing formats.
- Uses core storage rules. For example, `plasmite doctor` calls `src/api/validation.rs` to assemble a report from the ring and record checks in `src/core/text_pool.rs`.
- May hold bounded subscription state for selection, routing, leases, cancellation and finite completion. Readers own their durable progress.
- Releases pool mappings and cursors when delivery ends.

**Core domain layer** (`src/core/`):

- Owns storage writes, reads, reader positions, validation, sequencing and corruption detection.
- Never calls interface modules, makes network calls or depends on an async runtime.

**Platform layer** (`memmap2`, `libc`, `windows-sys`, plus the C shims in `c/`):

- Provides memory mapping, file locks, wake-ups and durability primitives.
- Contains no message semantics.

## Module map

The crate builds one library (`src/lib.rs`) and two binaries. `plasmite` (`src/main.rs`) adds the CLI and the server; `pls` (`src/bin/pls.rs`) runs `plasmite` with the same arguments. The C ABI and bindings use the library.

| Path | Role |
| --- | --- |
| `src/core/pool.rs` | Pool files: create, open, map, lock, append, delete. The only code that writes storage. |
| `src/core/plan.rs` | Pure placement planning for an append: where the frame goes and which old frames it drops. |
| `src/core/text_pool.rs` | Plaintext record layout, paired control records, checksums, checkpoints and full validation for `doctor`. |
| `src/core/cursor.rs` | Walks retained records in the ring and reports when a writer overwrites a reader's position. |
| `src/core/notify.rs`, `src/core/notify/` | Best-effort wake-ups using Linux shared-file waits, a Windows event per sequence, and macOS address waits or named semaphores. |
| `src/core/json/` | The Rust interface to the C JSON parser, value validation and Base64 byte fields. |
| `src/core/error.rs` | `ErrorKind`, `Error` and the exit-code mapping. |
| `src/core/ring_layout.rs` | The ring map the web UI draws. |
| `src/api/` | The public Rust API. `client.rs` resolves `PoolRef`s and opens local pools; `message.rs` holds `feed`, `fetch`, `follow` and the shared reader state; `remote.rs` and `remote/` are the HTTP client; `udp.rs` is the UDP client; `access*.rs` and `browser_trust.rs` manage saved connections. |
| `src/view.rs`, `src/view/` | `MessageView`: an immutable JSON snapshot with borrowed node references, Serde support and JSON formatting. |
| `src/interface_wire.rs` | The serialized shapes every adapter shares: message envelope, pool info, bounds, metrics, error names. |
| `src/abi.rs`, `src/abi_*.rs`, `src/abi_borrowed/` | The C ABI in `include/plasmite.h`. `abi_views.rs` exposes snapshots, `abi_builder.rs` encodes runtime values, `abi_borrowed/` serves Go's private snapshots, `abi_remote.rs` adds HTTP pools, `abi_batches.rs` bounded batches. |
| `src/main.rs` | Process entry: parses arguments, builds `CliContext`, prints the final error and exits. |
| `src/cli/args.rs` | The complete clap syntax and help text. |
| `src/cli/mod.rs` | `dispatch`: routes each parsed command to its command-family module. |
| `src/cli/pool.rs`, `doctor.rs`, `feed.rs`, `stream.rs`, `server.rs`, `access.rs`, `utility.rs` | Command families: pool lifecycle; diagnostics; `feed` and `fetch`; `follow` and `duplex`; `serve`; `access`; `version`, `completion` and `mcp`. |
| `src/cli/message_stream.rs` | Splits JSON, YAML, or plain text from stdin into messages. |
| `src/cli/*_support.rs`, `support.rs`, `output.rs`, `context.rs`, `result.rs` | Helpers for the command families, pool-reference parsing, JSON and human output, process-wide context and exit codes. |
| `src/serve.rs` | The axum server: local administration and web UI, HTTPS authorization, MCP over HTTP, the storage-operation budget. |
| `src/http_v2.rs` | The `/pools` routes and the response streams for `fetch` and `follow`. |
| `src/api/notify/shared.rs` | One native wait per watched pool file. Registered Rust callbacks signal changes to the server and async Python. |
| `src/pool_wait.rs` | Adapts pool change callbacks to Tokio and bounds the server's local read work. |
| `src/abi_async.rs`, `bindings/python/plasmite/aio.py` | Async HTTPS and UDP operations and the asyncio bridge. Bounded workers open local readers separately from the workers that read messages. Local followers use the shared waiter, and remote readers wait on network I/O. |
| `src/secure_serve.rs` | Starts the loopback listener and the authenticated HTTPS listener together. |
| `src/udp_input.rs`, `src/udp_wire.rs` | The UDP server and the datagram codec it shares with `api/udp.rs`. |
| `src/mcp.rs`, `src/mcp_stdio.rs`, `src/oauth.rs` | The MCP dispatcher, its stdin/stdout transport, and OAuth for the HTTPS MCP endpoint. |
| `src/access_store.rs`, `browser_session.rs`, `server_private.rs`, `windows_private.rs` | Server identity, access keys and browser sessions, stored in protected files. |
| `src/serve_service.rs`, `src/serve_service/` | Installed servers: shared settings, then systemd and launchd (`unix.rs`) or the Windows Service Control Manager (`windows.rs`). |
| `src/serve_registry.rs`, `activity.rs`, `share_addresses.rs` | `serve status` discovery, current activity, and suggested addresses for the Access page. |
| `c/json_view.c`, `vendor/yyjson/` | The checked C JSON parser interface and its pinned parser source. See [building](../building.md#json-parser-vendoring). |
| `c/notify_shim.c` | The macOS wake-up bridge. |
| `ui/` | Browser pages that `serve.rs` embeds. |
| `bindings/` | Python, Go and Node libraries over the C ABI; Node also ships a WebAssembly core for HTTP use. |

## One request end to end

`plasmite follow https://pools.example.net:9743/chat --tag error` shows every layer.

1. **CLI.** `main.rs` parses the arguments with `cli/args.rs` and calls `cli::dispatch`. `cli/stream.rs::follow` turns the start options into a `Read`, and `cli/support.rs::resolve_pool_target` classifies the reference as a local path, an HTTPS pool or a UDP pool.
2. **HTTP client.** `RemoteClient::open_pool` checks that the pool exists. `RemotePool::follow` sends `GET /pools/chat/follow?tag=error` with the saved access key. The server streams JSON lines. On Unix, the CLI cancels when the downstream reader closes stdout.
3. **Server.** `serve.rs` authorizes the key against `access_store.rs`. `http_v2.rs` takes a live-read slot, returns the pool's identity in the `plasmite-incarnation` header, and streams the read in short turns.
4. **Core.** `api/message.rs` resolves the start and tracks the reader's position. A time start scans retained records in chunks, releasing the read lock between chunks so writers can proceed. At the end of the pool, the server stops reading until the shared pool waiter reports a change. A skipped sequence raises `RetentionGap`.
5. **Back in the CLI.** Each frame reaches `emit_frame`, which writes each message to stdout in the selected format. If the reader falls behind retention, `report_read_gap` prints a notice and reopens at the reported `next_seq`.

For `plasmite feed chat`, the CLI splits stdin into messages, checks their data and prepares JSON bodies. It groups complete messages for a local or HTTPS batch. A local batch takes the writer lock once, places the records in the ring, publishes the new range and wakes waiting readers. Each receipt identifies one record by sequence and time.

## Binding paths

A local feed prepares checked JSON, then copies it into the mapped pool under the writer lock. A local library read copies the retained bytes into an owned snapshot and validates them before the caller sees a message. The table follows the ordinary local calls and shows the major network-specific paths. Asking for a full data object decodes the snapshot into language values.

| Entry point | Ordinary feed | Ordinary read |
| --- | --- | --- |
| [Rust](../../README-crate.md), `Pool::open` | `feed` walks a Serde value, builds the JSON body and returns a receipt on the caller's thread. | `follow()?.recv()` or a `fetch()` loop reads and can wait for a change on the caller's thread. `Message` owns the snapshot. A field can borrow from it, and `data::<T>()` decodes a typed value. |
| [C](../../include/plasmite.h), `pls_pool_open` | `pls_pool_feed_json` takes the caller's UTF-8 JSON, checks it, adds metadata and returns a receipt synchronously. | `pls_pool_follow` or `pls_pool_fetch`, then `pls_reader_next`, read or wait on the caller's thread. Field references borrow from the returned owner. `pls_message_to_json` fills a separate output buffer on request. |
| [Python](../../bindings/python/README.md), `Client.open` | `pool.feed(dict)` walks built-in Python values into a native JSON builder on the calling thread. The installed extension releases the GIL for append and returns two numbers. The ctypes fallback builds a view and takes its receipt. | `pool.follow()` or `pool.fetch()`, then `get()` or iteration, can block that thread. The native wait releases the GIL. Python wraps the returned native owner and builds and caches the Python object when the caller asks for `message.data`. |
| [Async Python](../../bindings/python/README.md), `plasmite.aio.open` | The first open runs on a bounded open worker. Small local dictionaries try the shared builder receipt on the event loop. On contention or larger writes the worker receives the captured builder. Flushes also go to a worker. Single HTTPS feed prepares bytes in Python and awaits a native network job. | `async with pool.follow()` or `pool.fetch()` opens a local reader on an open worker. An unfiltered local pull first tries one small ready record on the event loop. The reader gives other tasks a turn every 64 inline records. Contention, batches and reads that need more work go to a worker. At the live edge the event loop waits for a change callback shared by readers of that pool file. HTTPS and UDP readers await native network jobs and wrap their returned owners. |
| [Native Node](../../bindings/node/README.md), `await openPool(name)` | `await pool.feed(object)` captures values and runs input callbacks on the JS thread. Small local typed feeds try the shared builder receipt inline. Contention, work beyond the append budget, flushes, and network feeds go to a worker. Explicit JSON uses the public C receipt function. | `for await` over `await pool.fetch()` or `follow()` first tries a small ready read on the JS thread. On a miss or contention it queues a read with one of four shared probe workers. A parked per-reader thread can wait for a change and report back to the event loop. A time-based start opens on a worker. After 64 inline records the loop yields to timers and I/O. JS wraps the snapshot and decodes data on demand. |
| [Node HTTPS with saved access](../../bindings/node/README.md), `await openPool(url)` with the addon | The native wrapper also serves this path. The append task sends checked JSON through the Rust HTTP client and returns the receipt. | The native reader pulls a Rust HTTP stream and wraps its checked JSON snapshot. An unavailable record hands off to the worker path. |
| [Node portable HTTP](../../bindings/node/README.md), `await openPool(url, { token })` or `RemoteClient.openPool` | The JS event loop writes object fields into the WebAssembly (Wasm) builder. Ordinary single and batch feeds use the same checked request encoder. Explicit JSON keeps its number tokens, and forwarding uses the existing message snapshot. The client awaits the HTTP response and extracts the receipt. The package also uses this path for URLs when the addon is unavailable. | The JS event loop awaits HTTP chunks and joins split lines. The Wasm parser extracts sequence and timestamp text while building its checked view. JavaScript parses that timestamp and decodes stream controls. JS materializes data from the Wasm owner on demand. Wasm handles JSON in this path, and the server handles the pool file. |
| [Go](../../bindings/go/README.md), `plasmite.Open` | `Pool.Feed` walks the Go value into pinned descriptors. A synchronous cgo call builds and appends JSON. The typed descriptor call returns the sequence and timestamp directly. Explicit JSON uses the public C receipt function. | `Follow` or `Fetch` opens the C reader. `Next(ctx)` waits inside cgo on the calling goroutine's OS thread, with bounded waits for cancellable contexts. Go copies the snapshot out of native memory and can decode it into Go values later. |
| [CLI](../cli.md), `pls feed`, `fetch`, `follow` | The command reads stdin, splits and validates messages, prepares bodies and groups ready input for local or HTTPS batch writes. It prints receipts to stdout. The feed command uses an input worker for piped batches. | The command waits on its local cursor or reads the HTTPS stream. The local compact JSON path can send stored message lines straight to stdout in bounded groups. Human-readable output formats the JSON first. A downstream pipe can make the command wait for stdout. |

### Private C entry points used by the bindings

The public C header defines the supported interface. This inventory lists the
exported `pls_internal_*` symbols, including names behind C header macros,
followed by Go's private exports and header-only wrappers.

| Symbol | Consumers | Purpose |
| --- | --- | --- |
| `pls_internal_async_batch_free` | Async Python | Releases a network batch container and any unclaimed messages. |
| `pls_internal_async_batch_take` | Async Python | Transfers one message owner out of a network batch. |
| `pls_internal_async_http_feed` | Async Python | Starts an HTTPS feed with checked input or raw JSON and returns the receipt through the completion callback. |
| `pls_internal_async_job_free` | Async Python | Drops a pending native job's handle and signals cancellation. |
| `pls_internal_async_network_close` | Async Python | Releases the network reader handle. |
| `pls_internal_async_network_next` | Async Python | Awaits one HTTPS or UDP message through the native runtime. |
| `pls_internal_async_network_next_many` | Async Python | Returns up to a requested number of HTTPS messages through one job. |
| `pls_internal_async_network_read` | Async Python | Opens an HTTPS or UDP reader through the native runtime. |
| `pls_internal_builder_finish` | Python extension and ctypes fallback | Makes a checked view from a populated native builder without writing to a pool. |
| `pls_internal_local_async_read` | Async Python | Opens a local reader and, for follow, subscribes to the shared pool change signal. |
| `pls_internal_message_native_json` | Python extension and fallback, native Node | Borrows stored JSON for full runtime decoding when byte fields and other types allow it. |
| `pls_internal_pool_capture_read_source` | Native Node | Keeps the original file identity or remote reference alive so a worker can open a reader and seek without holding the pool handle lock. |
| `pls_internal_pool_feed_builder_receipt` | Python extension, native Node, C benchmark | Commits typed input and returns a receipt. A bounded attempt can defer with the builder intact for the worker. |
| `pls_internal_pool_feed_builder_view` | Native Node, Python extension and fallback | Commits a builder and returns an owner, or makes a standalone owner when called with no pool. |
| `pls_internal_pool_feed_json` | Native Node and Go JSON-result paths | Feeds JSON and serializes the full committed message into a buffer. |
| `pls_internal_pool_feed_json_view` | Native Node, Python ctypes fallback | Checks raw JSON and returns an owned view after append. |
| `pls_internal_pool_feed_many_builders` | Go, native Node, Python extension and fallback | Commits captured builders as one batch and returns their receipts. |
| `pls_internal_pool_feed_view` | Go, native Node, Python extension and fallback | Commits a checked owner on the same path for both result types. A receipt skips publishing a new owner. Go rechecks its detached bytes before forwarding. |
| `pls_internal_pool_info_json` | Go, native Node, Python | Serializes the current pool description and bounds for binding-side parsing. |
| `pls_internal_pool_is_remote` | Async Python | Selects the local or HTTPS async adapter for a pool handle. |
| `pls_internal_pool_list_json` | Go, native Node, Python | Serializes the pool inventory for binding-side parsing. |
| `pls_internal_reader_try_next_view` | Native Node, async Python | Tries a bounded single-message read without waiting for a lock or a new message. |
| `pls_internal_stream_next_wait` | Native Node and Go JSON stream paths | Returns a serialized message after a blocking or time-limited read. |
| `pls_internal_udp_pool_feed_device` | Python | Sends a device datagram in the selected JSON or raw format. |
| `pls_internal_udp_pool_feed_view` | Go, native Node, Python extension and fallback | Checks the size and forwards a message with its data, byte types, tags and declared source. The datagram omits the sender. |
| `pls_internal_view_external_bytes` | Native Node | Reports snapshot memory to V8 for garbage-collection accounting. |
| `pls_internal_view_from_snapshot` | Native Node, Python extension and fallback | Copies incoming snapshot bytes into a checked native owner with sequence and time. |
| `pls_internal_view_snapshot` | Native Node, Python extension and fallback | Borrows snapshot bytes from an owner for explicit export. |
| `pls_internal_view_stream_next` | Native Node, Python extension and fallback | Pulls one or more message owners with explicit wait, count and byte limits. |
| `pls_internal_views_share_storage` | Go, native Node | Tests whether two owners share backing bytes so the caller can reuse storage or account for it once. |

Go has six private library exports. Their cgo callers keep descriptor memory
valid for the call and free any native owner when they finish with it.

| Go private export | Purpose |
| --- | --- |
| `pls_go_append_nodes` | Walks Go's pinned descriptors and calls the same typed receipt implementation as Python and Node. Raw JSON uses the public C feed. A caller can also request a checked view or capture input for the shared batch call. |
| `pls_go_decode_text_fields` | Reads selected JSON fields into Go's typed output slots. |
| `pls_go_decoder_free` | Releases the compiled field decoder. |
| `pls_go_decoder_new` | Builds a field decoder from a selector and a description of the Go destination fields. |
| `pls_go_text_snapshot` | Returns identity, view offsets, and the metadata and data spans along with the borrowed body. Go copies the body before releasing the owner. |
| `pls_go_data_json` | Formats the checked data range without reopening the envelope. In matched Debian tests this brought Go small-message replay back to 1.3 speed. |
| `pls_go_text_view` | Makes a checked native view when Go needs to pass its stored snapshot back to the library. |

| Go header-only wrapper | Purpose |
| --- | --- |
| `pls_go_append_input` | Calls the descriptor entry point and collects its result and error into one cgo return value. |
| `pls_go_decode_text_result` | Collects the field decoder's status and error. |
| `pls_go_capture_input` | Captures Go descriptors for the shared batch commit. |
| `pls_go_free_buffer` | Frees a public C buffer passed by value from Go. |
| `pls_go_next_view` | Collects the public reader's status, error and borrowed snapshot in one call from Go. |
| `pls_go_prepare_decoder` | Collects the new decoder, status and error. |
| `pls_go_udp_event_destroy` | Frees a UDP event passed by value from Go. |
| `pls_go_udp_next` | Collects a UDP read's status, event, message owner and error. |

### Recommendations for review

- **Use receipt-only writes where the caller consumes only a receipt.** Ordinary typed Go, Node and Python feeds share the native receipt commit. Explicit JSON uses `pls_pool_feed_json`. Go's public options can run caller code, so Go snapshots caller-owned JSON before invoking them. JSON that Go just marshaled already belongs to the binding. [Python receipt measurements](../performance/language-boundary-results/owned-views/python/README.md#native-receipt-without-a-message-view)
- **Keep Node's bounded inline read and its worker path.** A ready read can avoid a thread hop. Keep lock contention, long scans and idle waits off the event loop. The 14,000-record Debian replay took a median of 638 ms with a handoff per record and 72 ms with the bounded inline path in a later run of the same workload. An unrestricted inline experiment blocked on a held file lock for 150 ms. Use the ordinary README loop for further profiling because view creation and full data decoding still add work. [Node scheduling and read measurements](../performance/language-boundary-results/node-views/README.md#ready-local-reads-after-the-fix)
- **Remove parallel JSON-result adapters once benchmarks and callers no longer need them.** The internal JSON feed and stream outputs coexist with public receipts and owned readers. Audit the benchmark controls and Go's private uses before deleting either export. Where a benchmark needs just JSON bytes, compare the public reader plus explicit JSON output against the private stream function. Keep the private path only if it supports a measured workload or a needed behavior. [C read comparisons](../performance/language-boundary-results/c-json/README.md)
- **Use the shared checked encoder for portable HTTP object feeds.** The WebAssembly parser extracts message identity and checks data on reads. JavaScript handles timestamps and stream controls. On writes, the checked encoder builds request JSON directly and preserves exact integers and typed byte fields. Keep the native builder for local writes. [Complete HTTPS feed measurements](../performance/language-interfaces.md#node-single-feeds-and-ready-reads-on-macos)
- **Keep the shared local change signal where many readers sleep.** Python and the HTTP server already share a wait per pool file. Go uses the sync C reader, while Node has private workers and per-reader waits so idle readers stay off Node's shared filesystem and DNS pool. Compare active delivery, idle resource use and cancellation before moving Node to the shared signal. The wait strategy has a cost for idle readers and an observed benefit for a rare active reader. [Node wait measurements](../performance/language-boundary-results/node-views/README.md)

### Caller-thread input capture

For ordinary local object feeds, Node reads JavaScript properties and calls
getters on the JavaScript thread. Asyncio's CPython extension walks the live
dict under the Global Interpreter Lock (GIL). Both take an owned copy before
sending deferred work to a worker so later caller mutations cannot change the
input. The worker can serialize that owned builder and wait for the commit
without touching the caller's object.

On the Apple M5 Pro Mac, Node took 0.55 ms per MiB for one string and
0.95 ms per MiB for 2,048 fields before returning its Promise. The next
asyncio callback ran after 0.06 and 0.20 ms per MiB, respectively. These
medians include capture and the start of worker dispatch. Fifteen samples
per shape checked every stored payload and receipt. Field count and
callbacks also affect the time. [Capture samples](../performance/catalog.json)

## Message representation

Every stored record holds an integrity line and a JSON message line. An
unfiltered local reader can copy up to sixteen ready records while holding
the storage lock. The blocking path budgets 64 KiB for the group, and the
event-loop path budgets 32 KiB. It returns the first record as soon as it has
the group and can use the copied prefix for later calls. An overwrite can
still cause a gap at the first record the reader had yet to copy. The reader
releases the lock before decoding or returning any copied record.

### Immutable message ownership

The libraries return a `Message` that owns an immutable JSON snapshot. `MessageView` (`src/view.rs`) holds the payload and its validation result. Metadata and selected-field reads use those bytes directly. Access to the full data object decodes and caches an ordinary language value. A retained child (`view/owned.rs`) keeps the whole snapshot alive.

C gets retained message owners and borrowed references (`abi_views.rs`). Rust borrows values or takes an owned child. Python and Node keep the message owner alive through its wrapper. Go keeps the snapshot's JSON bytes in its heap. A mutable byte export copies its payload.

Writers validate each input as they encode it. `view/ser.rs` and `abi_builder.rs` read each value once. A forwarded message keeps its data and tags. The destination assigns its own sequence, time and sender. It can reuse the bytes and proof when the stored metadata already matches.

Reader selection and loss checks live in `api/message.rs`. The CLI and wire codecs can format a frame directly. Node's portable client runs the same checked JSON parser in WebAssembly and returns the same JavaScript `Message`.

### JSON output

C message readers keep checked JSON bytes and a yyjson document for field
access. `pls_message_to_json` writes the sequence, time and metadata, then
copies stored JSON data directly when it can preserve the message. Byte
values appear as Base64 strings marked in `meta.types`.

Rust's `message.data::<T>()` decodes into the requested type.
`message.json()` returns the full JSON envelope. Both preserve stored
integer and floating-point values according to their JSON types.

## Errors and wire shapes

`src/interface_wire.rs` holds one internal definition of the stable machine data: message envelopes, pool metadata, retained bounds, metrics, error-kind names and default error mappings. The library and the binary each compile this file privately, so sharing it adds no public Rust API.

A core `Error` owns the facts of a failure: kind, message, hint, path, sequence, offset and source chain. Adapters own presentation. The CLI chooses text or JSON and an exit code; HTTP chooses a status and response body; MCP chooses tool or JSON-RPC error content. A command's own message and hint win over the shared defaults. A `Permission` error can become HTTP 401 or 403 depending on the request's credentials; its kind stays the same.

HTTP handlers return errors through the shared response policy, and each handler keeps its order of authorization, extraction and storage admission visible in its own body.

## CLI structure

```
main.rs → cli::args + cli::dispatch → command-family modules → API/core
                                  ↘ CLI helpers + cli::output + cli::result
```

`main.rs` owns process concerns only. `cli/args.rs` owns syntax and help: root help orients the reader, the [CLI guide](../cli.md) explains shared rules, and command help describes each invocation. `dispatch` converts parsed variants into explicit argument structs for each command family. `CliContext` carries the pool directory, color mode and explicit output format; `CommandResult` carries the exit code back to `main.rs`. Command modules import the helpers they use by name. There is no command framework, service container or handler trait hierarchy, because plain functions with explicit arguments are easier to follow.

Argument modules never execute commands, command modules never exit the process, and CLI helpers never reimplement storage rules.

The CLI keeps `follow --one` so a one-message wait works the same in every shell. It watches its output pipe where the platform can detect a closed reader. On a retention gap it warns and resumes from `next_seq`; library readers raise the gap so the application decides whether its state needs rebuilding. `duplex` opens its reader before sending and keeps receiving after input ends. Command capture is an ordinary shell pipe into `feed --input-format lines`.

The CLI checks each stored message and applies tag filters before emitting
its JSON line. YAML and terminal output format the selected fields for display.

## Pool file layout

A plaintext pool has a guide and description, two publication controls, a
wake hint, sparse checkpoints and a message ring. The guide records where
each region starts. The description holds the application's `about` text
and example. Appends leave both regions alone.

Each ring record starts on a 64-byte boundary and contains an integrity
line and the complete JSON message line. The publication controls name
the retained range. Checkpoints give readers a place to start scanning.
If a checkpoint fails validation, the reader scans from an earlier valid
position. See the [plaintext file specification](../../spec/plaintext/v1/SPEC.md#layout).

## Write and read paths

An append runs in this order (`core/pool.rs`):

1. Validate input and prepare each message body.
2. Acquire the writer lock and read the current publication controls.
3. Plan placement in the ring, including any wrap and records to retire (`plan.rs`).
4. If the write will reuse retained space, publish the reduced range in both controls before overwriting its bytes.
5. Write the new record bytes and any sparse checkpoints at their new positions.
6. Publish the new range, apply the requested durability, release the lock and wake readers.

Invariants:

- The writer holds the lock from planning through publication and releases it before waking readers.
- The controls set the reader's visible range. A record written before publication remains outside it.
- `plan.rs` computes placement from its inputs without mutating the pool.

Deletion takes the same writer lock before removing the file, and an append checks that its path still names the locked file. An open handle to a deleted or replaced pool therefore cannot acknowledge a write that new readers would miss. These checks coordinate Plasmite processes; another program that renames files without the pool lock can still race them.

A point lookup takes a shared lock, captures the visible bounds, uses a cached offset, the newest record address, or a verified plaintext checkpoint, and scans from the retained tail when none of those paths can find the record, and copies the payload before releasing the lock. Reads use the same OS lock as appends. A per-pool mutex serializes read-lock ownership because `flock` belongs to the shared file description. Scans do not copy skipped payloads. A corrupt committed frame returns `Corrupt` instead of retrying forever.

A reader resolves its start position when it opens. `fetch` also records the end boundary then. It checks sequence continuity before tags, so a filtered reader still reports a gap. `follow` defaults to new messages and `fetch` to retained history. Both accept `since`, `after` or `last`. A library lookup is the first item of `fetch(since=seq)`, and CLI `fetch POOL SEQ` is the shell shortcut for it. Each feed, including a forwarded message, gets a new destination sequence and a wall-clock time.

Callers stop readers, choose deadlines, decide whether to retry a write and filter application fields. Plasmite owns position, tag matching and durability because it can apply them while it holds the pool.

### Plaintext publication and recovery

Plasmite 2.0 creates plaintext pools and identifies a 1.x file from its
header before mapping it. Read its retained messages with Plasmite 1.3 and create a fresh pool
for 2.0.

The cutover keeps 64-byte record alignment. Brandon accepted the measured
upgrade performance trade-offs for 2.0. The final candidate check tracks
performance on the named workloads. See the [2.0 decision memo](../performance/2.0-decision.md#plaintext-cutover-decision-pav7oi).

The plaintext ring publishes history through two checked control records.
Before reusing retained space, the writer publishes the retired range and
keeps its sequence high-water mark. It then writes the new record and
publishes its sequence. A reader checks the frame length against the ring
before reading the payload. A damaged control can prevent a normal open.
The offline extractor can export verified records under the surviving
control and reports uncertainty about the latest history. A reader reports
corruption if an unchanged publication claims a message whose frame is
missing or outside the published range. Recovery tests mix old control and
record bytes from before and after an append to check this behavior.

Use a local filesystem for an active pool. A network filesystem or a file
sync tool can bypass the locking and write ordering that local processes
rely on. To copy or sync a pool, stop the processes that use it and take an
offline snapshot. Explicit flush asks the operating system to persist the
mapped writes. Recovery after a power failure depends on which writes the
storage retained. See the [plaintext format](../../spec/plaintext/v1/SPEC.md).

### Wake-ups

On Linux, Windows and macOS 14.4 or later, a reader that reaches the end of the pool sets a bit in a reserved header word. The writer publishes its sequence and clears the bit under the lock, then wakes readers after unlocking if the bit was set. Readers still check the full sequence and their own position after waking.

- Linux waits on the header word.
- macOS waits on the full sequence with Apple's compare-and-wait call (`c/notify_shim.c`), so an older writer still wakes a newer reader. Older macOS releases use named semaphores.
- Windows readers open a named event for the file's identity and observed sequence before setting the bit. The writer signals the event for the sequence it replaced. Readers hold the event until they finish waiting, so a signal just before a reader parks still reaches it.

A bounded recheck recovers a commit if a writer exits before signalling or a wake-up fails. On Linux and Windows, cancellation can also wake a native C reader when the kernel supports the needed wait. Plain cancellation flags, C cancellation on macOS, and kernels limited to a single wait use a 50 ms check. Caller deadlines can shorten any wait.

Correctness never depends on a wake-up. A reader that never receives one can still read retained messages and detects gaps when writers overtake it. Removing wake-ups must leave non-timing tests passing.

The Python asyncio binding shares one native waiter per open pool file. The
waiter uses a Rust callback independent of an async runtime. Python schedules
the wake-up on the event loop with `loop.call_soon_threadsafe()`, then each
reader checks from its own position with its own filter. Sharing the waiter
lets many readers follow a quiet pool without parking a thread for each reader.
A native progress hint can wake readers without the pool lock. The waiter checks the path before waking them and polls the published range when it needs to recover a missed hint. Cancelling one read leaves the other readers waiting.

### Reader handles

Rust and C readers share the reader state in `api/message.rs`. Rust readers borrow their pool; C streams own an independently opened pool, serialize their reader state and expose a separate atomic cancellation signal, so callers keep handles until active reads finish. Node workers share ownership through an active read, so closing a JavaScript wrapper cancels without freeing a worker's handle. A bounded wait can expire without ending the reader or losing its position.

For a single unfiltered local read, Node and async Python try to take the reader and pool
locks immediately. It can return one ready record of up to 32 KiB from the
current cursor position on the caller’s event loop. If the lock is busy or the
read needs to wait, filter, seek or handle a larger record, the binding sends it to
a worker with the same cursor position. A zero message timeout alone cannot
bound lock waits or scan work. During a run of ready records, the reader gives
the event loop a turn every 64 records so timers and I/O can keep running.

## Transports

Every transport adapts requests into the same core calls. Network code and delivery policy stay outside `src/core`. Core helpers such as the native file-identity check serve every adapter and carry no transport state. A future transport must be another adapter, never a second correctness engine.

### HTTP

Clients and the browser use the same `/pools` routes. The pool list streams snapshots when the browser requests `text/event-stream`. The outer HTTP response layer sets `Plasmite-Version: 2` for every route.

Each HTTP listener reserves capacity separately for short storage operations, finite fetches, ordinary MCP requests and live reads. HTTP follows, hosted MCP follow calls and MCP event streams use the live-read budget. Admission returns a busy error when the relevant slots are full.

The listeners share one waiter per watched pool file. The waiter uses the native write notification and checks for missed notifications once per pool. Each live reader keeps its own position and filter, examines a bounded number of records per turn, and releases the worker before it waits for a write or for output space. A reader records the latest notification before reading so a write that arrives during the read prompts another turn. Access revocation, disconnect and shutdown end a live read without waiting for a write.

Fetch keeps its opening end and its response deadline. A follow whose output stalls for 30 seconds reports an error if the connection can deliver it and frees its slot.

JSON streams end with an explicit record. `complete` ends a finite fetch; `error` carries a failure; `cutoff` carries the next unread sequence when a fetch hits the server's deadline. The client reopens at that sequence with the original end boundary and the pool's incarnation, so it never mistakes partial history for a finished fetch or reads from a replaced pool. A connection that ends without a final record raises `Io`.

An HTTP feed returns the committed sequence and time. A batch returns one receipt per record after the server commits the batch. The server stamps keyed writes with the access key name.

### UDP

`plasmite serve --udp` (`udp_input.rs`) routes each datagram to the ordinary append path. A UDP feed reports only that the datagram left the sender; it carries no receipt.

With `--udp-follow`, the server also serves reads. A subscriber first answers a cookie challenge, which proves the server can reach its return address before any pool opens. Readers take bounded turns on the shared live-read workers. They send the stored JSON line, including its sequence and timestamp, on a nonblocking socket. A live reader waits for the pool to change when it runs out of data. Each subscriber renews a lease. Closing the subscription or letting the lease expire ends the read. A finite read releases its pool mapping after its final progress packet, and the receive loop keeps only a small completion record and a file-identity guard until the lease ends, so idle completed reads cost no thread or polling.

The client (`api/udp.rs`) delivers valid matching messages in arrival order, including late and duplicate packets. Only the server can report a known skip or retention gap. A jump in sequence numbers over UDP can mean loss or reordering, so the client delivers later arrivals without trying to repair the stream. See the [UDP receive policy](../../spec/udp/v2/SPEC.md#receive-ordering-and-notices).

A serial bridge uses the same feed decoder as UDP. It verifies each serial frame, then stores readings in short batches. The bridge follows new messages in a separate command pool. It sends raw bytes for a command whose only data field is a byte field named `bytes`, and sends the stored JSON line for every other command. See the [serial frame contract](../../spec/udp/v2/SPEC.md#serial-frames).

## Server state and access

Access records live beside the pool directory in protected `.plasmite-serve` state (`access_store.rs`). Authorization and revocation share one lock, so a revocation bars every later request; live streams wait for their key’s revocation signal and stop when it arrives. OAuth for the HTTPS MCP endpoint (`oauth.rs`) records only the key's ID, so revoking the key also ends its tokens. Saved native connections live under the current OS user (`api/access.rs`); disconnecting removes one destination without contacting the server.

On Windows, server state and saved connections share the helpers in `windows_private.rs`. Creation sets a protected access list for the token user, SYSTEM and administrators before writing secrets. Reads check owner and permissions through the open handle. The server holds the private-state directory and every parent folder open for its lifetime, and a saved-connection operation does the same for its own directory, so no one can swap a folder in the path while it runs. The helpers reject reparse points, hard links and filesystems without access lists. Saved connection values are also encrypted with the Windows Data Protection API (DPAPI) for the current user.

### Installed servers

`serve install` saves the `serve` arguments the owner typed in a `Setup` record (`serve_service.rs`). `effective_args` fills defaults and validates them each time a server starts or reports status, so defaults and validation live in one function and the saved job still reads the way the owner wrote it. Each job is named `net.plasmite.<hash of the pool directory>`.

- **Linux and macOS** (`serve_service/unix.rs`): a systemd unit or LaunchDaemon runs the server as the account that owns the pool directory, restarts it on failure and sets a private umask.
- **Windows** (`serve_service/windows.rs`): the Service Control Manager runs a copy of the executable from a protected directory under Program Files, as a per-pool virtual account `NT SERVICE\net.plasmite.<hash>`, so no password is stored. `server_private.rs` grants that account access to the server state. After a crash, the Service Control Manager restarts the server after 2, 5 and then 10 seconds. If you start and then stop the service while Windows has a crash restart pending, Windows can still run that restart. See [Start a server at boot](serving.md#start-a-server-at-boot). An update turns crash restarts off, stages the new executable in the unused of two install slots (`plasmite.exe`, `plasmite.alt.exe`), switches the service to it, and turns crash restarts back on only once the new server reports ready. If the new server fails to start, the update restores the previous executable, setup and identity. If that repair also fails, the service is stopped and disabled with its backups kept for an administrator.

## Extension rules

- New interfaces reuse `PoolRef` and the core message operations. Parallel pool resolution is a violation.
- New payload conventions keep the envelope (`seq`, `time`, `meta`, `data`). Removing or renaming an envelope field is a breaking change.
- Performance work keeps crash safety and the ability to read a pool without its optional checkpoints.
- A new command or flag must not change the behavior of existing commands.
- Shared code belongs with the invariant it enforces. Delivery and progress policy stay with the interface that owns them: the CLI decides how to report a gap, and browser pages own their displayed rows. A universal message or subscription model would add state without removing those responsibilities.
- Measure sparse reads, full conversion and forwarding separately, including allocation, retained owners and complete producer and consumer work.

## Quality criteria

Each claim is checkable by inspection or test.

- `src/core` has no `async` code and no network dependencies.
- Every public error condition maps to a named `ErrorKind`.
- `plan.rs` has no side effects.
- A pool with an unknown format version produces an actionable error, never a panic or silent access.
- The C ABI stays an adapter: argument translation, error mapping and stream orchestration, with no storage rules of its own.

## Guarantees and non-goals

Guaranteed:

- A stable error-kind surface and exit-code mapping.
- Pool file invariants survive crashes and restarts.

Not guaranteed:

- Hard real-time latency.
- Unbounded retention; pools are bounded rings.
- Compatibility for file details outside the versioned format.
