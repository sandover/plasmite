# Plaintext pool file format

This specification defines `plasmite-text-2`, the file format of every Plasmite 2.0 pool. It is written for people who build an independent reader, recover messages from a damaged pool, or want to know exactly what sits on disk.

A pool is one fixed-size UTF-8 file. A few fixed-size JSON records at the front describe the file, and the rest is a ring of messages, two lines each. Given a stopped pool, a JSON parser and CRC32C, a reader can recover every retained message in order without Plasmite. Two such readers, written from this document, live in the repository: [Python](../../../scripts/read_plaintext_pool.py) and [Go](../../../scripts/read_plaintext_pool.go). Each file also carries a short version of these instructions in its own guide.

The [Plasmite 2.0 contract](../../v2/SPEC.md) defines what writers accept, such as integer ranges, nesting depth and tag filters. This document defines what a valid file contains.

## A message on disk

Each message is a record of two lines. The first, the integrity line, holds the record's sequence number, its time, and checksums. The second is the message exactly as the CLI and HTTP return it:

```text
{"kind":"message","seq":"00000000000000000001","time_ns":"01796235303508975000","body_bytes":"00000000000000000107","body_crc32c":"d10ae31c","header_crc32c":"2c1b2568"}                                           
{"seq":1,"time":"2026-12-02T18:15:03.508975000Z","meta":{"tags":["sensor"]},"data":{"raw":1,"temp_c":21.4}}
```

Spaces pad the integrity line, so each record fills a whole number of 64-byte units. This one takes 320 bytes. Because every record is plain JSON on its own lines, `grep` and `jq` work on a pool directly, and a reader can check each record without trusting its neighbors.

## Conventions

- Offsets and sizes count bytes from the start of the file. Open the file in binary mode.
- Lines end with LF, and ASCII spaces fill padding.
- A fixed-size record is compact JSON followed by spaces and one LF, filling its unit exactly.
- Counters, times, sizes and addresses in the fixed records and integrity lines are JSON strings of exactly 20 decimal digits, such as `"00000000000000065536"`. Fixed widths let a writer update a value in place.
- `pool_id` is a random 128-bit identifier written as 32 lowercase hex digits. It never changes over the file's life.

## Layout

| Region | Bytes | Contents |
| --- | --- | --- |
| Guide | 0–8,191 | Format name, pool identity, geometry and reading instructions |
| Description | 8,192–16,383 | The application's description of the pool |
| Publication controls | 16,384–16,895 | Two 256-byte records naming the retained messages |
| Wake hint | 16,896–16,959 | A counter that tells waiting readers something changed |
| Checkpoints | 16,960 to the ring start | 128-byte records that map sequences to ring addresses |
| Ring | Ring start to ring end | Message records, each a whole number of 64-byte units |

A file of `F` bytes has `ceil((F − 16,960) / 8,320) + 1` checkpoint slots: one for every 32 minimum-size records, plus one. The ring starts at `16,960 + 128 × slots` and runs for the remaining bytes rounded down to a multiple of 64. Up to 63 bytes of trailing padding can follow the ring end.

A file holds between 32,768 and 35,734,127,903,040 bytes. The upper bound uses all 4,294,967,295 checkpoint slots. A reader also needs enough address space to map the file, or it can seek and read instead; see the [2.0 limits](../../v2/SPEC.md#limits).

### Guide

The guide is one JSON object, padded to 8,192 bytes:

| Field | Value in `plasmite-text-2` |
| --- | --- |
| `format` | `plasmite-text-2` |
| `pool_id` | The pool's identity |
| `file_bytes` | The file size |
| `description_at`, `description_bytes` | `8192`, `8192` |
| `control_at`, `control_bytes` | `16384`, `256` |
| `wake_at`, `wake_word` | `16896`, `16920` |
| `index_start`, `index_entries`, `entry_bytes`, `checkpoint_stride` | `16960`, the slot count, `128`, `32` |
| `ring_start`, `ring_bytes` | From the formulas above |
| `prefix_bytes` | `168`, the size of an integrity line's JSON |
| `minimum_record_bytes` | `256`, the smallest record |
| `requires` | Features a reader must implement; empty in current files |
| `readme` | Plain-language reading instructions |
| `crc32c` | The guide's checksum |

All `*_at`, `wake_word`, `index_start` and `ring_start` values are absolute byte addresses. A reader checks that `file_bytes` matches the file and that the geometry matches the formulas, and stops if `requires` names anything it doesn't implement. Other fields it doesn't recognize are descriptive, and it can ignore them.

### Description

The description belongs to the application, not to Plasmite. It holds `kind` (`description`), an optional `about` string, an optional `example` object and a `crc32c`. For example, `about` might say that `temp_c` is a Celsius reading from the kitchen, with `example` showing a typical `data` object. Plasmite shows the description in `pool info` but never uses it to accept, reject or interpret messages. Writers can replace it at any time.

### Publication controls

Two control records say which messages the pool holds. Each is a compact JSON object with these fields, in this order, padded to 256 bytes:

```json
{"kind":"control","generation":"00000000000000000002","oldest":"00000000000000000001","newest":"00000000000000000002","head":"00000000000000018496","tail":"00000000000000017856","last":"00000000000000018176","crc32c":"02499270"}
```

| Field | Meaning |
| --- | --- |
| `generation` | Increases with each update; the higher valid generation wins |
| `oldest`, `newest` | The first and last retained sequence numbers |
| `tail` | Address of the record for `oldest` |
| `last` | Address of the record for `newest` |
| `head` | Address where the next record will go |

When the pool holds no messages, `oldest`, `tail` and `last` are zero. `newest` can stay nonzero, keeping the last sequence ever published so that numbering continues from it. Every nonzero address lies inside the ring on a 64-byte boundary.

### Wake hint and checkpoints

The wake hint, `{"kind":"wake","value":"AAAAAAAC"}`, holds eight URL-safe Base64 characters at byte 16,920 that encode the newest published sequence. Writers update it after each publish, and live readers on the same machine wait on those bytes to wake up.

Each checkpoint, `{"kind":"checkpoint","seq":"…","at":"…","crc32c":"…"}`, records the address of one retained sequence, so a reader can start near a sequence without scanning from `tail`. All zeros mark an empty slot.

Both are navigation aids. Neither one publishes a message, and a reader of a stopped file can ignore both. A reader that uses a checkpoint still verifies the record it finds there, and falls back to an earlier position when it fails.

## Records

The integrity line is exactly 168 bytes of compact JSON with these fields, in order:

| Field | Meaning |
| --- | --- |
| `kind` | `message` |
| `seq` | The sequence number |
| `time_ns` | The time the pool wrote the message, in Unix nanoseconds |
| `body_bytes` | Length of the message line, excluding its LF; from 1 to 268,435,456 |
| `body_crc32c` | Checksum of the message line |
| `header_crc32c` | Checksum of the 168 bytes |

Spaces and an LF follow the 168 bytes, then the message line and its LF. The record takes the smallest multiple of 64 bytes that fits both lines:

```text
record bytes = 64 × ceil((168 + body_bytes + 2) / 64)
```

The message line ends exactly at the end of the record. Its last `body_bytes + 1` bytes hold the message and its LF, and the padding before them holds only spaces and the integrity line's LF.

### Message line

The message line is one JSON object with four fields, in this order:

- `seq`: the sequence number as a JSON integer, equal to the integrity line's `seq`.
- `time`: the integrity line's `time_ns` as an RFC 3339 UTC timestamp with nine fractional digits, such as `2026-12-02T18:15:03.508975000Z`.
- `meta`: an object with these fields, and no others:
  - `tags`: an array of strings, always present, empty when the message has no tags, in the order written, with duplicates kept.
  - `sender` (optional): the name of the access key that wrote the message over HTTPS.
  - `source` (optional): a label the writer declared for itself, such as a device name.
  - `types` (optional): an object that marks byte values. Each key is a JSON Pointer under `/data`, and each value is `bytes/base64`. The value at that pointer is a string of canonical, padded Base64. An unmarked string is always just a string.
- `data`: an object holding the application's payload.

Numbers keep their exact meaning. Integers fit in signed 64 bits, other numbers are finite binary64 values, and negative zero stays negative zero. The message has at most 31 nested containers, counting `data`. The message contains exactly one of each of `seq`, `time`, `meta` and `data`. Within `meta`, `tags` appears exactly once and `sender`, `source` and `types` each appear at most once. Inside `data`, a repeated object key keeps its last value. A reader rejects invalid UTF-8, unpaired surrogate escapes and NUL characters in object keys.

## Checksums

Plasmite uses CRC32C: the reflected Castagnoli polynomial `82f63b78`, with an initial value and final XOR of `ffffffff`, written as eight lowercase hex digits. The check value for ASCII `123456789` is `e3069283`.

| Checksum | Covers |
| --- | --- |
| `crc32c` in the guide, description, controls and checkpoints | The whole fixed-size unit, including padding and LF, with its own eight digits replaced by `0` |
| `header_crc32c` | The 168-byte integrity JSON, with its own eight digits replaced by `0` |
| `body_crc32c` | The `body_bytes` bytes of the message line, excluding its LF |

## Read retained messages

To read a stopped pool:

1. **Check the guide.** Confirm the file is at least 32,768 bytes, the guide's LF is its last byte, `format` is `plasmite-text-2`, `requires` is empty or lists only features you implement, the checksum matches, `file_bytes` matches the file, and the geometry matches [Layout](#layout).
2. **Choose a control.** A control is valid when its checksum matches, its fields appear in the order shown, its range and addresses obey [Publication controls](#publication-controls), and its range fits in the ring at 256 bytes per record. Use the valid control with the higher `generation`. When both are valid, two controls with the same generation must be identical, and the older one can't name a higher `newest`. If neither is valid, the file has no trustworthy history; stop.
3. **Walk the ring.** If `oldest` is zero, the pool is empty. Otherwise, start at `tail` and read each sequence from `oldest` through `newest`. At each record, check the integrity line's checksum and expected `seq`, the record's line endings and padding, the message line's checksum, and that the message's `seq` and `time` match the integrity line. Then move forward by the record's width.
4. **Wrap once.** When the next address is the ring end, or its first byte is a space and the rest of the ring is all spaces, continue at the ring start. A walk wraps at most once.
5. **Check the end.** The record for `newest` must start at `last`, and the address after it must equal `head`, wrapping to the ring start at the ring end.

Ignore every byte outside the retained range: older records, partly written records, and padding. Never write to the file while reading it.

A chronological export writes each checked record as one JSON line that keeps its exact sequence, time and full message, and reports any damage or omission.

## How writers publish

Writers hold the pool file's lock, so only one writes at a time. To add a message, a writer:

1. Retires the oldest messages that the new record will overwrite, by updating both controls to drop them. If that empties the ring, `newest` keeps the last published sequence.
2. Writes the new record at `head`.
3. Publishes the record by updating one control to include it.

A reader therefore never sees a record that the controls name but that isn't complete. If a writer stops partway, at least one valid control still names a range whose records are whole.

A feed that asks for a flush returns after the operating system has flushed the mapped writes. The format doesn't promise recovery when storage reorders or drops writes during a power failure. For a consistent snapshot, copy a pool while no process writes to it.

## Damage and recovery

Plasmite refuses to open a pool for normal use when either control fails validation. The reference readers can still export what remains:

- **One valid control:** the reader exports that control's verified range and exits with status 2, because the most recent messages may be missing.
- **A damaged record:** the reader exports the verified records before it, names the sequence it couldn't verify, and exits with an error.
- **No valid control:** no range can be trusted, and the reader exports nothing.

A copy of a pool keeps the original's `pool_id`, so treat it as read-only. To write again after recovery, create a new pool, which gets a new identity, and feed the recovered messages into it. They receive new sequence numbers there.

## Compatibility

- The format name stays independent of Plasmite's version. A new Plasmite release, API or performance optimization doesn't change it.
- Offsets and the meaning of every required field stay fixed for `plasmite-text-2`.
- New descriptive information goes in new optional guide fields, which older readers ignore.
- A change that alters how a reader must interpret bytes, including a new marker in `meta.types`, either uses a new format name or adds a named entry to `requires`, so that older readers refuse the file instead of misreading it.
- Checkpoints and the wake hint can be rebuilt from the retained records, so future versions can change them without affecting what a pool holds.
- Future Plasmite versions keep reading this format.
