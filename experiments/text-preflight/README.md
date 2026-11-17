# Reproduce the text-pool decision experiments

These isolated capsules choose initial algorithms for the text-pool implementation.
They change no production backend. Read the
[decisions](../../docs/proposals/text-pool-design/preflight-results.md) for conclusions
and limits before comparing numbers.

## Run the host suite

The recorded host uses macOS ARM64, Node 26.13.0, Go 1.27.3, Python 3.15.2 and Apple
clang 21. The suite needs Node/Python development headers and an adjacent Lite3 source
checkout for its pinned yyjson numeric helper. It installs no packages. Set LITE3_ROOT
if that checkout differs from the default recorded path:

```sh
LITE3_ROOT=/path/to/lite3 python3 experiments/text-preflight/run.py
```

Run from the Plasmite root on the design branch. The HTTP capsule opens a loopback
listener; run it outside a sandbox that prohibits local sockets. The runner builds all
helpers first, then runs timing capsules serially. It writes temporary outputs and
replaces a result only after success and JSON parsing. Build products stay in ignored
build/; tracked results retain raw trials and provenance.

The [manifest](results/provenance.json) records source, fixture, result and binary hashes,
toolchains, commands and trial boundaries. The current guide received a scoped review
follow-up after timing. That record preserves the initial artifact/source in
results/guide-before-review/ and pins the regenerated guide and independent checker
results. Timing inputs stayed unchanged. A fresh suite run uses the corrected current
guide directly and supersedes those host outputs.

## Know what each capsule measures

| Source | Work |
|---|---|
| js_probe.cjs, codecs.cjs | Checked native-input capture/emission; private snapshot to selected/native/JSON results; internal safe-integer facts |
| go/main.go | Go-only fused checking; layered native/Go work; combined native checking/projection; full-tape construction control |
| view_probe.cjs | Matching 64-field reads through repeated scans, visited-object positions and native objects; array cursor/rewind checks |
| storage.c | Hot metadata CRCs, memory clearing/copy kernels, and uncontended file-lock/copy/check read batches |
| wake.c | Cross-process serialized broadcast latency and CPU through binary/text address waits, semaphore-style polling and plain polling |
| http_probe.cjs | Separate loopback client/server processes; identity versus native full replies; span versus contiguous framing; known retained backing capacity |
| toy.py | Current text artifact, whole-file JSON readability and byte-prefix interruption model |
| artifact_check.go | Independent Go CRC32C verification of all current controls, checkpoints and retained records |
| checks.cjs, native/checks.c | Independent fixture/generated projections, byte markers, malformed input, guard-page and sanitizer checks |

The C checker derives from the earlier Lite3-repo experiment. native/origin.json pins
those sources and the external yyjson helper; current source hashes pin the modified
checker. It now supports bounded multi-path projection, safe-integer facts and fast
string runs. The prototype's 16 queries, 128-byte path segments and u32 positions are
capsule limits, not production limits. Go borrows pointer-free plans/result slots only
for synchronous calls.

The full-tape lane measures the extra construction cost without using that tape to
accelerate its separate Go projection. The JS view lane tests position algorithms over
checked strings, rather than a native binding implementation. The byte path includes
extra metadata/projection work. None supplies an optimized whole-platform floor.

The read-batch kernel has prefilled bodies, real file locks and CRC checks, but no
complete ring framing, concurrent producer or fairness result. Store-byte figures count
the literal source operations; compiler dead-store removal and hardware write combining
can change actual stores. The timings cover the compiled controls, not measured memory
bus traffic.

## Reproduce Linux wakeups

Run the same wake.c on Linux:

```sh
cc -O3 -std=c11 -D_GNU_SOURCE experiments/text-preflight/wake.c -o /tmp/plasmite-text-wake
/tmp/plasmite-text-wake > experiments/text-preflight/results/wake-linux.jsonl
```

The recorded Debian 13 ARM64 VM uses Linux 6.12.115 and GCC 14.2.0.
[Its provenance](results/linux-provenance.json) pins the source and raw-result hashes.
The host agent started the previously stopped VM, ran the probe in a temporary
directory, removed its guest files, and shut it down normally.

The hint lives in an actual 64-byte text file. Test-only anonymous shared memory holds
sequence/timestamp/acknowledgement counters. The writer waits for every reader's
acknowledgement before publishing again. This tests serialized wake delivery and a forced
hint wrap; it does not test pool control parsing, saturated throughput or loaded
fairness. The requested timeout is 50 ms; OS scheduling can extend observed time.
Windows has no new measured fast-wake path here.

## Preserve the evidence boundary

fixtures/manifest.json records ten pinned inputs and their original Lite3-repo paths
and hashes. They include intact GitHub, OpenLibrary and USGS response bundles plus
synthetic size and semantic controls. The JS probe constructs additional byte, string,
Unicode and mixed cases deterministically. Runtime/body fixtures remain independent
of any current service response.

results/ contains final saved trials. Sources and binaries use separate build and
correctness phases; no other benchmark runs alongside a measured host capsule. Desktop
load remains uncontrolled. The new guide has independent CRC checks and a model, while
its blind comprehension test and the real implementation remain future backlog work.
Keep all research helpers, corpus and archived inputs out of distributable packages.
