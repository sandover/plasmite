# Find message 151 in a 32 KiB file

This example uses the experimental layout that preceded the [current plaintext pool format](technical-design.md). Its addresses describe that experiment.

A reader wants message 151 from the [current example pool](../../../experiments/text-preflight/fixtures/current.pool).
The file retains messages 108 through 180. This chapter follows its actual byte addresses
under the layout selected by the focused experiments.

## Read the map before following an address

Every address counts bytes from the start of the file. The first JSON object explains
the layout and records its sizes:

| Region | Start byte | End byte, excluded |
|---|---:|---:|
| Guide | 0 | 8192 |
| Control A | 8192 | 8448 |
| Control B | 8448 | 8704 |
| Wake hint | 8704 | 8768 |
| Checkpoint directory | 8768 | 9280 |
| Message ring | 9280 | 32768 |

Check both controls' fields and checksums. Choose the valid one with the greatest
**generation**, its increasing update number. Here generation 242 retains sequences
108–180, so it includes 151. The oldest record starts at 26,112; the newest starts at
21,120; the next-write position is 21,376. Physical order wraps, while sequence order
remains 108 through 180.

The directory has four 128-byte entries. The ring starts at 9,280 and has 23,488 bytes.
The wake value occupies eight aligned bytes at 8,728. A historical lookup needs no wake
operation; the [format chapter](technical-design.md#wake-readers-through-a-text-hint)
explains its separate role when a reader waits.

## Choose the checkpoint before 151

Round the requested sequence down to a multiple of 32:

```text
checkpoint = 32 * floor(151/32) = 128
slot = (128/32) % 4 = 0
slot_address = 8768 + 0*128 = 8768
```

At byte 8,768, slot zero contains this object plus padding:

```json
{"kind":"checkpoint","seq":"00000000000000000128","at":"00000000000000031232","crc32c":"97f0e914"}
```

Read `at` as byte **31,232**. Check the checkpoint CRC, then check that the record at
that address identifies sequence 128. Counters and addresses use twenty decimal digits
inside JSON strings, so ordinary JSON tools preserve their exact values.

## Read one record's length

A record contains a fixed prefix, its body, padding, a closing brace, and LF. The prefix
gives identity, length, and checksums. Controls determine publication; the record needs
no separate state flag. Message 128 has:

| Part | Size or address |
|---|---:|
| Record start | 31,232 |
| Prefix | 180 bytes |
| Body start | 31,412 |
| Body length | 58 bytes |
| Allocated record | 256 bytes |

Its body contains:

```json
{"meta":{"tags":["sample"]},"data":{"i":128,"text":"雪"}}
```

The snow character takes three UTF-8 bytes. Calculate the next record by its allocated
width, `64*ceil((180+body_bytes+2)/64)`, rather than by character count. Message 129
therefore starts at 31,488. This navigation needs no native object tree.

## Walk through the ring to 151

Skip headers 128 through 150 inclusive: **151−128=23 earlier headers**. Header 151
belongs to the target and does not count as an earlier header. Follow declared lengths,
since records can have different widths.

After header 133's record reaches byte 32,768, wrap to 9,280. The walk reaches message
151 at **13,632**, with its body at **13,812**. Its body uses 85 bytes and its allocation
uses 320:

```json
{"meta":{"tags":["sample"]},"data":{"i":151,"text":"雪雪雪雪雪雪雪雪雪雪"}}
```

A live reader checks retention, identity, prefix, bounds, and suffix under a shared lock.
It copies the body into a private snapshot, unlocks, then checks its body checksum and
complete values before returning any field. Required-data corruption produces an error
and leaves the source unchanged.

## Derive the directory size

For F=32,768, fixed front size H=8,768, checkpoint width E=128, minimum record width
M=256, and checkpoint gap K=32:

```text
N = ceil((32768 - 8768) / (32*256 + 128)) + 1 = 4
ring_start = 8768 + 4*128 = 9280
ring_bytes = 64 * floor((32768 - 9280) / 64) = 23488
```

The [index chapter](index-research.md#reserve-enough-slots-for-every-retained-checkpoint)
derives why this reserves enough slots for every retained checkpoint. The rule depends
on minimum record width, rather than an assumed average message size.

## Know what the example checks

The [generator and interruption model](../../../experiments/text-preflight/toy.py)
checks the selected byte layout and every top-level JSON object. Its
[recorded facts](../../../experiments/text-preflight/results/toy.json) include actual
positions, lengths, and checksums. The model also checks 2,311 byte-prefix interruption
states with and without retirement. It supplies no real-lock, runtime, or power-failure
result. The [technical design](technical-design.md) defines those ordinary runtime rules.

The frozen files under eval/ and the old Luna quiz describe an earlier layout. They
remain historical evidence. The implementation's artifact evaluation must use the current
guide and current rules; an old quiz score cannot validate this new example.
