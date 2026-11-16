# Find message 151 in a 32 KiB file

A reader wants message 151 from the [example pool](eval/pool-32768.jsonl). The file
retains messages 108 through 180, so the reader can start at a checkpoint and walk
forward to the target. This chapter follows the actual addresses in that file.

## Read the map before following an address

Every address counts bytes from the start of the file. The first JSON object explains
the layout and records its sizes. The example uses these byte ranges:

| Region | Start byte | End byte, excluded |
|---|---:|---:|
| Guide | 0 | 8192 |
| Control A | 8192 | 9216 |
| Control B | 9216 | 10240 |
| Checkpoint directory | 10240 | 10752 |
| Message ring | 10752 | 32768 |

The two controls describe which messages remain and where the oldest, newest, and
next-write positions sit. Each control includes an increasing update number, called its
**generation**. The reader checks the fields and checksums and chooses the valid control
with the greatest generation. In this file, that control retains sequences 108–180. The
requested 151 lies inside the range.

The directory has four entries. Each entry occupies 128 bytes and records the address of
a sequence divisible by 32. The ring starts at byte 10,752 and has 22,016 bytes for
records.

## Choose the checkpoint before 151

Round the requested sequence down to a multiple of 32:

```text
checkpoint = 32 * floor(151/32) = 128
slot = (128/32) % 4 = 0
slot_address = 10240 + 0*128 = 10240
```

At byte 10,240, slot zero contains this object plus padding:

```json
{"kind":"checkpoint","seq":"00000000000000000128","at":"00000000000000027456","crc32c":"e71d444b"}
```

The strings keep exact counters and addresses. Read `at` as the byte address **27,456**.
After checking the checkpoint's checksum, the reader checks that the record at that
address identifies message 128.

## Read one record's length

A record contains a fixed prefix, a message body, closing syntax, and padding. The
format rounds each record up to a multiple of 64 bytes so its next address follows a
consistent alignment rule. The prefix holds identity, lengths, state, and checksums.
Message 128 has:

| Part | Size or address |
|---|---:|
| Record start | 27,456 |
| Prefix | 192 bytes |
| Body start | 27,648 |
| Body length | 58 bytes |
| Allocated record | 256 bytes |

The body contains:

```json
{"meta":{"tags":["sample"]},"data":{"i":128,"text":"雪"}}
```

The generated examples use `i` to repeat the sequence in application data. The snow
character takes three UTF-8 bytes. Count encoded bytes when checking the length;
characters do not determine file addresses.

The next record starts after the current record's allocated width. The reader can repeat
that calculation without converting the JSON into a native object.

## Walk through the ring to 151

Skip headers 128 through 150 inclusive: **151−128=23 earlier headers**. Header 151
belongs to the target and does not count as an earlier header. Record widths can vary,
so follow each declared length rather than multiplying 23 by a fixed size.

The walk reaches the physical ring end and continues at the ring start. Message 151
begins at byte **12,288**, with its body at **12,480**. Its body uses 85 bytes and its
allocated record uses 320 bytes:

```json
{"meta":{"tags":["sample"]},"data":{"i":151,"text":"雪雪雪雪雪雪雪雪雪雪"}}
```

A live reader checks bounds, identity, prefix, and suffix while holding the read lock.
It copies the body into a private snapshot, releases the lock, then checks the body
checksum and complete JSON before returning any field. A damaged required record
produces a clear error and leaves the source unchanged.

## Derive the directory size

The example's four slots follow the sizing rule in the [index
chapter](index-research.md#reserve-enough-slots-for-every-retained-checkpoint). For
total size F=32,768, guide/control size H=10,240, checkpoint width E=128, minimum record
width M=256, and checkpoint gap K=32:

```text
N = ceil((32768 - 10240) / (32*256 + 128)) + 1 = 4
ring_start = 10240 + 4*128 = 10752
ring_bytes = 64 * floor((32768 - 10752) / 64) = 22016
```

This calculation reserves enough entries for the most minimum-size records the ring can
hold. It makes no assumption about average JSON size.

## Know what the example checks

The [geometry model](eval/index-model.py) and [artifact
checker](eval/check-artifacts.py) check generated positions, lengths, and checksums.
They do not operate a live pool. The [format chapter](technical-design.md) supplies the
exact reader and writer rules, including corruption behavior.

The guide inside this generated file preserves historical publication wording; use the
current format chapter for writer behavior. The earlier 4 KiB working prototype uses
another layout. The [saved v2 description](eval/description-v2.md) supplied the
successful Luna quiz; its historical publication rules differ from the current scope.
The [evaluation chapter](description-eval.md) preserves that distinction.
