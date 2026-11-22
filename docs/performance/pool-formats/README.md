# Python performance across pool formats

Keep binary as the default for applications that already send large Lite3
messages. On this Mac, 2.0 binary completed 16 KiB Lite3 round trips at 2.4×
the 1.3.0 rate. Plaintext reached 84% of 1.3.0. For small JSON readings, both
2.0 formats were much faster than 1.3.0. At the same 1 MiB pool size,
plaintext held over twice as many small readings and about 21% fewer 16 KiB
Lite3 messages.

## Workloads

- `reading` sends a Python dictionary with a device name, temperature, and
  sequence field. `json-1k` adds a roughly 1 KiB detail string.
- `bytes-64` and `bytes-16k` feed and read Python dictionaries containing
  deterministic random bytes. Plasmite 1.3 Python accepts JSON values through
  its dictionary API. The Lite3 rows cover 1.3's explicit binary path.
- `lite3-64` and `lite3-16k` send pre-encoded Lite3. The harness verifies
  the output on every read. It checks that 1.3 returns the input bytes and
  that both 2.0 outputs preserve native data. The plaintext build converts
  through JSON and Base64.

Throughput is the median of five runs. Feed measures through the producer's
returned sequence. Feed plus read waits for a checked read from a pre-opened
follower before sending the next message. The live test runs a writer at
250 messages/s with one or four separate reader processes. Each reader
checks every message. P95 is the time for 95% of messages to reach the last
reader. Peak memory includes the runtime and pool mappings. Retention counts
constant-size records after the pool wraps.

## Mac, Apple silicon

CPython 3.12.14 and arm64 release libraries running natively. The 2.0 builds
use the native Python extension. The 1.3 build uses its ctypes binding.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 45.9 | 37.4 | 51.509 / 53.516 | 29.5 / 28.8 | 1,826 / 14,664 |
| reading | binary | 225.1 | 152.1 | 0.113 / 0.150 | 27.7 / 27.2 | 1,826 / 14,664 |
| reading | text | 206.7 | 130.7 | 0.143 / 0.132 | 28.1 / 27.5 | 3,967 / 32,197 |
| json-1k | 1.3 | 39.5 | 31.6 | 51.290 / 53.936 | 29.6 / 29.0 | 644 / 5,171 |
| json-1k | binary | 195.8 | 132.5 | 0.127 / 0.172 | 27.9 / 27.4 | 644 / 5,171 |
| json-1k | text | 171.7 | 110.8 | 0.135 / 0.169 | 28.4 / 27.8 | 793 / 6,439 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 214.0 | 144.5 | 0.126 / 0.160 | 27.8 / 27.2 | 1,610 / 12,928 |
| bytes-64 | text | 172.2 | 105.8 | 0.158 / 0.163 | 28.5 / 27.7 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 102.8 | 70.3 | 0.368 / 0.388 | 31.7 / 31.2 | 57 / 464 |
| bytes-16k | text | 35.9 | 23.7 | 0.316 / 0.349 | 33.6 / 33.0 | 45 / 371 |
| lite3-64 | 1.3 | 55.2 | 49.6 | 51.423 / 53.617 | 29.5 / 28.5 | 1,748 / 14,036 |
| lite3-64 | binary | 175.4 | 134.9 | 0.122 / 0.170 | 27.8 / 27.3 | 1,748 / 14,036 |
| lite3-64 | text | 155.3 | 102.7 | 0.151 / 0.197 | 28.4 / 27.7 | 2,644 / 21,465 |
| lite3-16k | 1.3 | 31.8 | 28.0 | 51.559 / 53.244 | 33.5 / 32.4 | 57 / 465 |
| lite3-16k | binary | 90.5 | 66.7 | 0.375 / 0.420 | 31.7 / 31.2 | 57 / 465 |
| lite3-16k | text | 36.2 | 23.6 | 0.320 / 0.364 | 33.7 / 33.0 | 45 / 372 |

Both 2.0 formats delivered every paced message to every reader. With four
readers, both were below 0.5 ms p95 for all workloads. The 1.3 runs were around
53 ms. The large throughput gap between the 2.0 formats matters most when
the producer and consumer need to keep up with continuous large binary data.
The test at 250 messages/s left both formats time to spare on this Mac.

## Byte accounting and smaller binary nodes

An empty message occupies 480 bytes in the binary pool. The frame header
takes 64 bytes and the commit marker takes 8. The 408-byte Lite3 envelope
contains four 96-byte nodes for the root object, the `meta` object, the
empty `tags` array, and the `data` object. Each of the keys `meta`, `tags`,
and `data` takes six bytes with its length tag and terminator. Two padding
bytes per key align the next node. The three-field reading uses 458 payload
bytes and 536 bytes after the frame rounds up to an eight-byte boundary.
A 3,012-byte JSON object with one string used 3,421 payload bytes and 3,496
framed bytes.

The prototype uses the 48-byte, three-key node layout described in the
vendored Lite3 source. It uses a different pool signature so normal builds
reject its files. Python reads the same values. The saved layout and exported
Lite3 bytes differ, so it requires separate files and matching clients.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | binary | 202.6 | 141.4 | — / — | — / — | 1,826 / 14,664 |
| reading | compact | 208.6 | 151.9 | — / — | — / — | 2,845 / 22,849 |
| json-1k | binary | 186.4 | 127.9 | — / — | — / — | 644 / 5,171 |
| json-1k | compact | 187.0 | 123.1 | — / — | — / — | 687 / 5,519 |
| bytes-64 | binary | 206.6 | 131.6 | — / — | — / — | 1,610 / 12,928 |
| bytes-64 | compact | 174.9 | 140.8 | — / — | — / — | 1,882 / 15,115 |
| bytes-16k | binary | 93.7 | 62.5 | — / — | — / — | 57 / 464 |
| bytes-16k | compact | 94.1 | 49.2 | — / — | — / — | 58 / 466 |

The prototype retained 56% more small readings. The 1 KiB and 16 KiB
workloads gained little space, and checked 16 KiB round trips lost
throughput. The experiment accounts for the overhead and gives little
reason to replace the binary format for 2.0.

Shrinking the builder's initial allocation can reduce temporary memory.
The serialized node size sets retention. Reducing the pool index recovers
some space and trades away faster lookups. Storing a compact envelope and
reconstructing the established Lite3 bytes could preserve exports. It
would need a new way to mark and read those records, and would add work to
binary reads.

## Reproduce

The reference revisions are `v1.3.0` (`04db8c0`), `0038ae2` (2.0 binary),
and `8e72329` (2.0 plaintext). Extract them into separate directories named
`1.3`, `binary`, and `text`. Put each full Git commit ID in a file named
`revision` in that directory. Each sample records the OS, interpreter,
architecture, source revision, and library hash.

1. Use standard CPython 3.11 or later. On macOS and Linux, set `BENCH_PYTHON`
   and run `bash build-unix.sh BUILDS` from this directory. Linux needs
   matching Python headers. Use `BENCH_INCLUDE` and `BENCH_ARCH_INCLUDE`
   for headers unpacked outside the system directories.
2. On Windows, build the CLI and library from each revision with the
   toolchain matching CPython. Stage `plasmite2.dll` for 2.0. For each
   2.0 Python source tree, build the extension in place with
   `uv run --with setuptools --with wheel python setup.py build_ext --inplace`.
3. Run `python measure.py BUILDS RESULTS --label HOST --library-arch ARCH`,
   then `python summary.py RESULTS`. Use a fresh results directory for
   each machine or constraint. The driver resumes matching samples.
   It checks the labels and hashes before reusing them.

The compact experiment is commit `255af13`. Build its CLI, library and
native extension in a fourth source directory named `compact`. Run
`measure.py` with `--lanes binary compact --jobs reading json-1k bytes-64 bytes-16k --modes feed handoff retention`.
