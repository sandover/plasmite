# Plaintext pool file format

`plasmite pool create --text` creates a `plasmite-text-1` file. Binary pools remain the default. Both use the same sequence, retention, follow, and fetch rules. The storage choice does not change the network protocols or the supported message representations.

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

The guide in [the writer's source](../../../src/core/text_pool_guide.txt) travels with every file. The standard-library [reference extractor](../../../scripts/read_plaintext_pool.py) reads from the guide and follows the ring without Plasmite or Lite3. It seeks to each record in a stopped file using byte offsets, so recovery does not need to map the entire file.

## Read retained messages

1. Verify both publication controls. Use the valid record with the higher generation. Equal generations must agree. A newer generation cannot announce a lower newest sequence. An empty range has zero `oldest`, `tail`, and `last`. It can retain a nonzero sequence high-water mark.
2. Start at the control's `tail` and walk exactly the retained sequences, through `newest`. Each message starts with a fixed 180-byte prefix. The exact punctuation, spacing, and positions appear in [the format constants](../../../src/core/text_pool.rs). Verify the prefix checksum and the expected sequence. Read exactly `body_bytes` after the prefix and verify its checksum. Read the closing brace and LF after any padding. The complete record occupies `64 * ceil((180 + body_bytes + 2) / 64)` bytes.
3. Wrap to the ring start at the end of the ring or at a space-only trailing gap. The final record must start at `last` and end at `head`, wrapping the end address to the ring start if needed. Ignore old bytes outside the retained range. Neither a checkpoint nor the wake hint publishes a record.

Checks use CRC32C with the Castagnoli polynomial, rendered as eight lowercase hex digits. The check value for ASCII `123456789` is `e3069283`. The guide, description, controls, and checkpoints cover the padded unit including LF with their `crc32c` digits zeroed. The header checksum covers the 180-byte prefix with only its own digits zeroed. The body checksum covers precisely the message body, without the wrapper or the padding.

Each body is a JSON object with `meta` and `data`. The client gets the same sequence and timestamp from this record as it gets through the Plasmite API. `data` holds an object. `meta.tags` contains the tags, and `meta.sender` can carry an authenticated sender. The optional `meta.source` identifies the writer’s declared label. `meta.types` stores a JSON Pointer from `/data` to each native byte value with the marker `bytes/base64`. Only marked strings represent bytes. The disk body preserves signed 64-bit integers, finite binary64 numbers, and negative zero. Duplicate JSON object keys use the last value. API JSON is the ordinary JSON projection of the message. Callers that want Lite3 bytes can request the existing Lite3 export. Feeding a message into another pool gives it a fresh destination sequence and time, with the original data and tags.

## Recover without reusing sequence numbers

Writers hold the existing pool file lock. To reuse space, a writer first updates both controls to forget the expired messages. It preserves the last published sequence even if retirement empties the ring. It then writes the new record and finally publishes that record by advancing one control. Cooperating readers see complete messages. If a writer process exits during the operation, a valid control can still identify the boundary that reader may trust.

If either control fails validation, Plasmite refuses a normal open. The reference extractor can take the one valid control and export its checkable retained range. It returns status 2 and reports that the newest published history is uncertain. A scan that encounters a damaged record reports the sequence it could not verify and returns failure after any verified prefix. Keep the damaged file for inspection. To resume writing, create a new pool with a new identity. Records recovered into it receive new destination sequences. With both controls damaged, there is no authoritative retained range.

A successful explicit flush waits for the operating system to flush the mapped writes. This format does not promise crash recovery after storage reorders or loses writes during a power failure. Copy a stopped pool for a consistent offline snapshot.

## Extend without changing record meanings

- Keep the file format identifier independent of the Plasmite release number. Keep its offsets and mandatory record meanings fixed. A new API or storage optimization does not call for a file revision. SQLite’s fixed header and separate format checks offer a precedent. [SQLite file format](https://www.sqlite.org/fileformat.html)
- Put descriptive extensions in optional guide fields. Older readers ignore these fields. If a feature changes how a writer or reader must interpret the bytes, its name belongs in `requires` and older implementations refuse to open that file. New files currently leave `requires` empty. PNG uses a similar distinction between required and ancillary chunks. [PNG chunk naming](https://www.w3.org/TR/png/#5Chunk-naming-conventions)
- Keep derived indexes and wake hints separate from the facts that identify retained messages. A standalone reader needs no knowledge of the operating system's waiting mechanism or any particular index. Parquet similarly distinguishes compatibility requirements from optional performance features. [Parquet format versions](https://parquet.apache.org/docs/file-format/versions/)
- Keep the storage choice at pool creation. Message operations and language adapters deal in logical values. Document named encoding requests that callers already need, such as Lite3 export, using their actual encoding names. Changing the backing format does not change the meaning of those requests.
