"""Exercise the stopped-file extractor with standard-library fixtures."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from read_plaintext_pool import checksum

SCRIPT = Path(__file__).with_name("read_plaintext_pool.py")
U64_MAX = 2**64 - 1
IDENTITY = "8123456789abcdef0123456789abcdef"
BODY = (
    b'{"meta":{"tags":["sample"],"source":"sensor-west",'
    b'"types":{"/data/a~1~0/0":"bytes/base64"}},'
    b'"data":{"a/~":["AP8=","AP8="],"maximum":9223372036854775807,"zero":-0.0}}'
)


def fixed(kind, width, **fields):
    record = json.dumps(
        {"kind": kind, **fields, "crc32c": "00000000"}, separators=(",", ":")
    ).encode("utf-8").ljust(width - 1, b" ") + b"\n"
    return record.replace(b'"crc32c":"00000000"', f'"crc32c":"{checksum(record)}"'.encode())


def frame(seq, time, body):
    prefix = (
        f'{{"kind":"message","seq":"{seq:020d}","time_ns":"{time:020d}",'
        f'"body_bytes":"{len(body):020d}","body_crc32c":"{checksum(body)}",'
        '"header_crc32c":"00000000",  "message":'
    ).encode()
    assert len(prefix) == 180
    prefix = prefix.replace(
        b'"header_crc32c":"00000000"', f'"header_crc32c":"{checksum(prefix)}"'.encode()
    )
    record = prefix + body
    return record + b" " * (-(len(record) + 2) % 64) + b"}\n"


def control(generation, oldest, newest, head, tail=0, last=0):
    state = dict(generation=generation, oldest=oldest, newest=newest, head=head, tail=tail, last=last)
    return fixed("control", 256, **{key: f"{value:020d}" for key, value in state.items()})


def pool(path, size=32768, bodies=(BODY, BODY), **guide_options):
    index_entries = (size - 16960 + 8319) // 8320 + 1
    start = 16960 + 128 * index_entries
    ring_bytes = (size - start) // 64 * 64
    end = start + ring_bytes
    geometry = dict(
        file_bytes=size, description_at=8192, description_bytes=8192,
        control_at=16384, control_bytes=256, wake_at=16896, wake_word=16920,
        index_start=16960, index_entries=index_entries, entry_bytes=128,
        checkpoint_stride=32, ring_start=start, ring_bytes=ring_bytes,
        prefix_bytes=180, minimum_record_bytes=256,
    )
    guide = fixed("guide", 8192, format="plasmite-text-1", pool_id=IDENTITY,
                  **{key: f"{value:020d}" for key, value in geometry.items()}, **guide_options)
    first = frame(U64_MAX - 1, U64_MAX, bodies[0])
    last = frame(U64_MAX, 0, bodies[1])
    tail = end - len(first)
    with path.open("wb") as file:
        file.truncate(size)
        file.write(guide)
        file.write(fixed("description", 8192, about="independent fixture"))
        file.write(control(1, 0, U64_MAX - 2, tail))
        file.write(control(2, U64_MAX - 1, U64_MAX, start + len(last), tail, start))
        file.seek(tail)
        file.write(first)
        file.seek(start)
        file.write(last)


def extract(path):
    return subprocess.run([sys.executable, "-B", str(SCRIPT), str(path)],
                          capture_output=True, check=False, timeout=5)


class PlaintextReaderTests(unittest.TestCase):
    def test_preserves_identity_and_exact_body_across_a_large_wrap(self):
        self.assertEqual(checksum(b"123456789"), "e3069283")
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "wrapped.plasmite"
            # Sparse on the usual POSIX filesystems. Avoid making a large
            # allocation on Windows filesystems without sparse-file support.
            size = 5 * 2**30 if sys.platform != "win32" else 32768
            pool(path, size=size, advice={"future": "optional"})
            result = extract(path)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(IDENTITY.encode(), result.stderr)
        expected = [
            b'{"seq":"' + f"{seq:020d}".encode() + b'","time_ns":"'
            + f"{stamp:020d}".encode() + b'","message":' + BODY + b"}"
            for seq, stamp in [(U64_MAX - 1, U64_MAX), (U64_MAX, 0)]
        ]
        self.assertEqual(result.stdout.splitlines(), expected)

    def test_requires_cannot_silently_change_meaning(self):
        for required in (["decimal/v1"], False, None):
            with self.subTest(required=required), tempfile.TemporaryDirectory() as work:
                path = Path(work) / "feature.plasmite"
                pool(path, requires=required)
                result = extract(path)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(result.stdout, b"")
                self.assertIn(b"unsupported format or required feature", result.stderr)

    def test_ignores_unpublished_records_if_only_the_old_control_survives(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "degraded.plasmite"
            pool(path)
            first = frame(U64_MAX - 1, U64_MAX, BODY)
            start = 16960 + 128 * 3
            at = 32768 - len(first)
            with path.open("r+b") as file:
                file.seek(16384)
                file.write(control(1, U64_MAX - 1, U64_MAX - 1, start, at, at))
                file.write(b"!")
            result = extract(path)
        self.assertEqual(result.returncode, 2)
        rows = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual([int(row["seq"]) for row in rows], [U64_MAX - 1])
        self.assertIn(b"only one valid control", result.stderr)

    def test_new_control_cannot_roll_back_published_sequence(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "conflicting.plasmite"
            pool(path)
            with path.open("r+b") as file:
                file.seek(16384)
                file.write(control(3, 0, U64_MAX - 1, 16960 + 128 * 3))
            result = extract(path)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"conflicting publication controls", result.stderr)

    def test_checked_header_cannot_request_an_unbounded_body(self):
        for length in (0, 32768, 256 * 2**20 + 1, U64_MAX):
            with self.subTest(length=length), tempfile.TemporaryDirectory() as work:
                path = Path(work) / "oversized.plasmite"
                pool(path)
                start = 16960 + 128 * 3
                with path.open("r+b") as file:
                    file.seek(start)
                    prefix = bytearray(file.read(180))
                    length_field = b'"body_bytes":"'
                    length_at = prefix.index(length_field) + len(length_field)
                    prefix[length_at:length_at + 20] = f"{length:020d}".encode()
                    crc_field = b'"header_crc32c":"'
                    crc_at = prefix.index(crc_field) + len(crc_field)
                    prefix[crc_at:crc_at + 8] = b"00000000"
                    prefix[crc_at:crc_at + 8] = checksum(prefix).encode()
                    file.seek(start)
                    file.write(prefix)
                result = extract(path)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(len(result.stdout.splitlines()), 1)
                self.assertIn(f"sequence {U64_MAX}".encode(), result.stderr)
                self.assertNotIn(b"Traceback", result.stderr)

    def test_reports_bad_record_after_printing_the_verified_prefix(self):
        bodies = [
            b'{"meta":{"tags":[]},"data":{"bad":' + b"[" * 2048 + b"0" + b"]" * 2048 + b"}}",
            b'{"meta":{"tags":[]},"data":{"bad":NaN,"bad":0}}',
            b'{"meta":{"tags":[],"types":{"/data/mark":"decimal/v1"}},"data":{"mark":"1.2"}}',
        ]
        for body in bodies:
            with self.subTest(body=body[:80]), tempfile.TemporaryDirectory() as work:
                path = Path(work) / "damaged.plasmite"
                pool(path, bodies=(BODY, body))
                result = extract(path)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(len(result.stdout.splitlines()), 1)
                self.assertIn(f"sequence {U64_MAX}".encode(), result.stderr)
                self.assertNotIn(b"Traceback", result.stderr)


if __name__ == "__main__":
    unittest.main()
