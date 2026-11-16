# Index placement follows the work

**Use a front ring of sparse sequence checkpoints as the first candidate. Newest
reads and continuing followers bypass it. Index every 32nd message throughout
retained history, so an ordinary historical seek skips at most 31 record headers.**

This is a design recommendation, not adoption or a measured win over distributed
indexes. The existing indexed-text prototype proves that text addresses can work
quickly, but it indexes recent messages densely and does not test this policy.

## Workload and evidence

Brandon identifies append and consumption at the newest end as the normal work.
Occasional historical lookup must remain quick. The source/example census also
contains sequential replay, resume, filtering, JSON export, native conversion,
forwarding and arrays. It supplies no traffic percentages. Refresh inspection
at Plasmite branch base `ade14049e99fb71a7417ee42bfa940470cb18d10` confirms:

- `src/core/pool.rs` uses a front sequence-address table with a scan fallback.
- `src/core/cursor.rs` advances a cursor rather than repeatedly seeking messages.
- `src/api/message.rs` shares ordered follow/gap behavior across requested results.
- The cookbook's progress, capture and sensor flows publish independent events.
- `docs/performance/language-interfaces.md` and binding reports distinguish
  acquisition from warm value access and complete native conversion.

The old census in `/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md`
therefore remains a useful task taxonomy. Its descriptions of individual binding
implementations are historical; current branch code/specs take precedence.

The independent prototype's five-trial Rust pool measurements found small-event
acquire/read at 1.23 µs (text) versus 1.35 µs (incumbent); historical sparse misses
were 2.64 versus 1.72 µs. Those implementations have different notification and
identity work. These numbers establish neither this layout's speed nor platform
parity. See `/Users/brandonharvey/src/lite3/docs/evaluation/indexed-text-pool.md`.

## Cost model

The inspected Mac reports Apple M5 Pro, 48 GiB memory, 16,384-byte pages,
128-byte cache lines, 65,536-byte L1 data cache and 8,388,608-byte L2 cache via
`sysctl`. These reported cache values do not describe every core configuration.
No cache-miss/translation counters or cold-disk measurements accompanied this
study. Linux and Windows target-host results remain unavailable here.

A mapped front index does not imply a physical disk seek on every lookup.
Resident pages are memory; a reader touches the one required entry, not the
whole directory. Cold mappings can fault and cause I/O. Mapping a file does not
load every byte, remove copying, or make dirty pages durable.
[Linux mmap](https://man7.org/linux/man-pages/man2/mmap.2.html)

| Operation | Necessary navigation work in the candidate |
|---|---|
| Append without eviction | Hot controls, new record, one checkpoint every 32 messages |
| Newest read | Controls and their last-record address; no checkpoint |
| Continue following | Saved next-record address; controls when testing availability |
| Resume or arbitrary sequence | One calculated checkpoint slot, then 0–31 header skips |
| Evict | Oldest-record headers and bytes retired; no search through checkpoint table |
| Whole replay | One initial seek, then forward record-length traversal |

These are address operations. Acquiring a stable owner still copies/checks the
selected message. Validation and requested language conversion remain separate
costs. A small navigation improvement cannot erase a large JSON conversion cost.

The writer changes controls on every append. Readers of those controls share
truly changing information; padding cannot eliminate that true sharing. Keep
independent cancellation/reader cursors outside writer control cache lines.
Do not put per-reader acknowledgements in the shared hot header. Cache-line
sizes vary, so alignment is a mechanism to measure, not a universal speed claim.
[Linux false-sharing guidance](https://www.kernel.org/doc/html/latest/kernel-hacking/false-sharing.html)

## Alternatives considered

| Layout | What it buys | Cost or mismatch | Decision |
|---|---|---|---|
| Dense recent front table | Direct recent lookup, simple modulo | Index misses can walk most history; metadata write per message | Keep as measured control |
| Sparse full-history front table | Calculated slot and bounded header walk; no heap directory | A cold seek may touch separate index/data pages | First candidate |
| Interleaved index chunks | Index may share resident pages with nearby records; natural block summaries | Needs a way to find the right chunk; wrap, oversized records and partial chunk retirement add state | Measure against candidate if cold seeks matter |
| Back pointer in every record | Cheap reverse stepping | One dependent pointer hop per skipped message, more text in every record; newest-N can instead seek once and walk forward | Defer |
| Back-linked chunks or hierarchical directory | Fewer long-distance hops, potentially better cold locality | More publication/reclamation invariants and dependent reads; no demonstrated need in the usual end path | Defer pending evidence |
| Process-local accelerators | Repeated seeks avoid file metadata work | Startup/rebuild cost and memory; not shared between processes | Optional optimization, never authority |

Interleaved metadata can reduce dirty-page count when it occupies a page already
being written. It can also force traversal or a second directory lookup to find
it. A packed front directory amortizes a dirty index page across many entries,
but distant seeks can fault distinct pages. Which wins depends on record sizes,
residency, writeback and read patterns. Neither physical proximity nor a clever
pointer graph proves a speed improvement.

Kafka uses byte-spaced sparse indexes; Chronicle Queue documents file-backed
sequential and random access. Borrow sparse navigation and measured mapping
behavior, not their complete storage formats.
[Kafka index spacing](https://kafka.apache.org/39/configuration/topic-level-configs/#index.interval.bytes),
[Chronicle mapped queue](https://chronicle.software/tech-hub/technical-information/chronicle-queue/advanced).

## A sizing rule with a stated guarantee

Candidate constants: checkpoint stride K=32, entry width E=128 bytes,
minimum record width M=256 bytes, static/control area H=10,240 bytes.
For requested file size F, compute:

    N = ceil((F - H) / (K*M + E)) + 1
    ring_start = H + N*E
    R = floor((F - ring_start) / 64) * 64

Accept F >=16,384 bytes and R>=M. Keep any final 0–63 bytes as JSON whitespace.
The formula reserves enough entries for every possible live checkpoint, even
when every record has the minimum size. It does not guess average JSON size.
Its extra entry accommodates boundary checkpoints. For a retained count L,
N*K > floor(R/M) >= L: a reused checkpoint slot cannot displace a checkpoint
still required by valid retained history.

Checkpoint sequence c goes in slot `(c/32) % N`. For requested q, calculate
c=`32*floor(q/32)`. If c is before the oldest retained message, start at the
oldest address instead. Otherwise verify slot c and start there. Walk forward
by record lengths. At most 31 earlier headers precede q. Corruption can require
an explicit scan fallback; the normal bound applies to a valid file, not damage.

N and the resulting capacity are stored in the artifact. At large sizes, worst
case checkpoint reservation approaches 128/(8192+128), about 1.54% of space.
It updates once per 32 messages. This is why the first candidate uses 32: a small
bounded seek walk with low metadata cost. The selection remains provisional
until a measured stride sweep distinguishes 8, 16, 32 and 64 on target hardware.
There is no adaptive policy, size-class menu or unexplained 256-byte average.

The minimum reserves an 8 KiB self-description and two 1 KiB controls, plus
checkpoints and a useful record region. It is a proposed product minimum, not
an operating-system page-size requirement. Large-file support stops at actual
filesystem, signed file-offset, address-space and allocation limits. The text
format uses u64 decimal addresses but version 1 restricts F<=2^63-1 to match
signed operating-system file APIs. Mapping failures return an explicit error.
Windowed mappings may serve large files without loading the entire index; they
must respect the host's mapping granularity. Large owned messages still require
allocatable memory. [Windows mapping rules](https://learn.microsoft.com/en-us/windows/win32/memory/creating-a-file-view)

## What still needs measurement before adoption

The geometry model in `eval/index-model.py` checks sizing, checkpoint coverage,
lookup bounds and wrap with varied record sizes. It does not measure hardware.
The existing pool tests remain proof of a different working prototype.

Run only discriminating future comparisons: front sparse versus interleaved
checkpoints with the same record/correctness contract; warm append/follow and
cold historical seeks; 16 KiB through multi-GiB files; tiny/variable/web/huge
records; one and independent readers. Record latency distributions, CPU, page
faults, resident memory, bytes cleared, dirty pages/flush time, and available
cache/translation counters. Separate full checking and copies from navigation.
Compare mapping windows only when address-space/open costs become material.
Linux perf-c2c can identify contention where supported; missing counters are
unavailable evidence, not zero misses. No hierarchy earns adoption without a
whole-task benefit large enough to repay its additional invariants.

## Control-page placement is an adoption question

The illustrative two 1 KiB control slots share the inspected host's 16 KiB page,
and small-file records can share that page too. Two logical CRC records are not
necessarily two independent writeback/failure units. Page-granular flush can
therefore touch descriptive/control/data bytes together. This study has not
established the candidate geometry's power-loss behavior. Before promising Flush
parity, compare placing control copies and reusable data in separate appropriate
storage regions and measure its minimum-size/flush cost on each supported host.
Do not infer independent durability from the mere presence of two checksums.
No larger minimum or extra runtime machinery was implemented here. This remains
an explicit design/adoption review item, alongside the retirement-only outcome.
