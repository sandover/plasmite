# Python asyncio benchmarks

## Checked ready reads and live handoffs

On candidate `beda14c4`, both retained-read shapes exceeded the 1.3
synchronous reference on macOS and native Debian ARM64. The small
feed-and-read loop also exceeded the reference on both hosts. Debian
16 KiB handoff ran 21% below the reference because the feed goes to a
worker once it exceeds the inline work budget. Read phase time for that
case fell from 23.21 to 10.48 µs. [Current matched measurements](../../../docs/performance/plain-loops.md#debian-arm64-vm)

A separate Mac probe held the pool lock for 150 ms. The write completed
after 152 ms and another event-loop callback ran within 0.8 ms of being
scheduled. Before the bounded attempt, the same callback waited 151 ms.

Five alternating runs checked 14,000 small JSON messages per lane on each
host. Retained reads start from a prefilled pool. The handoff feeds one
record and immediately reads it back from a live reader. Both 2.0 packages
use the same optimized native library. Only the Python ready-read path
changes. The synchronous 1.3 loop is a reference for asyncio.

| Host and lane | 1.3 sync | 2.0 asyncio before | 2.0 asyncio with ready reads |
| --- | ---: | ---: | ---: |
| Mac ARM64 retained | 74 ms | 792 ms | 43 ms |
| Mac ARM64 handoff | 444 ms | 1,203 ms | 635 ms |
| Debian ARM64 VM retained | 62 ms | 698 ms | 32 ms |
| Debian ARM64 VM handoff | 235 ms | 1,254 ms | 204 ms |

On Mac, the new handoff spends 145 ms in feed and 459 ms in the live read
at the median. The 1.3 reference spends 359 ms in feed and 82 ms in its
read. Local asyncio feed already runs inline for fast durability. The
remaining Mac slowdown is in accessing the just-written record.

Restore the samples, drivers and run details with
`python3 scripts/benchmark_catalog.py restore python-asyncio ready-reads-mac-debian PATH`.

## Native wait probe

On macOS 27.2.1 (ARM64) with Python 3.14.10, the probe used the local debug library from the working tree at `94dd55a`. One thread blocked on the same native pool notification the server uses. The probe used the server’s one-second recovery interval, checking the pool once after a timeout. It received all 100 writes per reader through native signals, with no deliveries handled by recovery. Idle CPU measures process time over five quiet seconds as a share of one core. Receipt p95 runs from the start of a feed to the last reader receiving its sequence.

| Followers | Handoff | Added wait threads | Idle CPU | p95 to last receipt |
| ---: | --- | ---: | ---: | ---: |
| 1 | Callback | 1 | 0.029% | 0.206 ms |
| 1 | Socket | 1 | 0.028% | 0.363 ms |
| 100 | Callback | 1 | 0.024% | 1.327 ms |
| 100 | Socket | 1 | 0.024% | 1.909 ms |

This probe measures the native wait and Python handoff on one local pool. The full binding benchmark below includes the event loop, read workers, message delivery, and callback for each waiting reader.

To repeat the macOS probe from the repository root, build the library and stage the matching Python library if needed.

```sh
cargo build --lib
bash scripts/stage_versioned_library.sh target/debug
probe_dir=$(mktemp -d)
rustc --edition 2024 --crate-type cdylib \
  --extern plasmite=target/debug/libplasmite.rlib -L dependency=target/debug/deps \
  bindings/python/benchmarks/async_wake_native.rs -o "$probe_dir/async_wake.dylib"
DYLD_LIBRARY_PATH="$PWD/target/debug" PYTHONPATH="$PWD/bindings/python" \
  uv run --no-project python bindings/python/benchmarks/async_wake.py \
  --native "$probe_dir/async_wake.dylib"
```

## Asyncio runtime measurements

On the same Apple Silicon Mac with CPython 3.14.10 and a Rust release build, the full binding delivered 100 writes to local readers after five quiet seconds. Each sample measured time from the first feed to the last reader receiving its message. Loop delay measures how far a 1 ms asyncio timer ran past its deadline. In the last row, a second writer sent untagged messages to the same pool about every 200 µs during the paced test.

| Readers | Pools | Second writer | Quiet CPU, % of one core | p95 last receipt, ms | p95 loop delay, ms |
| ---: | ---: | :--- | ---: | ---: | ---: |
| 1 | 1 | No | 0.013 | 0.457 | 0.144 |
| 100 | 1 | No | 0.011 | 4.194 | 0.638 |
| 100 | 100 | No | 0.424 | 6.265 | 2.814 |
| 100 | 1 | Yes | 0.013 | 5.280 | 0.713 |

Once Python's bounded read workers had started, the 100-pool run added 100 threads and the final one-pool run added one. A separate reader on the same pool reuses its native waiter. These measurements cover macOS. The asyncio integration tests also exercise real authenticated HTTPS and UDP listeners on the same host.

```sh
cargo build --release --lib
bash scripts/stage_versioned_library.sh target/release
DYLD_LIBRARY_PATH="$PWD/target/release" PYTHONPATH="$PWD/bindings/python" \
  uv run --no-project python bindings/python/benchmarks/async_runtime.py
```
