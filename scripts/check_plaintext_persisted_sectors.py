"""Check records after composing old and new sectors from an interrupted append.

Usage: python3 scripts/check_plaintext_persisted_sectors.py /path/to/plasmite
"""

import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


SECTOR = 4096


def check_messages(stdout, expected, offline):
    previous = None
    for line in stdout.splitlines():
        row = json.loads(line)
        sequence = int(row["seq"])
        data = row["message"]["data"] if offline else row["data"]
        assert data == expected[sequence], (sequence, data)
        assert previous is None or sequence == previous + 1, (previous, sequence)
        previous = sequence


def check(binary, extractor, root, durability):
    intact = root / "intact.plasmite"
    mixed = root / "mixed.plasmite"
    base = [binary, "--format", "json"]
    subprocess.run(base + ["pool", "create", "--size", "64K", str(intact)],
                   check=True, capture_output=True, timeout=5)
    expected = {seq: {"n": seq, "text": "λ" * 64} for seq in range(1, 201)}
    contents = "".join(json.dumps(item) + "\n" for item in expected.values()).encode()
    subprocess.run(base + ["feed", "-i", "json", str(intact)], input=contents,
                   check=True, capture_output=True, timeout=5)
    before = intact.read_bytes()
    expected[201] = {"n": 201, "text": "σ" * 6000}
    subprocess.run(base + ["feed", "-i", "json", "--durability", durability, str(intact)],
                   input=(json.dumps(expected[201]) + "\n").encode(),
                   check=True, capture_output=True, timeout=5)
    after = intact.read_bytes()
    assert len(before) == len(after) and len(before) % SECTOR == 0
    changed = [offset for offset in range(0, len(before), SECTOR)
               if before[offset:offset + SECTOR] != after[offset:offset + SECTOR]]
    assert 2 <= len(changed) <= 8, changed
    # Test every subset of changed sectors. The old and new snapshots anchor
    # the corpus, and mixed cases model plausible loss and reordering branches.
    masks = range(1 << len(changed))
    errors = [0, 0]
    for mask in masks:
        sample = bytearray(before)
        for i, offset in enumerate(changed):
            if mask & (1 << i):
                sample[offset:offset + SECTOR] = after[offset:offset + SECTOR]
        mixed.write_bytes(sample)
        commands = (base + ["fetch", str(mixed)], [sys.executable, "-B", extractor, str(mixed)])
        for index, command in enumerate(commands):
            result = subprocess.run(command, capture_output=True, timeout=5)
            check_messages(result.stdout, expected, offline=bool(index))
            if mask in (0, (1 << len(changed)) - 1):
                assert result.returncode == 0 and result.stdout, result.stderr
            if result.returncode:
                errors[index] += 1
                permitted = (1, 2) if index else (7,)  # Extractor report or CLI Corrupt.
                assert result.returncode in permitted, result.stderr
                assert b"Traceback" not in result.stderr, result.stderr
    assert all(errors), errors
    print(f"{durability}: {len(masks)} snapshots across {len(changed)} changed sectors; "
          f"CLI reported {errors[0]} damaged snapshots, extractor reported {errors[1]}.")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    binary = str(Path(sys.argv[1]).resolve())
    extractor = str(Path(__file__).with_name("read_plaintext_pool.py"))
    with TemporaryDirectory(prefix="plasmite-persisted-sectors-") as scratch:
        for durability in ("fast", "flush"):
            root = Path(scratch, durability)
            root.mkdir()
            check(binary, extractor, root, durability)


if __name__ == "__main__":
    main()
