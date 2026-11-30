# Checked portable Node views

The JavaScript HTTP client uses the same checked JSON snapshots and input
builder as the native bindings. JavaScript proxies expose the values, and
the shared Rust and C code parses and writes JSON. Node.js 24 and newer
can load the bundled WebAssembly module directly.

`portable.js` accepts HTTP JSON through `decodeJsonMessage(bytes, seq, ns)`
and checked snapshot input through `decodeMessage(bytes, seq, ns)`.
`encodeMessage(data, tags)` captures input synchronously. The loader
compiles the module on first use before collecting input.
`messageWithIdentity` creates another wrapper over the same snapshot.

The reader validates the complete envelope once and retains the resulting
snapshot. Property lookup, bounded iteration, duplicate-key resolution, exact
integers and JSON formatting use the shared Rust/C implementation. Small stored
integers cross as numbers; unsafe i64s cross as bigint. The adapter reads safe
integer words without creating a temporary bigint, and writes safe integers as
two 32-bit words rather than boxing each value for a Wasm i64 argument.

An explicit `toNative` can use JavaScript's JSON parser when every value
can round-trip through it. Larger integers and byte fields use the shared
value traversal. The view retains its JSON snapshot for its full lifetime.

## Ownership and copies

| Operation | Memory work |
| --- | --- |
| Decode received bytes | One copy into private Wasm memory, then checked admission; no retained caller alias. |
| Read a field/child | A scalar or small Proxy wrapper; children share the original owner. |
| Walk an array | A fixed 16-entry cursor; no collection-sized descriptor buffer. |
| Encode ordinary input | Place UTF-8 strings and byte values in a per-operation workspace, then write their checked JSON representation. |
| Export a JSON HTTP body | One independent Buffer copy out of Wasm memory. |
| Forward a complete message with omitted tags | Copy its existing JSON for the HTTP body and keep the tags. |
| Supply explicit tags or copy a subtree | Write checked JSON directly from the selected values. |
| Make a mutable native/byte export | Copy the requested result. |

Encoded-only producers release their temporary Wasm owner immediately. Read
views use garbage collection: live children retain their full snapshot, and the
last wrapper's finalizer releases it. Linear memory grows in pages and does not
shrink; the allocator reuses freed space. A fixed 256-byte lookup workspace
survives between calls; larger key workspaces free after lookup. New memory views
always follow memory growth, so no stale ArrayBuffer alias reaches the caller.

The module caps linear memory at 1 GiB; the shared writer caps one encoding at
256 MiB. Aggregate live snapshots, temporary encoding copies and allocator
fragmentation can exhaust the module earlier. Garbage collection/finalizers have
no immediate-release guarantee. Diagnostic backing-byte counts exclude owner
metadata, workspace overhead and allocator fragmentation; linear-memory size
reports the whole reserved high-water buffer.

## Maintainer build

Use the repository's pinned Rust toolchain and the official
[WASI SDK 34](https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-34).
Only its compiler, headers and standalone `memchr` object enter the build. C
allocations use Rust's heap; a second libc allocator or WASI startup does not
link into the module. The final import check enforces that boundary. The package
includes the upstream musl copyright notice for the standalone `memchr` code.

```sh
cd bindings/node
rustup target add wasm32-unknown-unknown
WASI_SDK_PATH=/path/to/wasi-sdk-34.0-arm64-macos npm run build:portable
npm run check:portable
npm run test:portable
```

The Rust target follows the [Rust target contract](https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html).
`PLASMITE_PORTABLE_BUILD_DIR` selects an isolated build directory. Set
`CARGO_NET_OFFLINE=true` to reuse cached dependencies without network access.
The build writes the Brotli-compressed `portable/plasmite_core.wasm.br` and a manifest with compiler,
artifact and shared-source hashes. Normal npm installs use those checked-in
files. The remote-only package test packs just the portable runtime and
exercises JSON views, native byte fields and conversion.

The portable crate imports the shared JSON parser and input builder directly.
It uses the same validation and duplicate-key rules as native readers.

The private HTTP `prepareAppend(data, tags)` captures input synchronously and
returns `{payload, message, discard}`. Reading `payload` gives the caller
an independent Buffer. `message` retains the checked JSON that produced it. After receipt,
`messageWithIdentity` supplies committed sequence and time without importing or
validating the body again. On request failure, the caller invokes `discard()`
to free a newly built unpublished owner. Forwarding a whole message with
omitted tags shares the caller's snapshot.
Explicit tags rebuild one owner. Successful requests leave release to the
returned view's lifetime. The encoded-only helper still releases its temporary
owner immediately.

The [package manifest](../portable/manifest.json) records the current artifact's
size, checksum and source hashes. The [performance report](../../../docs/performance/language-boundary-results/portable-views/README.md)
records the artifact and source archive used for the historical measurements.
