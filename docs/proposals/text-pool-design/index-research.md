# Finding messages in a bounded text pool

Start with a directory at the front of the file that records every 32nd message's
address. Newest reads use a direct address; continuing readers keep their position.
An ordinary historical lookup reads one directory entry and skips at most 31
earlier record headers.

This is the first layout to measure. The research has not established that it
beats checkpoints among the messages.

## Start with the work readers do

Brandon identifies appending and reading at the newest end as the usual work.
Historical lookup happens less often and still needs to be fast. The source
census also includes replay, resume, filtering, export, conversion, forwarding,
and array access. We have no production traffic percentages.

Inspection at Plasmite commit `ade14049e99fb71a7417ee42bfa940470cb18d10` found:

- `src/core/pool.rs` uses a front sequence-to-address table and a scan fallback.
- `src/core/cursor.rs` advances a saved position when following.
- `src/api/message.rs` shares ordered following and missing-history behavior
  across the available result types.
- Cookbook progress, capture, and sensor examples publish independent events.
- Language performance reports separate acquiring a message, reading an already
  acquired value, and converting the whole message into native values.

The [task census](/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md)
therefore remains useful for choosing tasks. Some binding descriptions in that
report concern older implementations; current code and specifications take
precedence.

| Operation | Navigation in this candidate |
|---|---|
| Append without expiring history | Update controls and the record; update a checkpoint every 32 messages |
| Read newest | Use the controls' newest-record address |
| Continue following | Use the saved next position; check controls for availability |
| Resume or seek | Read one calculated checkpoint slot, then skip 0–31 earlier headers |
| Expire old history | Read oldest-record headers and reclaim those records |
| Replay | Seek once, then follow record lengths |

Navigation finds the message. Acquisition still copies it into an independent
snapshot, checks it, and performs the conversion the caller requested. Saving a
few address lookups cannot remove the cost of converting a large JSON object.

## Why a front directory can work well

A mapped directory uses the operating system's page cache. When its pages already
sit in memory, a lookup reads memory at the required entry. It does not load the
whole directory or perform a physical disk seek for every request. A cold lookup
can require storage I/O. [Linux mapping behavior](https://man7.org/linux/man-pages/man2/mmap.2.html)

The inspected Mac reports an Apple M5 Pro, 48 GiB of memory, 16,384-byte pages,
128-byte cache lines, a 65,536-byte L1 data cache, and an 8,388,608-byte L2 cache.
These `sysctl` values do not characterize every core. We collected no cache-miss
counters, address-translation counters, or cold-disk timings, and no corresponding
Linux or Windows measurements.

Writers change the controls on every append. Readers must observe that shared
information; padding cannot remove the need. Keep independent reader positions
and cancellation state away from those controls, and measure any padding we add.
Keep reader acknowledgements out of the writer's hot header.
[Linux guidance on cache-line sharing](https://www.kernel.org/doc/html/latest/kernel-hacking/false-sharing.html)

## Compare the layouts on the same tasks

| Layout | Benefit | Cost | Research recommendation |
|---|---|---|---|
| Front table for every recent message | Direct lookup for covered messages; simple slot calculation | Older lookups may scan much of history; every append changes the table | Use as a measured comparison |
| Front checkpoints across retained history | Calculated slot; bounded walk; little metadata | A cold seek may read separate index and message pages | Measure first |
| Checkpoints among the messages | Nearby index and message pages may share cache and writeback work | Readers need a way to find chunks; wrap and reclamation add rules | Compare if cold seeks matter |
| Back pointer in every record | Easy backward stepping | Extra text and a dependent read per step | Defer; newest-N can seek once and walk forward |
| Linked chunks or several directory levels | Can reduce long historical walks | More dependent reads and rules for publication and reuse | Require a measured need |
| Per-process acceleration table | Speeds repeated lookups | Uses memory and needs rebuilding in each process | Allow as an optional cache |

Checkpoints among the messages can share a page that the writer already needs to
save. They can also require extra reads to locate the correct chunk. A front
directory packs many entries into a small area but can sit far from a cold target
record. Record sizes, cache residency, and access order determine which wins.

Kafka supplies prior art for sparse indexes; Chronicle Queue supplies prior art
for mapped sequential and random access. Their designs help frame the comparison.
Plasmite should borrow the parts that improve its own common tasks.
[Kafka index spacing](https://kafka.apache.org/39/configuration/topic-level-configs/#index.interval.bytes),
[Chronicle Queue](https://chronicle.software/tech-hub/technical-information/chronicle-queue/advanced)

## Size the directory from a worst case

The reference layout uses these constants:

| Symbol | Meaning | Value |
|---|---|---:|
| K | Messages between checkpoints | 32 |
| E | Bytes per checkpoint | 128 |
| M | Smallest allocated message record | 256 bytes |
| H | Guide and controls together | 10,240 bytes |

For file size F, calculate:

```text
N = ceil((F - H) / (K*M + E)) + 1
ring_start = H + N*E
R = 64 * floor((F - ring_start) / 64)
```

N is the number of checkpoint slots. R is the message-ring size. Any final 0–63
bytes contain JSON whitespace.

This rule allows for the greatest number of records the ring can hold: records
that each occupy M bytes. It makes no assumption about average message size.
The extra checkpoint slot covers the boundary of the retained range. For L
retained records:

```text
N*K > floor(R/M) >= L
```

A checkpoint slot therefore cannot wrap around and replace a checkpoint that valid
retained history still needs.

For a 32 KiB file, N=4, ring_start=10,752, and R=22,016. The
[worked example](worked-example.md) shows the calculation and an actual lookup.

Checkpoint c occupies slot `(c/32) % N`. To find sequence q, start at checkpoint
`32*floor(q/32)`. If that checkpoint precedes the oldest retained message, start
at the oldest message instead. Otherwise verify the checkpoint and its target,
then follow record lengths. At most 31 earlier headers precede q in a valid file.
A damaged hint can require a verified scan; damage falls outside that bound.

For large files, the reserved directory space approaches
`128/(32*256+128)`, about **1.54%**. The writer updates it every 32 messages.
That tradeoff motivates 32 as a starting point. A measured comparison of 8, 16,
32, and 64 should settle the spacing.

## Keep the minimum and maximum explicit

The reference files accept F>=16,384 and require R>=M. Their guide occupies 8 KiB
and their two controls occupy 1 KiB each. The proposed minimum follows from those
format choices; it does not follow from an operating-system page-size rule.
A different durability layout could change it.

The text address fields hold unsigned 64-bit values. This reference format limits
F to `2^63-1` to match signed operating-system file offsets. Filesystem limits,
address space, mapping rules, and available memory can impose lower limits. Report
those resource failures clearly. Large messages still need enough memory for an
owned result. Windowed mappings can support large files when a full mapping costs
too much address space; they must follow the host's mapping rules.
[Windows mapping rules](https://learn.microsoft.com/en-us/windows/win32/memory/creating-a-file-view)

## What the evidence covers

`eval/index-model.py` checks geometry, checkpoint coverage, wrap, and lookup bounds
with varied record sizes. It checked 63,624 walks and calculated large-file
geometry through `2^63-1` without allocating huge files. It supplies arithmetic
and navigation evidence.

The earlier working text prototype supplies separate timings. Across five Rust
trials, small-event acquisition and field reading took 1.23 µs for text and
1.35 µs for the incumbent. Historical lookups beyond its dense index took
2.64 µs and 1.72 µs respectively. The implementations differ in notification and
identity work, and the prototype does not use this sparse policy.
The [prototype report](/Users/brandonharvey/src/lite3/docs/evaluation/indexed-text-pool.md)
records those limits.

The next implementation comparison should hold the record format and correctness
rules constant while varying checkpoint placement and spacing. Measure warm
append/follow and cold historical reads, from 16 KiB through multi-GiB files.
Include tiny events, variable records, web bundles, huge messages, and independent
readers. Record latency distributions, CPU, page faults, memory use, bytes cleared,
and flush time. Separate navigation from copying, checking, and conversion.
Use cache and address-translation counters where the platform exposes them;
missing counters supply no evidence about misses.

## Keep durability separate from index placement

The two reference controls share a 16 KiB memory page on the inspected host.
Small-file records can share it too. That observation identifies a question about
write boundaries; it does not demonstrate a failure. Checksums identify damage
but supply no replacement contents.

The [durability review](technical-design.md#durability-recommendation-for-review)
compares separated controls, a recovery journal, and replacing the whole file.
The latest recommendation favors a journal that protects affected data and
controls together. We have not adopted or implemented that change. Its space and
flush costs must enter the same complete-task measurements as the index choice.
