# Plaintext pool measurements

Plaintext is a useful choice for inspection and longer retained history. Binary pools have more headroom when a local application needs to publish and consume as many messages as possible. In the paced live test, both formats delivered every message to four Python readers with p95 below a quarter of a millisecond. The test does not estimate performance between machines.

## Same local job in all five languages

Each worker opened a writer and a follower, fed JSON, read the message, and checked its sequence and one numeric field before sending the next. Go used `Decode` into a one-field struct. The small message was a 31-byte heartbeat. The larger message had a 16 KiB string alongside the numeric field, as a log event might have a large body and a small routing field. Each sample sent 10,000 small messages or 4,000 large ones. Numbers are medians of five runs on an Apple silicon Mac. Each pair gives binary first and plaintext second.

| Language | Small messages/s, thousands | 16 KiB messages/s, thousands | Peak RSS, 16 KiB, MiB |
| --- | ---: | ---: | ---: |
| Rust | 479 / 327 | 107 / 64 | 132 / 130 |
| C | 455 / 317 | 105 / 64 | 132 / 131 |
| Python | 209 / 171 | 77 / 52 | 155 / 154 |
| JavaScript | 41 / 40 | 24 / 20 | 260 / 227 |
| Go | 333 / 221 | 80 / 46 | 141 / 139 |

The timed work ends at the checked read, not at the return from the producer. Peak resident set size includes both pool mappings and the whole language runtime. It does not measure only the memory a single message owns. Python used the compiled view extension. JavaScript used the native addon.

The first 16 KiB runs exposed two memory problems. Go held on to native snapshots whose size the Go collector could not see. Retaining the JSON bytes on the Go heap cut its plaintext peak from 573 to 139 MiB. Go parses transiently when a view operation needs it. JavaScript accounted for the encoded body and missed the parser's retained buffers. Charging the native allocation cut its plaintext peak from 427 to 227 MiB. The public message operations stay the same. [Go runtime memory limits](https://pkg.go.dev/runtime#hdr-Environment_Variables) [Node external memory accounting](https://nodejs.org/api/n-api.html#napi_adjust_external_memory)

## Live readers and retention

A separate Python run used independent handles and sent 600 messages with 16 KiB bodies at 250 messages/s. The p95 measures the time from calling feed to the last reader retrieving the requested field for each message.

| Readers | Deliveries each run | Binary p95 | Plaintext p95 |
| --- | ---: | ---: | ---: |
| One | 600 / 600 | 0.140 ms | 0.154 ms |
| Four | 2,400 / 2,400 | 0.208 ms | 0.218 ms |

An unpaced writer and one separate reader finished around 50,000 messages/s with binary and 55,000 with plaintext. That run lets the writer and reader overlap. The handoff in the first table makes each message wait for its reader before starting the next one. It answers a different question.

In default 1 MiB pools, the candidate retained 3,967 heartbeats versus 1,882 for binary and 61 large messages versus 57. The layouts devote different amounts of space to their indexes. These are comparisons of the default pools with the same size and feeds. A tiny file pays the fixed cost of the embedded guide and description, so the retention advantage does not apply at every size.

The standalone extractor recovered sequences 143 through 180 from a wrapped 32 KiB file. After damage to the latest control, it recovered 143 through 179 with a degraded status. The normal writer refused the damaged pool and left its bytes intact.

## Reproduce

These numbers come from the branch tip at commit `28b8075`. The raw samples are not kept in the repository.

Build the release library, CLI, and examples with `cargo build --release --lib --bin plasmite --examples`. Stage the native library with `bash scripts/stage_versioned_library.sh target/release`. Build the C worker with `cc -Iinclude experiments/text-preflight/handoff/review_handoff.c -Ltarget/release -lplasmite -o <c-worker>`. Build the Go worker from `bindings/go` with `go build -o <go-worker> ../../experiments/text-preflight/handoff/review_handoff.go`. Use the installed Python native extension and the Node native addon against the same build. Run `experiments/text-preflight/handoff/measure.py` with `--c`, `--go`, `--output`, and `--revision`. On macOS, add `--rss` to collect peak resident set size. The driver saves the library hash and all samples. That script covers the first table. The live-reader latency table came from a Python harness that this branch no longer carries.

For retention, create one default binary pool and one plaintext pool with `--size 1M`. Feed the same JSON line repeatedly until both wrap, and compare the retained bounds in `pool info`.
