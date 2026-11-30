# Plaintext format review before freeze

The plaintext format keeps exact sequence and time fields. Independent
readers can recover a stopped pool, including records beyond 4 GiB, using
the [file specification](../../spec/plaintext/v1/SPEC.md). This review
records the choices that affect compatibility.

| Question | Current behavior | Recommendation |
| --- | --- | --- |
| Pool size | Plaintext geometry holds up to 35,734,127,903,040 bytes (32.5 TiB) before its 32-bit checkpoint count runs out. Plasmite maps the whole file and rejects files above the process's signed address limit. On ARMv7 that limit is 2,147,483,647 bytes. Available contiguous address space can lower it. | Keep 64-bit file addresses. Document the process limit separately. Give independent readers a seek-based path to larger stopped files. |
| ARMv7 wake-up | Linux uses two 32-bit atomics for the aligned eight-byte wake hint. Other targets use one 64-bit atomic. The hint owns no history. | Keep the hint outside the recovery contract. Exercise contention and wake-up on physical ARMv7 before making a performance claim. |
| Maximum record | The writer and reader cap the JSON body at 256 MiB. The ring must also fit its integrity line, padding and both line endings. Base64 takes part of that budget. | State the body limit explicitly and distinguish it from the network and command limits. |
| Sequence, generation and time | Each holds an unsigned 64-bit value. The last possible sequence is `18446744073709551615`. Appends refuse to wrap it. A publication generation can run out earlier because overwriting messages takes more than one control update. The latest representable time is `2554-07-21T23:34:33.709551615Z`. | Keep exact fields and fail before reusing an identity. Carry both pool ID and sequence when archiving messages from more than one pool. |
| JSON numbers | The file preserves signed 64-bit integers and finite binary64 values, including negative zero. JavaScript’s ordinary `JSON.parse` can round integers beyond `9007199254740991`. Plasmite's Node binding can return those integers as BigInt. | Reject all out-of-range bare integer tokens consistently before storage. Continue to accept finite values written with a fraction or exponent. Preserve the original record text in independent exports. |
| JSON strings, duplicate keys and order | The current writer rejects invalid UTF-8 and lone surrogates. It accepts valid surrogate pairs. Duplicate data keys use the last value. Key order carries no meaning. | Keep last-value semantics for valid duplicate keys and retain the spellings in an export where the file supplies them. Make clear that an exporter must check JSON even for filtered records. |
| Extensions | Existing readers understand `bytes/base64`. They stop on unknown type markers. A nonempty guide `requires` stops a reader before it sees records. Advisory guide fields are optional. | Register any future type under a versioned required feature and refuse unknown names. Place advisory fields before the guide checksum field. A future producer label can be advisory. The guide needs no build identifier to interpret the file. |
| Ordinary text tools | Each record stores an integrity line and the message line that readers receive. The physical record order wraps. The fixed-size writer fills unused space with ASCII spaces. | Use ordinary text tools to inspect a stopped copy. Use the extractor to verify the retained range and read it in sequence order. |

## Large pools and compatibility

**Defer the time index.** A reader can derive each block's maximum time from
retained messages. Today's linear scan and a future indexed scan can use the
same record bytes and return the same first qualifying sequence, even when
the highest timestamp expired or the clock stepped backwards. The performance
study checked those cases against a linear scan. The file format need not
promise how the reader finds that sequence. For 2.0, scan in bounded chunks and release the pool lock between chunks so a long search leaves writers time to proceed.

**Defer progressive growth.** The current reader
computes geometry from the physical file length and requires it to equal the
length in the guide. A file that advertises 50 GB of ring capacity and has
only grown to 1 GB fails that check. Moving checkpoints near their records
makes space for growth, but that move alone cannot make a short file readable.

A future release may introduce growable pools as an opt-in feature and mark
them in `requires`. Plasmite 2.0 can reject those files as unsupported. The
release that introduces growth must still open 2.0 pools. It should prove
that the guide separates capacity from physical length and that recovery
accepts a valid published range in a shorter file. The Mac allocation
experiment establishes the text-tool behavior of holes. Windows mappings
and the first wrap still need tests. [Large-pool study](../performance/pool-formats/layout-study.md#large-pools)

## Integer tokens at input

Brandon chose one input rule for 2.0. A bare JSON integer in message data
must fit between `-9223372036854775808` and `9223372036854775807`. The
feed adapters report an out-of-range token and its JSON Pointer before
the pool publishes it. A fraction or exponent denotes a finite binary64
value, including values that round to the nearest representable value. Encode
larger exact numbers as strings.

A forwarded envelope can carry a sequence above the signed integer limit.
The pool assigns a new sequence and time to the forwarded message. Tests
cover the signed endpoints, one beyond each endpoint, explicit float forms,
rejected batches and sequence continuity after rejection.
[2.0 interface specification](../../spec/v2/SPEC.md)

## Independent recovery checks

The standalone test creates a sparse 5 GiB file on the Mac with two retained
messages across the wrap boundary. The first record is past 4 GiB. The
extractor checks both controls and prints the exact body, including typed-byte
pointers, the maximum 64-bit sequence and time, and negative zero. Separate
fixtures cover unknown or malformed required features, a surviving older
control, conflicting generations, and invalid body data after a verified record. The test checks large
file offsets on the Mac. The ARMv7 QEMU run checked the mapping limit,
read and write compatibility with ARM64, and wake-up under concurrent
writes. [Debian VM and QEMU checks](../validation/debian-vm-validation.md#plaintext-pools-under-armv7-emulation)

The [layout study](../performance/pool-formats/layout-study.md) shows the
current line, the two-line descriptor and message, and the trailer variant
with original examples, retained counts and measured read and write costs.
The [file specification](../../spec/plaintext/v1/SPEC.md) gives the exact
current layout. Run the standalone reader fixtures with
`just plaintext-reader-test`.

## Writer process crashes

On macOS and Debian ARM64, the `bc3d78ac` release build passed 24 rounds
of forced writer termination per host. Three writers appended to a 64 KiB
pool in each round. The test killed one writer after its first receipt,
allowed the other two to finish, and opened the pool again. Every retained
receipt matched its original message, the retained range had no holes,
and each round advanced beyond the previous high-water sequence.

The same probe passed on Mac and Debian ARM64 at `5a2f3337` and on
Windows ARM64 with the x64-emulated `8e72329c` executable. The Mac,
Debian and Windows runs killed 24 writers each and checked all retained
receipts after every reopen. The test uses disposable pools and fast
writes. It covers process termination on a running system. The Windows
binary predates the damaged-snapshot reader fix.

```sh
python3 scripts/check_plaintext_process_recovery.py target/release/plasmite
```

## Interrupted disk snapshots

The probe combines the old and new 4 KiB chunks from a stopped pool
across one wrapped append. It tries every combination of the chunks that
changed. The original and fully written snapshots must open. Readers
check every emitted sequence and payload, and report corruption when a
published snapshot points to missing or damaged records.

At `5a2f3337`, Mac and Debian ARM64 each checked 32 snapshots for fast
writes and 32 for flushed writes. For each mode, both the CLI and the
independent extractor opened both intact snapshots and reported damage
on the other 30. These copies model missing and reordered writes. They
leave physical power cuts and device flush behavior to hardware tests.

```sh
python3 scripts/check_plaintext_persisted_sectors.py target/release/plasmite
```
