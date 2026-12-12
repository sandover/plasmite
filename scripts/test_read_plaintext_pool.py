"""Exercise the stopped-file extractor with standard-library fixtures."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from read_plaintext_pool import checksum

SCRIPT = Path(__file__).with_name("read_plaintext_pool.py")
GO_READER = None
PLASMITE = os.environ.get("PLASMITE_BIN")
U64_MAX = 2**64 - 1
TIMESTAMPS = {
    U64_MAX: "2554-07-21T23:34:33.709551615Z",
    0: "1970-01-01T00:00:00.000000000Z",
}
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


def frame(seq, time, body, legacy=False):
    if not legacy:
        stamp = TIMESTAMPS[time]
        body = f'{{"seq":{seq},"time":"{stamp}",'.encode() + body[1:]
    prefix = (
        f'{{"kind":"message","seq":"{seq:020d}","time_ns":"{time:020d}",'
        f'"body_bytes":"{len(body):020d}","body_crc32c":"{checksum(body)}",'
        '"header_crc32c":"00000000"'
        + (',  "message":' if legacy else '}')
    ).encode()
    assert len(prefix) == (180 if legacy else 168)
    prefix = prefix.replace(
        b'"header_crc32c":"00000000"', f'"header_crc32c":"{checksum(prefix)}"'.encode()
    )
    padding = b" " * (-(len(prefix) + len(body) + 2) % 64)
    if legacy:
        return prefix + body + padding + b"}\n"
    return prefix + padding + b"\n" + body + b"\n"


def control(generation, oldest, newest, head, tail=0, last=0):
    state = dict(generation=generation, oldest=oldest, newest=newest, head=head, tail=tail, last=last)
    return fixed("control", 256, **{key: f"{value:020d}" for key, value in state.items()})


def pool(path, size=32768, bodies=(BODY, BODY), *, legacy=False, **guide_options):
    index_entries = (size - 16960 + 8319) // 8320 + 1
    start = 16960 + 128 * index_entries
    ring_bytes = (size - start) // 64 * 64
    end = start + ring_bytes
    geometry = dict(
        file_bytes=size, description_at=8192, description_bytes=8192,
        control_at=16384, control_bytes=256, wake_at=16896, wake_word=16920,
        index_start=16960, index_entries=index_entries, entry_bytes=128,
        checkpoint_stride=32, ring_start=start, ring_bytes=ring_bytes,
        prefix_bytes=180 if legacy else 168, minimum_record_bytes=256,
    )
    guide = fixed("guide", 8192, format="plasmite-text-1" if legacy else "plasmite-text-2", pool_id=IDENTITY,
                  **{key: f"{value:020d}" for key, value in geometry.items()}, **guide_options)
    first = frame(U64_MAX - 1, U64_MAX, bodies[0], legacy)
    last = frame(U64_MAX, 0, bodies[1], legacy)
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


def change_checked_body_length(path, length):
    with path.open("r+b") as file:
        guide = json.loads(file.read(8192))
        start = int(guide["ring_start"])
        file.seek(start)
        prefix = bytearray(file.read(int(guide["prefix_bytes"])))
        length_field = b'"body_bytes":"'
        length_at = prefix.index(length_field) + len(length_field)
        prefix[length_at:length_at + 20] = f"{length:020d}".encode()
        crc_field = b'"header_crc32c":"'
        crc_at = prefix.index(crc_field) + len(crc_field)
        prefix[crc_at:crc_at + 8] = b"00000000"
        prefix[crc_at:crc_at + 8] = checksum(prefix).encode()
        file.seek(start)
        file.write(prefix)


def extract(path):
    python = subprocess.run([sys.executable, "-B", str(SCRIPT), str(path)],
                            capture_output=True, check=False, timeout=5)
    with path.open("rb") as file:
        current = b'"plasmite-text-2"' in file.read(8192)
    if GO_READER is not None and current:
        independent = subprocess.run([GO_READER, path], capture_output=True, check=False, timeout=5)
        assert (independent.returncode, independent.stdout) == (python.returncode, python.stdout), (
            python.stderr, independent.stderr,
        )
    return python


def verify_plasmite(path, expected):
    if not PLASMITE:
        return
    native = subprocess.run([PLASMITE, "--format", "json", "fetch", path],
                            capture_output=True, check=False, timeout=5)
    assert native.returncode == 0, native.stderr
    values = [json.loads(line) for line in native.stdout.splitlines()]
    archived = [json.loads(line) for line in expected.splitlines()]
    assert [value["seq"] for value in values] == [int(row["seq"]) for row in archived]
    assert [value["time"] for value in values] == [TIMESTAMPS[int(row["time_ns"])] for row in archived]
    assert [dict(meta=value["meta"], data=value["data"]) for value in values] == [
        row["message"] for row in archived
    ]


class PlaintextReaderTests(unittest.TestCase):
    def test_empty_range_ignores_old_records(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "empty.plasmite"
            pool(path)
            initial = control(3, 0, U64_MAX, 16960 + 128 * 3)
            with path.open("r+b") as file:
                file.seek(16384)
                file.write(initial * 2)
            result = extract(path)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, b"")
            verify_plasmite(path, result.stdout)

    def test_stored_byte_markers_and_limits_agree_with_plasmite(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "current.plasmite"
            pool(path)
            result = extract(path)
            self.assertEqual(result.returncode, 0, result.stderr)
            verify_plasmite(path, result.stdout)

    def test_recovery_keeps_duplicate_tags_and_order(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "tags.plasmite"
            body = BODY.replace(b'["sample"]', b'["sample","west","sample"]')
            pool(path, bodies=(BODY, body))
            result = extract(path)
            self.assertEqual(result.returncode, 0, result.stderr)
            rows = [json.loads(line) for line in result.stdout.splitlines()]
            self.assertEqual(rows[-1]["message"]["meta"]["tags"], ["sample", "west", "sample"])
            verify_plasmite(path, result.stdout)

    def test_preserves_identity_and_exact_body_across_a_large_wrap(self):
        self.assertEqual(checksum(b"123456789"), "e3069283")
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "wrapped.plasmite"
            # Sparse on the usual POSIX filesystems. Avoid making a large
            # allocation on Windows filesystems without sparse-file support.
            size = 5 * 2**30 if sys.platform != "win32" else 32768
            pool(path, size=size, advice={"future": "optional"})
            result = extract(path)
            verify_plasmite(path, result.stdout)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(IDENTITY.encode(), result.stderr)
        expected = [
            b'{"seq":"' + f"{seq:020d}".encode() + b'","time_ns":"'
            + f"{stamp:020d}".encode() + b'","message":' + BODY + b"}"
            for seq, stamp in [(U64_MAX - 1, U64_MAX), (U64_MAX, 0)]
        ]
        self.assertEqual(result.stdout.splitlines(), expected)

    def test_reads_the_older_preview_format(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "preview.plasmite"
            pool(path, legacy=True)
            result = extract(path)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(result.stdout.splitlines()), 2)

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
                change_checked_body_length(path, length)
                result = extract(path)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(len(result.stdout.splitlines()), 1)
                self.assertIn(f"sequence {U64_MAX}".encode(), result.stderr)
                self.assertNotIn(b"Traceback", result.stderr)

    def test_reports_bad_record_after_printing_the_verified_prefix(self):
        bodies = [
            BODY.replace(b'"data":', b'"data":\n'),
            BODY.replace(b'"data":', b'"data":\r'),
            b'{"meta":{"tags":[]},"data":{"bad":' + b"[" * 2048 + b"0" + b"]" * 2048 + b"}}",
            b'{"meta":{"tags":[]},"data":{"bad":NaN,"bad":0}}',
            b'{"meta":{"tags":[],"types":{"/data/mark":"decimal/v1"}},"data":{"mark":"1.2"}}',
            b'{"meta":{"tags":[]},"data":{"text":"\\uD800"}}',
            b'{"meta":{"tags":[]},"data":{"text":"\xff"}}',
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

    def test_duplicate_keys_are_allowed_only_in_data(self):
        good = b'{"meta":{"tags":[]},"data":{"count":1,"count":2,"text":"a\\nb\\rc"}}'
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "duplicates.plasmite"
            pool(path, bodies=(BODY, good))
            result = extract(path)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout.splitlines()[-1])["message"]["data"],
                             {"count": 2, "text": "a\nb\rc"})
            verify_plasmite(path, result.stdout)

            for bad in (
                b'{"meta":{"tags":[],"tags":[]},"data":{}}',
                b'{"meta":{"tags":[]},"data":{},"data":{}}',
            ):
                with self.subTest(body=bad):
                    pool(path, bodies=(BODY, bad))
                    result = extract(path)
                    self.assertEqual(result.returncode, 1, result.stderr)
                    self.assertEqual(len(result.stdout.splitlines()), 1)
                    if PLASMITE:
                        native = subprocess.run([PLASMITE, "--format", "json", "fetch", path],
                                                capture_output=True, timeout=5)
                        self.assertNotEqual(native.returncode, 0, native.stdout)
                        self.assertIn(b"Corrupt", native.stderr)


if __name__ == "__main__":
    if "--with-go" in sys.argv:
        sys.argv.remove("--with-go")
        with tempfile.TemporaryDirectory() as directory:
            GO_READER = Path(directory) / ("read-pool.exe" if sys.platform == "win32" else "read-pool")
            subprocess.run(["go", "build", "-o", GO_READER, SCRIPT.with_suffix(".go")], check=True)
            unittest.main()
    else:
        unittest.main()
