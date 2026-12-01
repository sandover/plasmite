# Plaintext pool file format

`plasmite pool create` in 2.0 creates a `plasmite-text-2` file.

A stopped plaintext pool is a UTF-8 file with enough information to recover retained messages in sequence order using a standard JSON parser and CRC32C. The immutable guide explains how to read the file. The separate description belongs to the application. For example, a description can say that `temp_c` is a Celsius reading taken in the kitchen, and show a representative object. Plasmite displays that description in `pool info`. It does not use it to reject messages or change their meaning.

## Layout

All offsets count bytes from the start of the file. The file uses LF line endings and ASCII spaces for padding. A fixed JSON unit ends with spaces and one LF. The guide gives the geometry so a reader can work from the file alone.

| Region | Location | Purpose |
| --- | --- | --- |
| Guide | Bytes 0 through 8,191 | Format name, pool identity, geometry, and reading instructions |
| Description | Bytes 8,192 through 16,383 | Optional `about` and `example` |
| Publication controls | Bytes 16,384 through 16,895 | Two 256-byte records that name the retained sequence range and its addresses |
| Wake hint | Bytes 16,896 through 16,959 | Advisory change indicator at byte 16,920 |
| Sparse checkpoints | Byte 16,960 to the ring start | One 128-byte checkpoint slot per 32 minimum-size messages, plus space to avoid aliasing a retained checkpoint |
| Message ring | Starts after the last checkpoint | Whole 64-byte units, with at most 63 trailing spaces outside the ring |

Given file size `F`, the checkpoint count is `ceil((F - 16960) / (32 * 256 + 128)) + 1`. The ring starts at `16960 + 128 * count`. Its size is the remaining length rounded down to a multiple of 64. The format accepts files from 32,768 through 35,734,127,903,040 bytes. The upper bound uses all 4,294,967,295 checkpoint slots. The application also needs enough address space to map the file. See the [build limits](../../v2/SPEC.md#limits). The random 128-bit `pool_id` appears as 32 lowercase hex digits. Counters, times, lengths, and addresses in the guide and control records are 20-digit decimal strings. The file uses one ID throughout its lifetime. Treat a stopped copy as a read-only copy of that same identity.

The guide contains `format`, `pool_id`, `file_bytes`, `description_at`, `description_bytes`, `control_at`, `control_bytes`, `wake_at`, `wake_word`, `index_start`, `index_entries`, `entry_bytes`, `checkpoint_stride`, `ring_start`, `ring_bytes`, `prefix_bytes`, `minimum_record_bytes`, optional `requires`, and `crc32c`. The `*_at` fields and `wake_word`, `index_start`, and `ring_start` are absolute byte addresses. `prefix_bytes` is 168 and `minimum_record_bytes` is 256. A reader can skip advisory fields such as `readme`. A stopped-file reader can seek by byte address to recover a pool without mapping it.

## Read retained messages

1. Verify both publication controls. Use the valid record with the higher generation. Equal generations must agree. A newer generation cannot announce a lower newest sequence. An empty range has zero `oldest`, `tail`, and `last`. It can retain a nonzero sequence high-water mark. Head and nonzero tail and last addresses identify aligned starts in the ring.
2. Start at the control's `tail` and walk exactly the retained sequences, through `newest`. Each record has an integrity line followed by the message line. The first 168 bytes hold the integrity JSON object. Verify its checksum and the expected sequence. The complete record occupies `64 * ceil((168 + body_bytes + 2) / 64)` bytes. Spaces pad the integrity line before its LF. The final `body_bytes + 1` bytes hold the message and its LF. Verify the message checksum and match its sequence and time to the integrity line. The entire message line can use up to 268,435,456 bytes before the LF.
3. Wrap to the ring start at the end of the ring or at a space-only trailing gap. The final record must start at `last` and end at `head`, wrapping the end address to the ring start if needed. Ignore old bytes outside the retained range. Neither a checkpoint nor the wake hint publishes a record.

Controls and integrity lines use compact JSON with the following field order. The examples show the fields before the writer calculates the checksums.

```json
{"kind":"control","generation":"00000000000000000000","oldest":"00000000000000000000","newest":"00000000000000000000","head":"00000000000000017344","tail":"00000000000000000000","last":"00000000000000000000","crc32c":"00000000"}
{"kind":"message","seq":"00000000000000000001","time_ns":"00000000000000000000","body_bytes":"00000000000000000075","body_crc32c":"00000000","header_crc32c":"00000000"}
```

Checks use CRC32C with the reflected Castagnoli polynomial `82f63b78` and an initial and final XOR of `ffffffff`. Write the result as eight lowercase hex digits. The check value for ASCII `123456789` is `e3069283`. The guide, description, controls, and checkpoints cover the padded unit including LF with their `crc32c` digits zeroed. The header checksum covers the 168 bytes of the integrity JSON with only its own digits zeroed. The body checksum covers the message line up to its LF.

Each message line has `seq`, `time`, `meta` and `data`, in that order. The CLI, HTTP and UDP return that same line. The timestamp uses RFC 3339 in UTC with nine fractional digits. `data` holds an object. `meta.tags` contains the tags, and `meta.sender` can carry an authenticated sender. The optional `meta.source` identifies the writer’s declared label. `meta.types` stores a JSON Pointer from `/data` to each native byte value with the marker `bytes/base64`. Only marked strings represent bytes. The disk body preserves signed 64-bit integers, finite binary64 numbers, and negative zero. Each envelope and metadata field appears at most once. If an object inside `data` repeats a key, the last value wins. A reader rejects invalid UTF-8, lone surrogate escapes, and NUL in object keys. Feeding a message into another pool gives it a fresh destination sequence and time, with the original data and tags.

Every stored message has a `meta.tags` array. It preserves tag order and duplicates, and it is empty when unset. Writers reject empty-string tags with `Usage`. Tag filters match every requested string exactly, regardless of order or duplicates.

Feed adapters reject bare integer tokens outside the signed 64-bit range and report the original token and its JSON Pointer. A fraction or exponent denotes a finite binary64 number. Writers can use strings for larger integers.

## Recover without reusing sequence numbers

Writers hold the existing pool file lock. To reuse space, a writer first updates both controls to forget the expired messages. It preserves the last published sequence even if retirement empties the ring. It then writes the new record and finally publishes that record by advancing one control. Cooperating readers see complete messages. If a writer process exits during the operation, a valid control can still identify the boundary that reader may trust.

If either control fails validation, Plasmite refuses a normal open. The reference extractor can take the one valid control and export its checkable retained range. It returns status 2 and reports that the newest published history is uncertain. A scan that encounters a damaged record reports the sequence it could not verify and returns failure after any verified prefix. Keep the damaged file for inspection. To resume writing, create a new pool with a new identity. Records recovered into it receive new destination sequences. With both controls damaged, there is no authoritative retained range.

A successful explicit flush waits for the operating system to flush the mapped writes. This format does not promise crash recovery after storage reorders or loses writes during a power failure. Copy a stopped pool for a consistent offline snapshot.

## Extend without changing record meanings

- Keep the file format identifier independent of the Plasmite release number. Keep its offsets and mandatory record meanings fixed. A new API or storage optimization does not call for a file revision. SQLite’s fixed header and separate format checks offer a precedent. [SQLite file format](https://www.sqlite.org/fileformat.html)
- Put descriptive extensions in optional guide fields. Older readers ignore these fields. If a feature changes how a writer or reader must interpret the bytes, its name belongs in `requires` and older implementations refuse to open that file. New files currently leave `requires` empty. PNG uses a similar distinction between required and ancillary chunks. [PNG chunk naming](https://www.w3.org/TR/png/#5Chunk-naming-conventions)
- Keep derived indexes and wake hints separate from the facts that identify retained messages. A standalone reader needs no knowledge of the operating system's waiting mechanism or any particular index. Parquet similarly distinguishes compatibility requirements from optional performance features. [Parquet format versions](https://parquet.apache.org/docs/file-format/versions/)
- Future Plasmite versions continue to read this base format. Future required encodings, including new meanings in `meta.types`, have a new format name or a named requirement in the file guide. A later version can rebuild derived indexes from retained records.
