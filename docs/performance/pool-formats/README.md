# Python performance across pool formats

These historical measurements compare the binary and plaintext pool
formats considered for 2.0. Plasmite 2.0 uses plaintext. On the test Mac,
the binary candidate completed 16 KiB Lite3 round trips at 2.4×
the 1.3.0 rate. Plaintext reached about 85% of 1.3.0. For small JSON readings, both
2.0 formats were much faster than 1.3.0. At the same 1 MiB pool size,
plaintext held over twice as many small readings and about 21% fewer 16 KiB
Lite3 messages.

See the [record layout study](layout-study.md) when comparing small-message
retention, direct JSON output, or large-file constraints.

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

The Debian VM uses the Mac's processor and virtual storage. Linux resource limits
restrict it for comparison. The main Debian runs used /tmp on tmpfs. The extra
durability run below used the guest’s ext4 virtual disk. Raspberry Pi hardware
remains a separate benchmark.

## Debian 13 VM

CPython 3.13.5 and native arm64 binaries.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 73.5 | 51.1 | 48.008 / 49.585 | 22.7 / 19.9 | 1,826 / 14,664 |
| reading | binary | 569.9 | 262.6 | 0.156 / 0.222 | 22.7 / 19.0 | 1,826 / 14,664 |
| reading | text | 352.6 | 198.0 | 0.209 / 0.252 | 22.7 / 19.8 | 3,967 / 32,197 |
| json-1k | 1.3 | 56.2 | 43.3 | 48.070 / 49.338 | 22.7 / 20.0 | 644 / 5,171 |
| json-1k | binary | 504.9 | 222.3 | 0.175 / 0.222 | 22.7 / 19.2 | 644 / 5,171 |
| json-1k | text | 262.1 | 125.6 | 0.178 / 0.232 | 22.7 / 19.9 | 793 / 6,439 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 558.5 | 256.4 | 0.164 / 0.257 | 22.7 / 19.0 | 1,610 / 12,928 |
| bytes-64 | text | 295.8 | 163.3 | 0.177 / 0.248 | 22.7 / 19.8 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 255.8 | 140.2 | 0.194 / 0.251 | 23.7 / 22.8 | 57 / 464 |
| bytes-16k | text | 37.2 | 22.9 | 0.270 / 0.327 | 25.8 / 24.8 | 45 / 371 |
| lite3-64 | 1.3 | 137.5 | 99.5 | 47.709 / 49.371 | 22.7 / 20.2 | 1,748 / 14,036 |
| lite3-64 | binary | 326.1 | 212.2 | 0.169 / 0.219 | 22.7 / 19.8 | 1,748 / 14,036 |
| lite3-64 | text | 213.0 | 130.9 | 0.179 / 0.264 | 22.7 / 20.4 | 2,644 / 21,465 |
| lite3-16k | 1.3 | 50.8 | 40.6 | 47.908 / 49.546 | 24.3 / 23.5 | 57 / 465 |
| lite3-16k | binary | 203.9 | 129.0 | 0.203 / 0.242 | 23.9 / 22.8 | 57 / 465 |
| lite3-16k | text | 35.5 | 22.4 | 0.278 / 0.327 | 25.9 / 25.0 | 45 / 372 |

## Debian with one vCPU

All workers shared one vCPU.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 73.4 | 54.0 | 48.279 / 50.320 | 23.1 / 19.8 | 1,826 / 14,664 |
| reading | binary | 587.2 | 279.3 | 0.110 / 0.211 | 23.1 / 19.0 | 1,826 / 14,664 |
| reading | text | 385.5 | 210.2 | 0.088 / 0.207 | 23.1 / 19.8 | 3,967 / 32,197 |
| json-1k | 1.3 | 63.2 | 44.3 | 48.561 / 50.159 | 23.1 / 20.0 | 644 / 5,171 |
| json-1k | binary | 516.4 | 248.5 | 0.104 / 0.216 | 23.1 / 19.2 | 644 / 5,171 |
| json-1k | text | 278.2 | 150.9 | 0.107 / 0.254 | 23.1 / 20.0 | 793 / 6,439 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 562.7 | 267.9 | 0.107 / 0.217 | 23.1 / 19.0 | 1,610 / 12,928 |
| bytes-64 | text | 300.4 | 165.0 | 0.126 / 0.301 | 23.1 / 19.8 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 274.1 | 147.6 | 0.109 / 0.252 | 23.9 / 23.0 | 57 / 464 |
| bytes-16k | text | 37.5 | 24.4 | 0.180 / 0.379 | 25.8 / 24.9 | 45 / 371 |
| lite3-64 | 1.3 | 133.7 | 95.3 | 47.942 / 49.801 | 23.1 / 20.2 | 1,748 / 14,036 |
| lite3-64 | binary | 325.7 | 206.9 | 0.120 / 0.255 | 23.1 / 19.8 | 1,748 / 14,036 |
| lite3-64 | text | 223.7 | 138.4 | 0.144 / 0.292 | 23.1 / 20.4 | 2,644 / 21,465 |
| lite3-16k | 1.3 | 48.5 | 43.0 | 47.802 / 49.897 | 24.4 / 23.6 | 57 / 465 |
| lite3-16k | binary | 218.6 | 138.3 | 0.148 / 0.305 | 24.0 / 23.0 | 57 / 465 |
| lite3-16k | text | 38.3 | 22.9 | 0.167 / 0.380 | 25.9 / 25.0 | 45 / 372 |

## Debian under CPU and memory limits

The group had 25% of one vCPU and 512 MiB of memory. Some short runs could finish within one 25 ms allocation. Use the sustained run to judge steady CPU cost.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 19.9 | 13.5 | 48.119 / 49.252 | 22.9 / 19.8 | 1,826 / 14,664 |
| reading | binary | 90.0 | 76.9 | 0.097 / 0.201 | 22.9 / 19.0 | 1,826 / 14,664 |
| reading | text | 83.1 | 69.1 | 0.121 / 0.175 | 22.9 / 19.8 | 3,967 / 32,197 |
| json-1k | 1.3 | 16.2 | 11.3 | 47.855 / 49.725 | 22.9 / 20.0 | 644 / 5,171 |
| json-1k | binary | 442.8 | 71.1 | 0.112 / 0.184 | 22.9 / 19.1 | 644 / 5,171 |
| json-1k | text | 73.7 | 37.8 | 0.131 / 0.171 | 22.9 / 19.9 | 793 / 6,439 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 89.4 | 75.4 | 0.170 / 0.211 | 22.9 / 19.0 | 1,610 / 12,928 |
| bytes-64 | text | 78.8 | 40.5 | 0.126 / 0.234 | 22.9 / 19.8 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 254.4 | 143.6 | 0.155 / 0.208 | 23.8 / 22.8 | 57 / 464 |
| bytes-16k | text | 9.6 | 6.5 | 0.183 / 0.289 | 25.8 / 24.9 | 45 / 371 |
| lite3-64 | 1.3 | 38.6 | 26.2 | 48.040 / 49.319 | 23.1 / 20.2 | 1,748 / 14,036 |
| lite3-64 | binary | 80.6 | 43.0 | 0.128 / 0.163 | 23.1 / 19.8 | 1,748 / 14,036 |
| lite3-64 | text | 72.1 | 27.9 | 0.205 / 0.221 | 23.1 / 20.4 | 2,644 / 21,465 |
| lite3-16k | 1.3 | 10.4 | 10.2 | 47.922 / 48.996 | 24.2 / 23.5 | 57 / 465 |
| lite3-16k | binary | 23.8 | 22.3 | 0.176 / 0.221 | 24.0 / 22.9 | 57 / 465 |
| lite3-16k | text | 10.0 | 5.2 | 0.226 / 0.467 | 25.9 / 25.0 | 45 / 372 |

## Debian under limits, sustained 16 KiB Lite3

The same limits, with 50,000 messages per throughput sample.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| lite3-16k | 1.3 | 12.6 | 10.2 | — / — | — / — | — / — |
| lite3-16k | binary | 69.8 | 38.5 | — / — | — / — | — / — |
| lite3-16k | text | 9.6 | 5.7 | — / — | — / — | — / — |

## Debian with an explicit flush after each write

One run per supported workload, with the guest’s default memory-backed temporary directory.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 79.3 | 51.4 | 47.773 / 49.164 | 22.7 / 19.9 | 1,826 / 14,664 |
| reading | binary | 487.6 | 251.6 | 0.147 / 0.196 | 22.7 / 19.0 | 1,826 / 14,664 |
| reading | text | 363.6 | 206.2 | 0.108 / 0.157 | 22.7 / 19.7 | 3,967 / 32,197 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 466.3 | 244.2 | 0.107 / 0.226 | 22.7 / 19.0 | 1,610 / 12,928 |
| bytes-64 | text | 294.0 | 164.0 | 0.173 / 0.201 | 22.7 / 19.7 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 252.0 | 150.3 | 0.192 / 0.170 | 23.8 / 22.7 | 57 / 464 |
| bytes-16k | text | 40.1 | 25.6 | 0.184 / 0.463 | 25.8 / 25.0 | 45 / 371 |

## Windows 11 VM

CPython 3.13.15 and x86-64 release binaries running under emulation on an ARM64 guest.

| Job | Pool | Feed k/s | Feed + read k/s | 1 / 4 reader p95, ms | 4-reader peak MiB, writer / reader | Retained at 1 / 8 MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| reading | 1.3 | 12.2 | 9.5 | 48.591 / 50.422 | 39.9 / 38.6 | 1,826 / 14,664 |
| reading | binary | 29.7 | 19.8 | 0.451 / 0.738 | 40.6 / 39.4 | 1,826 / 14,664 |
| reading | text | 23.9 | 16.8 | 0.541 / 0.430 | 40.5 / 39.5 | 3,967 / 32,197 |
| json-1k | 1.3 | 11.4 | 8.8 | 48.192 / 50.130 | 40.0 / 38.7 | 644 / 5,171 |
| json-1k | binary | 29.1 | 19.8 | 0.316 / 0.633 | 40.6 / 39.4 | 644 / 5,171 |
| json-1k | text | 22.9 | 16.4 | 0.336 / 0.779 | 40.5 / 39.5 | 793 / 6,439 |
| bytes-64 | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-64 | binary | 29.4 | 19.9 | 0.322 / 0.837 | 40.8 / 39.3 | 1,610 / 12,928 |
| bytes-64 | text | 23.2 | 15.4 | 0.484 / 0.654 | 40.6 / 39.3 | 2,267 / 18,398 |
| bytes-16k | 1.3 | n/a | n/a | n/a | n/a | n/a |
| bytes-16k | binary | 25.6 | 16.5 | 0.461 / 0.553 | 43.8 / 42.6 | 57 / 464 |
| bytes-16k | text | 9.6 | 6.3 | 0.577 / 0.771 | 45.5 / 44.2 | 45 / 371 |
| lite3-64 | 1.3 | 16.0 | 13.3 | 48.226 / 50.193 | 40.1 / 38.9 | 1,748 / 14,036 |
| lite3-64 | binary | 26.2 | 19.0 | 0.535 / 0.753 | 41.3 / 39.5 | 1,748 / 14,036 |
| lite3-64 | text | 21.4 | 15.0 | 0.518 / 0.576 | 41.5 / 39.3 | 2,644 / 21,465 |
| lite3-16k | 1.3 | 10.5 | 8.8 | 48.338 / 50.266 | 43.0 / 41.8 | 57 / 465 |
| lite3-16k | binary | 24.5 | 15.9 | 0.442 / 0.800 | 44.1 / 42.8 | 57 / 465 |
| lite3-16k | text | 9.4 | 6.0 | 0.506 / 0.619 | 45.7 / 44.4 | 45 / 372 |

## Debian ext4 virtual disk

One 500-message run per format and workload, with pools on the virtual disk.
Each pair reports fast mode followed by flush mode.

| Job | Pool | Feed k/s | Feed + read k/s |
| --- | --- | ---: | ---: |
| reading | 1.3 | 60.1 / 6.7 | 52.1 / 5.4 |
| reading | binary | 504.8 / 5.8 | 244.2 / 6.9 |
| reading | text | 368.6 / 18.8 | 189.8 / 20.5 |
| bytes-64 | 1.3 | n/a | n/a |
| bytes-64 | binary | 516.9 / 5.1 | 242.6 / 6.3 |
| bytes-64 | text | 290.1 / 21.4 | 162.9 / 19.1 |
| bytes-16k | 1.3 | n/a | n/a |
| bytes-16k | binary | 165.7 / 3.0 | 96.1 / 2.9 |
| bytes-16k | text | 36.4 / 12.7 | 22.1 / 10.6 |

Flush dominated the throughput cost on the virtual disk. Binary flushes
the frame, index, and header separately. Plaintext flushes the mapping once
after publication and promises no ordering across power loss. The two
flush results measure those implementations and do not establish equal
crash behavior.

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

## What the first comparison favored

The first comparison favored retaining binary for large Lite3 transfers.
[Plasmite 2.0 compared with 1.3](../2.0-vs-1.3.md) shows the cost alongside the
JSON workloads and the value of readable pool files. Throughput and
retention varied by payload. At 250 messages/s, every reader received
every message on all three platforms.

| Host | 2.0 binary vs 1.3, 16 KiB Lite3 | 2.0 plaintext vs 1.3, 16 KiB Lite3 |
| --- | ---: | ---: |
| Mac | 2.39× | 0.85× |
| Debian | 3.18× | 0.55× |
| Debian, one vCPU | 3.22× | 0.53× |
| Debian, limited (sustained) | 3.79× | 0.56× |
| Windows | 1.81× | 0.68× |

- **Binary only** keeps a single format and the fastest measured large
  Lite3 round trips. It gives up a self-describing pool that stock text
  tools can recover.
- **Plaintext opt-in** gives small JSON workloads a longer history at a
  fixed file size and lets users choose file readability where it matters.
  Large native binary values use Base64 and cost throughput and space.
- **Plaintext default** makes files inspectable without a format choice.
  New pools for existing Lite3 applications would take the conversion cost
  unless the operator requested binary. The results favor an explicit choice.

The [benchmark catalog](../catalog.json) lists each saved Mac, Debian and
Windows dataset, including the constrained Debian runs. The raw samples
include source revisions and library hashes. [Reproduce](#reproduce)
explains how to restore an existing dataset or repeat a run.

## Remove the extra scan on byte handoffs

The checked JSON parser already rejects a raw NUL. Letting it handle that
during the normal parse saves one input scan. If parsing fails, Plasmite
still returns the same raw-NUL error. The change preserves the file
format, native byte fields, and exact Lite3 output.

On the Mac and Debian, the change raised checked 16 KiB handoff rates
by 4–7% and PNG handoff rates by 4–8%. The 64 B lanes stayed within 1.5%.
The matched runs used 1.3.0 and the same plaintext candidate before and
after the parser change. Each cell shows median messages per second for
**1.3.0 / before / after** across seven interleaved rounds. Native-byte
Python rows show the two current builds because Python 1.3.0 offers only
the explicit Lite3 route.

| Application path | Mac (msg/s) | Debian ARM64 (msg/s) |
| --- | ---: | ---: |
| Rust Lite3, 64 B | 59,507 / 136,389 / 135,687 | 237,609 / 229,832 / 228,334 |
| Python Lite3, 64 B | 52,863 / 101,799 / 101,718 | 108,482 / 136,922 / 137,710 |
| Python native bytes, 64 B | — / 122,220 / 121,937 | — / 185,130 / 184,585 |
| Rust Lite3, 16 KiB | 27,235 / 36,957 / 38,705 | 35,975 / 31,804 / 33,498 |
| Python Lite3, 16 KiB | 33,192 / 33,315 / 34,609 | 48,123 / 36,469 / 38,274 |
| Python native bytes, 16 KiB | — / 35,707 / 37,156 | — / 39,427 / 42,092 |
| Rust Lite3, 192 KiB PNG | 4,023 / 4,317 / 4,613 | 3,775 / 4,223 / 4,552 |
| Python Lite3, 192 KiB PNG | 7,265 / 4,194 / 4,513 | 7,003 / 3,293 / 3,435 |

Plaintext now beats the 1.3.0 Rust image handoff on both hosts. Python
images remain slower on both, and both explicit 16 KiB lanes still trail
1.3.0 on Debian. The profiles below put much of the remaining plaintext
work in JSON parsing, Base64 conversion, and checksums. The biggest
remaining opportunity is to avoid repeat parse and conversion work when
producing the feed receipt and reading back the committed message.

The [catalog](../catalog.json) stores the exact build revisions and hashes,
source patch, checked workload, and per-trial results under
`pool-formats/typed-byte-parser-mac-debian`. A second Mac run reproduced
the gains and flat 64 B rates.

## Reuse byte fields in a plaintext feed receipt

A Lite3 write into a plaintext pool starts with checked native byte fields.
The writer encodes those fields into the stored JSON. It now copies the
original byte fields into the receipt, which saves decoding the Base64 it
just wrote. Pool readers still decode and check stored byte fields.

Seven matched trials per workload on each host followed each message
through the public Python API and checked its sequence and complete
payload. Before timing,
both 2.0 builds also returned byte-identical Lite3 from the write receipt.
Each cell gives messages per second for **1.3.0 / before / after** and the
median paired change between the two 2.0 builds. The 1.3 binding offers an
explicit Lite3 input path for this comparison.

| Checked Python handoff | Mac | Debian ARM64 VM |
| --- | ---: | ---: |
| Lite3, 64 B | 51,237 / 99,666 / 99,663 (-0.3%) | 102,518 / 133,523 / 132,074 (-0.5%) |
| Lite3, 16 KiB | 32,533 / 33,716 / 35,368 (+6.0%) | 46,014 / 36,530 / 38,508 (+6.0%) |
| Lite3, 192 KiB PNG | 7,127 / 4,327 / 4,793 (+9.6%) | 6,783 / 3,352 / 3,545 (+5.8%) |
| Native bytes, 64 B | — / 121,082 / 120,038 (-0.7%) | — / 180,171 / 181,168 (+0.3%) |
| Native bytes, 16 KiB | — / 36,129 / 38,388 (+6.1%) | — / 40,882 / 43,599 (+6.7%) |

The largest gains came from images and 16 KiB payloads. Both 64 B lanes
stayed within 1% on both hosts. The image handoff still trails 1.3 on both
hosts, and Debian’s explicit 16 KiB lane still trails 1.3.

The [catalog](../catalog.json) records the source revision, patch, runnable
fixture, artifact hashes, and checked samples under
`pool-formats/python-receipt-byte-reuse`.

The same change helped Rust through its public Lite3 read and write calls.
In seven matched Debian runs, the 16 KiB handoff improved from 34,516 to
36,809 messages per second. The matched 1.3.0 build reached 36,238. The PNG
handoff improved from 4,565 to 5,041, and the 64-byte result held steady.
The Mac showed gains in the same larger workloads during a diagnostic run
that overlapped a guest build. The archive records both hosts and the
byte and sequence checks under `pool-formats/rust-receipt-byte-reuse`.

## Sparse tag reads

On an ARM64 Mac, the plaintext CLI scanned 65,536 retained records with one
tag filter. Both readers returned the expected sequence and message number for each
match. The 2.0 variants also emitted identical bytes from the same pool.
Each row reports the median ratio across nine randomized rounds.

| Payload | Match rate | Plaintext before the change vs binary 1.3.0 | Checked tag scan vs unchanged plaintext |
| --- | ---: | ---: | ---: |
| Small JSON | 1% | 3.50× | 1.38× |
| Small JSON | 0.1% | 3.74× | 1.45× |
| 2.4 KiB prompt | 1% | 1.96× | 1.10× |
| 2.4 KiB prompt | 0.1% | 2.01× | 1.12× |

The checked scan reads writer-formatted metadata without allocating tag
strings. It validates each record's checksum and the full JSON object,
including the ones it filters out. Escaped strings and typed fields use the
general parser. The unchecked experiment skips JSON validation on known tag
misses. It reached 1.69–2.18× the unchanged plaintext speed and could hide a
damaged record.

The production change also recognizes source and sender labels. Compared
with the integrated plaintext baseline, the final implementation raised
sparse reads by 40–45% for small JSON and 10–12% for prompts. After warming
the small-record readers, unfiltered throughput stayed within 0.7% and
all-match throughput stayed within 1.3%. Prompt unfiltered and all-match
throughput stayed within 0.4% in the original acceptance run.

A checked scan for fixed text inside the payload came within 1% on small
JSON and ran 4–5% slower on prompts. The benchmark searched for exact JSON
spellings of a known field and value. The measured result gives little reason
to add a content filter to the CLI.

Restore the trial harness, source patch, and raw samples with
`python3 scripts/benchmark_catalog.py restore pool-formats tag-filter-mac /tmp/plasmite-tag-study`.

## Where local workflows spend time

We profiled both storage formats in the same 2.0 candidate, `bc3d78ac`,
on an ARM64 Mac and the Debian ARM64 virtual machine. Rust and native
Python checked each sequence and read the complete value on each handoff.
The CLI fetched and checked 8,192 retained 16 KiB records per run, eight
times per format. The table gives shares of samples across those hosts
and languages, rounded to whole percentages.

| Workflow | Binary 2.0 | Plaintext 2.0 |
| --- | --- | --- |
| Publish a small reading | File identity and locks or wakeups accounted for 37–81% of samples. | File identity and locks or wakeups accounted for 25–60%. Parsing and writing record controls added 10–20%. |
| Publish and read 16 KiB text | File checks, locks, copies and comparisons appeared most often. | JSON parsing took 26–30%. Checksums took 7–17%. |
| Publish and read a 16 KiB binary field, using Lite3 or native Python bytes | Copies, comparisons and synchronization led. Python itself took 12–24% on the Lite3 and native-field paths. | JSON parsing took 21–27%. Base64 took 14–18%, checksums 6–18%. |
| Publish and read a 192 KiB PNG using Lite3 | Copies and comparisons accounted for 71–83% on Mac. Debian could name 18–24% as copies or comparisons. | JSON parsing took 25–35%, Base64 19–24%, and checksums 12–19%. |
| CLI catch-up with 16 KiB records | The Mac spent most of its sampled time writing to the pipe. Debian attributed 15% of samples to JSON output encoding. | JSON parsing took 24–28% and checksums 13–14%. |

Here, copies and comparisons include the consumer checking each returned
payload. The Mac sampler counts elapsed time, including waits on the CLI's
output pipe. Debian samples the active instruction during CPU time and
leaves many addresses in stripped system libraries unnamed. That includes
63–65% of binary image samples. Treat each share as a hotspot within its
own run. Use the matched throughput and latency results above and in
[the retained-read report](../retained-reads.md) to compare builds.

The existing small-reading fixture fits in 256 plaintext bytes. It spends
180 bytes on the checked prefix, 72 on the JSON body, two on the closing
brace and newline, and two on alignment. The same binary reading takes
536 framed bytes. An empty binary record takes 480. Global indexes and
guide space affect how many records fit in the pool.

1. **Avoid repeat JSON work when reading history.** Checked JSON output
   has the broadest opportunity across languages and the CLI. Validate the
   structure and byte markers before returning the stored JSON. Timestamp
   starts and tag misses still need coverage.
2. **Remove redundant encoding and decoding of binary fields.** Base64
   and the JSON surrounding it both appear in the large-payload profiles.
   Keep the exact input and output bytes in these comparisons and measure
   allocation and copying with full messages.
3. **Keep small-message improvements focused on the publication path.**
   File identity, locking and wakeups lead the small samples. The compact
   record study is the place to test lower framing overhead. Keep the
   existing replacement detection and reliable delivery in any test.

The [catalog](../catalog.json) records the full stacks, parsed samples,
exact artifact hashes, fixture generator and source under
`pool-formats/cost-map-mac-debian`. The earlier `mac-checked-rust-profile`
dataset compares a standalone binary build with an earlier text branch
and shows the same main hotspots.

## What the Rust profiles showed

Six ARM64 Mac stack samples compared checked Rust publish and handoff
operations on the earlier 2.0 binary and plaintext candidates. File
identity checks and locking dominated small publishes in both. JSON
parsing and escaping took the most time during the plaintext prompt
handoff. JSON parsing and Base64 conversion topped the native byte
handoff. The binary handoff mostly spent time on file checks, locking,
and copies. The [benchmark catalog](../catalog.json) records the source
revisions and raw samples under `mac-checked-rust-profile`.

## Reproduce

Restore the original runner to a scratch directory. The four scripts
match the files at Git revision `f965418d`, as recorded in the catalog.

```sh
python3 scripts/benchmark_catalog.py restore release-2.0-decision debian /tmp/plasmite-format-runner
```

Run the remaining commands from that directory. The reference revisions
are `v1.3.0` (`04db8c0`), `0038ae2` (2.0 binary), and `8e72329`
(2.0 plaintext). Extract them into separate directories named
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
   each machine or constraint. To reuse a saved dataset or resume a run, point
   the driver at its results directory. It checks the recorded settings and
   fixtures, then reports how many samples it reused or measured.

To reproduce the sustained run, apply the resource limits before running
`measure.py` with `--jobs lite3-16k --modes feed handoff --throughput-count 50000`.

The compact experiment is commit `255af13`. Build its CLI, library and native extension with
`bash build-unix.sh BUILDS compact` after extracting it into `compact`. Run
`measure.py` with `--lanes binary compact --jobs reading json-1k bytes-64 bytes-16k --modes feed handoff retention`.

## Compression for copies and catch-up

Zstandard shrank a stopped 4 MiB plaintext pool about 13× for repeated sensor
readings and 8× for code prompts. A pool containing high-entropy bytes
represented as Base64 shrank about 1.4×. The corresponding JSON-line
exports shrank about 15×, 8×, and 1.3×. The harness checked every retained
message against its input and compared the decompressed bytes with the
original file or stream.

These are byte savings measured on a Mac. How much time compression saves
over HTTPS depends on link speed and the CPU at both ends. For backups, see
[Copy a stopped pool](../../cli.md#copy-a-stopped-pool). The recorded run
includes the build and fixture revisions, both codecs, and exact byte counts.

```sh
python3 docs/performance/pool-formats/compression.py \
  /path/to/plaintext/plasmite 2d8eb34 5223b6c
```

[Recorded compression result](#archived-evidence "backup-compression-mac-2026-11-23.raw.json")

## Local pipes and HTTPS fetch

On the Mac, scanning JSON strings in buffered chunks made a plaintext
pool-to-pool CLI copy of 512 escaped 16 KiB prompts about 1.8× as fast.
Small JSON copies held steady or improved. Both commands ran in the pipe,
and the test verified every copied message. Explicit binary copies of the
prompts still finished sooner than JSON copies.

For 5,000 small messages on the same plaintext pool, a client fetched the
JSON stream in about half the time and received about a quarter of the bytes
of the binary stream. The two HTTPS formats took about the same time for 512
prompts. The run used loopback and fresh TLS connections, so it covers a
client downloading checked history on a local host.

| Complete job | JSON before | JSON with buffered scan | Lite3 control |
| --- | ---: | ---: | ---: |
| Copy 5,000 small messages through a CLI pipe | 31 ms | 29 ms | 29 ms |
| Copy 512 escaped 16 KiB prompts through a CLI pipe | 55 ms | 31 ms | 17 ms |
| Download 5,000 small messages over HTTPS | 16 ms | 15 ms | 34 ms |
| Download 512 escaped 16 KiB prompts over HTTPS | 29 ms | 29 ms | 28 ms |

Figures are medians of eight matched samples per build and encoding. The
benchmark archive (evidence archive `plaintext-cli-wire-mac-2026-11-23.tar.gz`)
contains the driver, patch, build hashes, and individual trials. HTTPS writes,
UDP, and slower links need separate runs before changing protocol defaults.

## JSON and Lite3 writes to a plaintext pool

Seven matched loopback trials per format verified all 11,200 messages on
the Mac and all 13,440 on Debian ARM64. HTTPS trials sent 160 requests over
a reused connection and checked each full JSON receipt. UDP trials paced
writes with a two-millisecond pause and checked each message through a
separate local follower. The UDP columns show the median of each trial's
p95 from socket submission to receipt. Each cell lists JSON first.

| Payload | Body bytes per message | Mac HTTPS time, ms | Debian HTTPS time, ms | Mac UDP p95, ms | Debian UDP p95, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small reading | 67 / 467 | 36.8 / 35.2 | 44.3 / 44.5 | 0.45 / 0.46 | 0.34 / 0.33 |
| 4 KiB diff | 4,332 / 4,557 | 38.8 / 38.5 | 36.3 / 35.0 | 0.53 / 0.54 | 0.26 / 0.26 |
| 16 KiB diff | 17,143 / 16,845 | 34.6 / 35.4 | 55.6 / 51.1 | — | 0.40 / 0.42 |

JSON used about one seventh of the application bytes for small readings.
The write timings were close on loopback. Debian carried the 16 KiB
diff over UDP. The Mac's 9,216-byte UDP send limit ruled out that trial.
Repeat on a representative network before using these figures to estimate
remote latency, bandwidth or loss.

Keep JSON as the ordinary CLI and HTTP interchange format and keep
explicit Lite3 for native bytes and bulk pipes. The existing UDP ingress
already accepts both formats. Keep the current binary UDP follow packets
and binding behavior. The loopback timings give little reason to change
the wire protocol with the storage format.

```sh
python3 scripts/benchmark_catalog.py restore pool-formats wire-write-mac /tmp/plasmite-wire-writes
python3 scripts/benchmark_catalog.py restore pool-formats wire-write-debian /tmp/plasmite-wire-writes-debian
```

## Earlier cross-language plaintext trials

### Same local job in all five languages

Each worker opened a writer and a follower, fed JSON, read the message, and
checked its sequence and one numeric field before sending the next. Go used
`Decode` into a one-field struct. The small message was a 31-byte heartbeat.
The larger message had a 16 KiB string alongside the numeric field, as a log
event might have a large body and a small routing field. Each sample sent
10,000 small messages or 4,000 large ones. Numbers are medians of five runs on
an Apple silicon Mac. Each pair gives binary first and plaintext second.

| Language | Small messages/s, thousands | 16 KiB messages/s, thousands | Peak RSS, 16 KiB, MiB |
| --- | ---: | ---: | ---: |
| Rust | 479 / 327 | 107 / 64 | 132 / 130 |
| C | 455 / 317 | 105 / 64 | 132 / 131 |
| Python | 209 / 171 | 77 / 52 | 155 / 154 |
| JavaScript | 41 / 40 | 24 / 20 | 260 / 227 |
| Go | 333 / 221 | 80 / 46 | 141 / 139 |

The timed work ends at the checked read, not at the return from the producer.
Peak resident set size includes both pool mappings and the whole language
runtime. It does not measure only the memory a single message owns. Python
used the compiled view extension. JavaScript used the native addon.

The first 16 KiB runs exposed two memory problems. Go held on to native
snapshots whose size the Go collector could not see. Retaining the JSON
bytes on the Go heap cut its plaintext peak from 573 to 139 MiB. Go parses
transiently when a view operation needs it. JavaScript accounted for the
encoded body and missed the parser's retained buffers. Charging the native
allocation cut its plaintext peak from 427 to 227 MiB. The public message
operations stay the same. [Go runtime memory limits](https://pkg.go.dev/runtime#hdr-Environment_Variables) [Node external memory accounting](https://nodejs.org/api/n-api.html#napi_adjust_external_memory)

### Live readers and retention

A separate Python run used independent handles and sent 600 messages with
16 KiB bodies at 250 messages/s. The p95 measures the time from calling
feed to the last reader retrieving the requested field for each message.

| Readers | Deliveries each run | Binary p95 | Plaintext p95 |
| --- | ---: | ---: | ---: |
| One | 600 / 600 | 0.140 ms | 0.154 ms |
| Four | 2,400 / 2,400 | 0.208 ms | 0.218 ms |

An unpaced writer and one separate reader finished around 50,000 messages/s
with binary and 55,000 with plaintext. That run lets the writer and reader
overlap. The handoff in the first table makes each message wait for its
reader before starting the next one. It answers a different question.

In default 1 MiB pools, the candidate retained 3,967 heartbeats versus
1,882 for binary and 61 large messages versus 57. The layouts devote
different amounts of space to their indexes. These are comparisons of the
default pools with the same size and feeds. A tiny file pays the fixed
cost of the embedded guide and description, so the retention advantage
does not apply at every size.

The standalone extractor recovered sequences 143 through 180 from a
wrapped 32 KiB file. After damage to the latest control, it recovered
143 through 179 with a degraded status. The normal writer refused the
damaged pool and left its bytes intact.

### Reproduce the cross-language comparison

Use a disposable checkout at `28b8075` for the historical Rust worker and
pool-creation example. Build its release library, CLI, and examples with
`cargo build --release --lib --bin plasmite --examples`. Stage the native
library with `bash scripts/stage_versioned_library.sh target/release`.
Build the C and Go workers at `experiments/text-preflight/handoff/` against
that library and use the matching Python extension and Node addon. Run
`experiments/text-preflight/handoff/measure.py` with the C and Go executable
paths, an output path, and a revision name. On macOS, add `--rss` to collect
peak resident set size. The driver saves the library hash and all samples.

Run `experiments/text-preflight/measure_live_json.py` from commit `28b8075`
with `target/release/examples/bench_text_payloads --text-codec plaintext`,
`--revision` and `--output`, using the same Python installation and
library. For retention, create one default binary pool and one plaintext
pool with `--size 1M`. Feed the same JSON line repeatedly until both wrap
and compare the retained bounds in `pool info`.


Restore the archived driver, exact Rust worker, other language workers, and
earlier samples with `earlier-payload-trial`. The `pool-layout` dataset
contains the matched cross-language, live, memory, and recovery results.

```sh
python3 scripts/benchmark_catalog.py restore plaintext-cross-language earlier-payload-trial /tmp/plasmite-earlier-handoff
python3 scripts/benchmark_catalog.py restore plaintext-cross-language pool-layout /tmp/plasmite-cross-language
```

## Archived evidence

Restore the saved raw samples into an empty directory. The archive
preserves the original paths under `docs/performance`.

```sh
python3 scripts/benchmark_catalog.py restore pool-formats historical-samples /tmp/plasmite-pool-formats
```

See the [evidence store guide](../benchmarking.md) for archive checks and setup.

## Historical writer experiments

The archived report covers the earlier Lite3 and plaintext writer
experiments, including work on Base64, receipts and allocation. Restore
the original report from the benchmark catalog.

```sh
python3 scripts/benchmark_catalog.py restore plaintext-optimization historical-report /tmp/plasmite-writer-report
```
