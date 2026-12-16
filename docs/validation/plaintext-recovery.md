# Plaintext pool recovery checks

These checks cover independent extraction, writer termination, and interrupted writes to copied pool files. See the [file specification](../../spec/plaintext/v1/SPEC.md) for the recovery rules and the [test commands](../record/testing.md#damaged-plaintext-pools) to repeat the checks.

## Independent recovery checks

The standalone test creates a sparse 5 GiB file on the Mac with two retained messages across the wrap boundary. The first record is past 4 GiB. The extractor checks both controls and prints the exact body, including typed-byte pointers, the maximum 64-bit sequence and time, and negative zero. Separate fixtures cover unknown or malformed required features, a surviving older control, conflicting generations, and invalid body data after a verified record. The test checks large file offsets on the Mac. The ARMv7 QEMU run checked the mapping limit, read and write compatibility with ARM64, and wake-up under concurrent writes. [Debian VM and QEMU checks](debian-vm-validation.md#plaintext-pools-under-armv7-emulation)

## Writer process crashes

On macOS and Debian ARM64, the `bc3d78ac` release build passed 24 rounds of forced writer termination per host. Three writers appended to a 64 KiB pool in each round. The test killed one writer after its first receipt, allowed the other two to finish, and opened the pool again. Every retained receipt matched its original message, the retained range had no holes, and each round advanced beyond the previous high-water sequence.

The same probe passed on Mac and Debian ARM64 at `5a2f3337`, and on Windows ARM64 with the x64-emulated `8e72329c` executable, which predates the damaged-snapshot reader fix. The probe uses disposable pools and fast writes, so it covers process termination on a running system.

## Interrupted disk snapshots

The probe combines the old and new 4 KiB chunks from a stopped pool across one wrapped append. It tries every combination of the chunks that changed. The original and fully written snapshots must open. Readers check every emitted sequence and payload, and report corruption when a published snapshot points to missing or damaged records.

At `5a2f3337`, Mac and Debian ARM64 each checked 32 snapshots for fast writes and 32 for flushed writes. For each mode, both the CLI and the independent extractor opened both intact snapshots and reported damage on the other 30. These copies model missing and reordered writes. They leave physical power cuts and device flush behavior to hardware tests.

## Raspberry Pi 2 wrap padding

On December 15, 2026, the physical ARMv7 Pi ran the process and sector probes on its ext4 SD card. The second 2.0.4 preview and the corrected build each survived 24 writer terminations. Both kept every retained receipt consistent with its payload after each reopen.

The sector probe changed six 4 KiB sectors. In both fast and flush modes the preview CLI accepted one mixed snapshot that the independent extractor rejected. The last sector still held old bytes after the first space in the wrap region. The CLI returned the expected records, but missed the damage. The [file specification](../../spec/plaintext/v1/SPEC.md#read-retained-messages) requires spaces through the ring end before wrapping.

The corrected reader checks the full wrap region. In each durability mode both readers accepted the two intact snapshots and rejected all 62 mixed snapshots. These checks simulate lost or reordered sectors with the OS running. They do not establish what survives a physical power cut.

Restore the [benchmark catalog](../performance/catalog.json) dataset `raspberry-pi-2 resilience` for the per-build diagnostics and source patch.
