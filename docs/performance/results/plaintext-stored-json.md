# Stored JSON in plaintext pools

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

## Rust and Go

Rust now keeps the checked plaintext snapshot through the local reader. The
previous path translated each record to Lite3, copied those bytes, and
validated the result before returning the message. The reader still checks
the frame and its typed byte fields before handing it to the application.
It exports Lite3 on request.

Go makes one native call for the offsets and text span it needs to take
ownership of the checked message. It keeps one copy of the record in the Go
heap. Both languages keep their typed decoders, which preserve signed
integers and native bytes. Rust can also borrow decoded strings directly
from the checked snapshot.

| Checked local workflow | Small (40 B) | Structured (790 B) | Text (17.2 KiB) |
| --- | ---: | ---: | ---: |
| Rust typed catch-up | 608k → 965k | 197k → 505k | 73k → 123k |
| Rust JSON export catch-up | 521k → 776k | 131k → 441k | 56k → 114k |
| Rust typed handoff | 183k → 209k | 86k → 121k | 35k → 45k |
| Go typed catch-up | 551k → 577k | 267k → 279k | 68k → 69k |
| Go typed handoff | 158k → 164k | 90k → 92k | 33k → 34k |

The table shows median messages per second on the same Mac. Each of nine
Rust pairs and eleven Go pairs read 2,400 messages through the public
bindings. All lanes checked the complete sequence. Rust's JSON lanes also
compared the exact data bytes. The typed lanes checked selected fields
including the maximum signed 64-bit integer, and Rust also ran full-data
decoding and equality checks. Separate integration coverage checks retained
and live reads with escaped borrowed text, native bytes, negative zero,
and CRC failure. Go's clearest gain came on small messages, which crossed
the binding more frequently. The large Go changes stayed within the spread
across runs. C already uses the same checked snapshot to export JSON without
reserializing the stored data. The Rust and Go measurements add no C-only path.

## Native Rust, Python and C on Debian

Seven paired runs compared plaintext revisions `05a6bf74` and
`4305ac28` on the Debian ARM64 VM. The figures show median messages per
second. Each run checked the sequence and the complete data of 2,400
messages. Rust used its public typed decoder, Python used its installed
native extension, and C exported checked JSON and compared the data bytes.
The 16 KiB fixture used a large string with line breaks and a signed
64-bit integer.

| Checked local workflow | Before | After |
| --- | ---: | ---: |
| Rust 16 KiB catch-up | 77,200 | 143,300 |
| Rust 16 KiB feed and read | 37,800 | 50,500 |
| Python 16 KiB catch-up | 74,900 | 78,600 |
| Python 16 KiB feed and read | 33,700 | 34,900 |
| C small catch-up | 937,000 | 965,000 |
| C small feed and read | 374,000 | 379,000 |
| C structured catch-up | 563,000 | 581,000 |
| C structured feed and read | 186,000 | 187,000 |
| C 16 KiB catch-up | 128,000 | 140,000 |
| C 16 KiB feed and read | 47,500 | 50,200 |

Rust gained the most. Python and C stayed within 9% of their earlier
rates. C already exports the checked stored JSON through its public
message API, so its caller needs no extra parser or new API. These
measurements compare the integrated changes across the two revisions.
The [retained-read report](../retained-reads.md#plaintext-read-changes-on-debian)
shows the CLI scan and corruption checks from the same run.

## Reproduce

Restore the two-language driver and raw samples from the [benchmark catalog](../README.md). Prepare two worktrees with an optimized staged SDK, the release Node add-on and the installed native Python wheel inside `.venv`. Place the SDK CLI at `sdk/bin/plasmite` and the prepared Node package at `bindings/node`. Run `bash run.sh BASE CANDIDATE` with Node 24. The archived `accepted.jsonl` holds the shape-gated runs, and `ungated.jsonl` holds the initial experiment that parsed eligible objects of every shape.

Restore the Rust and Go drivers, hashes and paired results with
`python3 scripts/benchmark_catalog.py restore plaintext-stored-json rust-go-mac /tmp/stored-json-rust-go`.
The archive describes how to apply each timed change to the baseline.

Restore the Debian sources, toolchain record, and samples with
`python3 scripts/benchmark_catalog.py restore plaintext-stored-json debian-read-spike /tmp/debian-plaintext-reads`.
