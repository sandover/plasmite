# Find messages without slowing normal reads

Most pool work adds a message or reads the next available message. Both operations
already know where to go. A directory earns its space by making an occasional jump into
older history quick.

The first candidate keeps a directory at the front of the file, recording every 32nd
message's address. This chapter explains why that is a useful starting point, how much
space it needs, and what measurements should settle the choice.

## Follow the newest end first

The file keeps small **control records** that track its retained range and end
positions. A writer uses the next-write position to place a message, then updates the
controls with its address. A reader that asks for newest uses that address directly.

A reader following new messages keeps the position after the last record it read. The
current record's length tells it where the next record begins. After waiting for more
data, the reader checks the current retained range and sequence so reused storage cannot
pass for the message it expected.

Neither reader needs a directory lookup for each message. Expiring history starts at the
known oldest record. Replaying a range needs one initial lookup and then follows
lengths.

The file reuses message space as a ring. When a record cannot fit before the ring end,
the writer starts it at the beginning. It clears expired space outside the new record
to whitespace and writes the replacement completely, including any overlap with the
skipped end space.
Readers jump across that gap, even when it is larger than a record header. The
[placement rule](technical-design.md#place-a-record-and-handle-wrap) defines the exact
addresses and retirement behavior.

The operation census supports this emphasis. Brandon identifies append and reading at
the newest end as the usual work. Source examples also include replay, resume,
filtering, export, conversion, forwarding, and arrays. We have no measured traffic
percentages, and small-message examples do not settle the workload mix.

## Make a jump into history cheap

Suppose a reader asks for sequence 151. Sequence numbers establish order, but records
have different lengths, so the reader cannot multiply 151 by a fixed record size to find
its address.

A **checkpoint** solves that problem by recording the address of a known sequence. With
a checkpoint every 32 messages, the reader starts at sequence 128 and follows record
lengths to 151. It skips headers 128 through 150: 23 earlier headers. Every valid lookup
needs at most 31 such skips.

```text
checkpoint 128 → 128 → 129 → … → 150 → 151
                start                 requested message
```

If the checkpoint precedes the oldest retained message, the reader starts at the oldest
address instead. A bad checkpoint can fall back to verified traversal. The 31-header
bound describes a valid directory; damaged hints can require more work or a corruption
error.

The directory locates a message. Acquisition still copies and checks it, and native
conversion still visits the requested values. Those costs belong in the complete-task
benchmark.

## Decide where to keep checkpoints

Putting checkpoints at the front makes their slots easy to calculate. Keeping them among
the messages can place a checkpoint close to the data it describes, but also needs a way
to find the correct chunk.

A memory mapping lets a process read file bytes through memory addresses. The OS keeps
recently used chunks of the file, called pages, in its page cache. When the needed pages
already sit in memory, a front-directory lookup reads the required entry in memory. It
does not read the whole directory or require a disk seek every time. A cold lookup can
require storage I/O. [Linux mapping
behavior](https://man7.org/linux/man-pages/man2/mmap.2.html)

| Layout | What the reader gains | What the implementation must handle |
|---|---|---|
| Address for every recent message at the front | Direct lookup while the message remains covered | Older requests can require long scans; every append updates the directory |
| Sparse checkpoints at the front | A calculated slot and bounded walk across retained history | Cold lookup can touch separate directory and message pages |
| Checkpoints among message chunks | Nearby data and checkpoint pages can share cache and writeback work | Finding chunks, handling wrap, and reclaiming partial chunks add rules |
| Back pointer in each record | Easy backward stepping | Extra text and a dependent read per step; newest-N can instead seek once and walk forward |
| Linked chunks or several directory levels | Can reduce long historical walks | More dependent reads and more publication and reuse rules |
| Per-process lookup cache | Speeds repeated requests | Uses memory and needs rebuilding in each process |

The front sparse directory offers a small set of rules and a clear lookup bound. Measure
it first. Compare embedded checkpoints if cold historical reads justify the extra rules.
Keep process-local caches optional; file controls and records remain the source of
truth.

Writers and readers share changing controls. Padding cannot remove their need to
exchange that information. Keep independent reader positions and cancellation state away
from those controls, and measure any padding we add. Reader acknowledgements do not
belong in the writer's hot header. [Linux cache-line
guidance](https://www.kernel.org/doc/html/latest/kernel-hacking/false-sharing.html)

## Reserve enough slots for every retained checkpoint

The directory needs enough slots even when messages are as small as the format allows.
Sizing from that worst case gives every file a predictable lookup bound without guessing
an average JSON size.

Let F be total file bytes. The reference layout reserves H bytes for the guide,
controls, and wake hint. Each checkpoint takes E bytes. The ring can hold at most one record per M
bytes, and a checkpoint covers K messages:

| Symbol | Meaning | Candidate value |
|---|---|---:|
| H | Guide, controls, and wake hint together | 8,768 bytes |
| E | One checkpoint entry | 128 bytes |
| M | Smallest allocated message record | 256 bytes |
| K | Messages between checkpoints | 32 |

The directory takes N entries. After reserving it, round the remaining ring down to a
multiple of 64 bytes:

```text
N = ceil((F - H) / (K*M + E)) + 1
ring_start = H + N*E
R = 64 * floor((F - ring_start) / 64)
```

The extra entry covers a checkpoint at a retained-range boundary. For L retained
records, the rule ensures:

```text
N*K > floor(R/M) >= L
```

A slot therefore cannot wrap around and replace a checkpoint that valid retained history
still needs. The file records N and the resulting ring capacity.

For a 32 KiB file, N=4, ring_start=9,280, and R=23,488. The [worked
example](worked-example.md) calculates those values and finds an actual message.
Checkpoint c uses slot `(c/32) % N`; the [format
contract](technical-design.md#checkpoints-and-forward-navigation) defines validation and
traversal precisely.

For large files, the directory's reserved fraction approaches `128/(32*256+128)`, or
about 1.54%. The writer updates one entry every 32 messages. This tradeoff motivates 32
as the selected initial spacing. The integrated index task can compare 8, 16, 32, and
64 and justify a revision with whole-pool evidence.

## State the size limits plainly

The reference accepts files from 16,384 through `2^63-1` bytes and requires room for at
least one minimum-width record. Its guide occupies 8 KiB, its two controls use 512
bytes, and its wake hint uses 64. At the selected 16 KiB minimum, two checkpoints leave
7,360 ring bytes, enough for 28 minimum-width records. This gives the minimum a useful
retention floor; an OS page-size rule does not require it.

Creation fills unused space with whitespace, so its work grows with file size.
Sparse filesystem holes contain NUL bytes and cannot supply an inspectable JSON file.
Measure large-pool creation separately from opening and steady append/read operations.

The text fields can express unsigned 64-bit addresses, but signed OS file offsets
motivate the `2^63-1` limit. Filesystem capacity, address space, and allocation can
impose lower limits. Return clear resource errors. A large acquired message still needs
memory for its snapshot. Windowed mappings can reduce address-space cost when a full
mapping becomes impractical, subject to host mapping rules. [Windows mapping
rules](https://learn.microsoft.com/en-us/windows/win32/memory/creating-a-file-view)

Choose control and index placement for ordinary publication and measured access costs.
Sharing an OS page introduces no power-loss protection requirement for this design. The
[corruption rules](technical-design.md#handle-a-corrupted-pool) explain how to handle a
file that already contains damage.

## Separate evidence from the next measurements

Source inspection at Plasmite commit `ade14049e99fb71a7417ee42bfa940470cb18d10` found a
front sequence-to-address table with a scan fallback in `src/core/pool.rs`,
saved-position following in `src/core/cursor.rs`, and shared ordering and
missing-history behavior in `src/api/message.rs`. Cookbook examples and language reports
support the task families in the
[census](/Users/brandonharvey/src/lite3/docs/plasmite-task-census.md). Current source
settles questions about individual bindings.

The geometry model checked 63,624 lookups against generated record positions, including
varied lengths and wrap. It checked large-file arithmetic through `2^63-1` without
allocating huge files. Those checks establish navigation and space properties for the
examples.

An earlier working text prototype produced separate Rust timings across five trials:
small-event acquisition and field reading took 1.23 µs for text and 1.35 µs for the
incumbent; historical lookups beyond its dense directory took 2.64 µs and 1.72 µs. Its
directory, notification, and identity work differ from this candidate. The [prototype
report](/Users/brandonharvey/src/lite3/docs/evaluation/indexed-text-pool.md) explains
those limits.

The inspected Mac reports an Apple M5 Pro, 48 GiB of memory, 16,384-byte pages, 128-byte
cache lines, a 65,536-byte L1 data cache, and an 8,388,608-byte L2 cache. The `sysctl`
reports do not characterize every core. We collected no corresponding Linux or Windows
measurements, cache-miss counters, or cold-disk timings.

The next comparison should hold records and correctness rules constant while varying
placement and spacing. Measure warm append/follow and cold historical reads, from 16 KiB
through multi-GiB files. Include tiny events, variable records, web bundles, huge
messages, and independent readers. Record latency distributions, CPU, page faults,
memory, bytes cleared, and OS flush time. Separate navigation from copying, checking,
and conversion; use hardware counters where available.

Kafka supplies prior art for sparse indexing, and Chronicle Queue for mapped sequential
and random reads. Borrow ideas that improve Plasmite's own tasks. [Kafka index
spacing](https://kafka.apache.org/39/configuration/topic-level-configs/#index.interval.bytes),
[Chronicle
Queue](https://chronicle.software/tech-hub/technical-information/chronicle-queue/advanced)
