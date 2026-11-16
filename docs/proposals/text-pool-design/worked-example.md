# Find message 151 in a small pool

The [32 KiB reference file](eval/pool-32768.jsonl) shows how a historical lookup
works. It retains messages 108 through 180. To find message 151, read checkpoint
128 and follow 23 earlier record headers.

This generated file illustrates the reference layout. The reference tools check its
addresses and checksums. A live implementation still needs concurrency and corruption-handling tests.
The [technical design](technical-design.md) defines the exact rules and separates
the current corruption-handling requirements from earlier power-loss proposals.

## Read the file's map

The first JSON object carries a guide and the geometry. Calculate the directory
size from F=32,768, H=10,240, K=32, M=256, and E=128:

```text
N = ceil((32768 - 10240) / (32*256 + 128)) + 1 = 4
ring_start = 10240 + 4*128 = 10752
ring_bytes = 64 * floor((32768 - 10752) / 64) = 22016
```

The four checkpoint slots start at byte 10,240. The message ring starts at 10,752
and ends at 32,768. The valid control identifies the retained range as 108–180.

## Read checkpoint 128

The checkpoint before target 151 is `32*floor(151/32)=128`. Its slot is
`(128/32)%4=0`, at byte 10,240. The slot contains this JSON object plus padding:

```json
{"kind":"checkpoint","seq":"00000000000000000128","at":"00000000000000027456","crc32c":"e71d444b"}
```

Verify the checkpoint and check that byte **27,456** starts message 128. Its
192-byte prefix declares a 58-byte body, and the full record occupies 256 bytes.
The body begins at **27,648**:

```json
{"meta":{"tags":["sample"]},"data":{"i":128,"text":"雪"}}
```

The snow character occupies three UTF-8 bytes. Its character count cannot replace
the body's byte count.

## Follow lengths to message 151

Skip headers 128 through 150 inclusive: **151−128=23 earlier headers**. Each
record's declared body length determines its allocated width. Advance by that
width, wrapping at the physical ring end. Header 151 belongs to the target and
does not count as an earlier header.

In this file, message 151 starts at byte **12,288**, after the walk wraps. Its body
starts at **12,480**, contains 85 bytes, and occupies a 320-byte record:

```json
{"meta":{"tags":["sample"]},"data":{"i":151,"text":"雪雪雪雪雪雪雪雪雪雪"}}
```

A live reader would check bounds, identity, prefix, and suffix under the read
lock, copy the body into its own snapshot, release the lock, then check the body
checksum and complete JSON before exposing fields.

## Check the example

The [geometry model](eval/index-model.py) and [artifact checker](eval/check-artifacts.py)
check the generated positions and checksums. The
[saved v2 description](eval/description-v2.md) supplied the successful Luna retest;
the [evaluation report](description-eval.md) explains its scope and limits.
The earlier 4 KiB working text prototype uses a different layout.
