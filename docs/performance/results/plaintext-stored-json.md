# Stored JSON in Python and Node

Python and Node catch up on structured 1 KiB messages faster when they can parse the JSON the pool already holds. Normal feed-and-read handoffs also speed up. Tiny messages and payloads that consist mainly of one large string use the existing decoder.

## Matched local results

The table shows median messages per second across three paired runs on macOS 27.2.1 ARM64 with native Python 3.12.14 and Node 24.21.0. Each run checked 2,400 messages. Both sides used optimized Rust and Node builds and a native Python wheel. The comparison starts from plaintext integration revision `a3a3ea6` and applies the read change in `95882f6`. It does not compare Plasmite releases or measure a network transport.

| Workload | Python before → after | Node before → after |
| --- | ---: | ---: |
| Catch up and decode 1 KiB structured objects | 122,000 → 170,000 | 31,200 → 49,600 |
| Feed a native 1 KiB object, then read and decode it | 51,000 → 59,200 | 15,900 → 18,900 |
| Feed 1 KiB of ready JSON bytes, then read and decode it | 59,300 → 69,500 | 19,500 → 25,800 |
| Catch up and decode 16 KiB text-heavy messages | 100,000 → 100,000 | 25,000 → 25,600 |
| Catch up and decode small messages | 460,000 → 451,000 | 63,600 → 62,800 |

The structured fixture has a short string and 30 nested objects. The text fixture holds an agent-sized string and one small nested field. Feed lanes start a follow before each run and check the sequence and data after each write. Catch-up lanes seed the pool before timing. JSON output lanes format the envelope and check its data bytes. The small binary-pool control and the 16 KiB handoff lanes stayed within the spread across repeat runs.

Parsing every stored JSON payload reduced 16 KiB catch-up throughput by about 53% in Python and 10% in Node. A runtime that needs just one large string can copy it from Plasmite’s checked fields without scanning the JSON text a second time. The accepted implementation chooses the runtime parser for data with at least 32 checked nodes and at most 32 encoded bytes per node. The existing validation already knows the extent of the node tree.

The conformance fixture used the same stored messages for both builds. Python and Node emitted the same complete JSON bytes, including sequence, timestamp and metadata. Both preserved negative zero, signed 64-bit integers, escaped Unicode, a property called `__proto__` and the distinction between binary bytes and an ordinary Base64 string.

## Other interfaces

The C message JSON formatter, which Rust and Python also call, now reuses the stored data span. Rust’s typed decoder already reads the checked value tree and can borrow decoded strings. Switching it to a second JSON parser could change borrowing for escaped strings. Go already reads typed fields from the native checked view and owns the retained records in its heap. A generic JSON decode can change large integer types. Keep those typed paths until a matched benchmark supports a change. The experiment measured neither runtime, nor remote or platform-specific performance.

## Reproduce

Restore the two-language driver and raw samples from the [benchmark catalog](../README.md). Prepare two worktrees with an optimized staged SDK, the release Node add-on and the installed native Python wheel inside `.venv`. Place the SDK CLI at `sdk/bin/plasmite` and the prepared Node package at `bindings/node`. Run `bash run.sh BASE CANDIDATE` with Node 24. The archived `accepted.jsonl` holds the shape-gated runs, and `ungated.jsonl` holds the initial experiment that parsed eligible objects of every shape.
