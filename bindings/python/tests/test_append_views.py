"""Direct producer semantics shared by the native and compatibility backends."""

import gc
import math
import unittest
from tempfile import TemporaryDirectory

import plasmite
from plasmite import _views


class AppendViews(unittest.TestCase):
    def setUp(self):
        self.directory = TemporaryDirectory()
        self.client = plasmite.Client(self.directory.name)
        self.pool = self.client.create_pool("producer", 8 * 1024 * 1024)

    def tearDown(self):
        self.pool.close()
        self.client.close()
        self.directory.cleanup()

    def append_view(self, value, tags=None, durability=plasmite.Durability.FAST):
        with self.pool._lock:
            return _views.append_view(self.pool, value, tags, durability)

    def test_exact_values_and_retained_result(self):
        shared = {"value": 7}
        data = {
            "values": (None, True, False, -(1 << 63), (1 << 63) - 1, -0.0),
            "unicode": "é\0😀",
            "nested": [shared, shared],
        }
        message = self.append_view(data, ["tag", "nul\0tag"])
        data["nested"][0]["value"] = 9
        self.assertEqual(message.data["nested"][0]["value"], 7)
        self.assertEqual(message.data["nested"][1]["value"], 7)
        self.assertEqual(message.data["unicode"], "é\0😀")
        self.assertEqual(message.data["values"][3], -(1 << 63))
        self.assertEqual(message.data["values"][4], (1 << 63) - 1)
        self.assertEqual(math.copysign(1, message.data["values"][-1]), -1)
        self.assertEqual(list(message.tags), ["tag", "nul\0tag"])
        with self.pool.fetch(since=message.seq) as reader:
            self.assertEqual(next(reader)._view.data, message.data)
        child = message.data["nested"]
        del message
        self.pool.close()
        self.client.close()
        gc.collect()
        self.assertEqual(child[0]["value"], 7)

    def test_binary_inputs_are_snapshots(self):
        mutable = bytearray(b"mutable")
        buffer = memoryview(mutable)
        message = self.append_view({"a": b"immutable", "b": mutable, "c": buffer})
        mutable[:] = b"changed"
        self.assertEqual(
            _views.to_native(message.data),
            {"a": b"immutable", "b": b"mutable", "c": b"mutable"},
        )
        self.assertTrue(message.data["b"].readonly)
        self.assertEqual(
            bytes(
                self.append_view({"slice": memoryview(b"abcd")[::2]}).data["slice"]
            ),
            b"ac",
        )

    def test_feed_receipt_preserves_typed_body_and_source(self):
        with self.client.open("producer", source="python:fixture") as writer:
            mutable = bytearray(b"owned")
            data = {"a/~": [memoryview(b"abcd")[::2], {"raw": mutable}], "zero": -0.0}
            receipt = writer.feed(data, ["nul\0tag"], durability=plasmite.Durability.FLUSH)
        mutable[:] = b"other"
        with self.pool.fetch(since=receipt.seq) as reader:
            message = next(reader)
        self.assertEqual((receipt.seq, receipt.time), (message.seq, message.time))
        self.assertEqual(message.source, "python:fixture")
        self.assertEqual(message.tags, ["nul\0tag"])
        self.assertEqual(message.data["a/~"], [b"ac", {"raw": b"owned"}])
        self.assertEqual(math.copysign(1, message.data["zero"]), -1)

    def test_feed_receipt_rejects_invalid_native_inputs_before_publish(self):
        cycle = []
        cycle.append(cycle)
        first = self.pool.feed({}).seq
        with self.assertRaisesRegex(plasmite.UsageError, r"9223372036854775808.*\/data\/nested\/0"):
            self.pool.feed({"nested": [1 << 63]})
        with self.assertRaises(plasmite.UsageError):
            self.pool.feed({"not-finite": float("inf")})
        with self.assertRaises(ValueError):
            self.pool.feed({"cycle": cycle})
        self.assertEqual(self.pool.feed({}).seq, first + 1)

    def test_forwarding_and_logical_slices(self):
        original = self.append_view(
            {
                "nested": {"integer": (1 << 63) - 1, "text": "é"},
                "array": [0, {"x": 1}, 2, {"x": 3}],
                "bytes": b"abcdef",
            },
            ["original", "nul\0tag"],
        )
        forwarded = self.append_view(original)
        self.assertEqual(list(forwarded.tags), ["original", "nul\0tag"])
        self.assertEqual(bytes(plasmite.Message(forwarded)._snapshot()), bytes(plasmite.Message(original)._snapshot()))
        retagged = self.append_view(original.data, [])
        self.assertEqual(list(retagged.tags), [])
        self.assertEqual(
            _views.to_native(retagged.data), _views.to_native(original.data)
        )
        subtree = self.append_view(original.data["nested"], ["subtree"])
        self.assertEqual(
            _views.to_native(subtree.data), {"integer": (1 << 63) - 1, "text": "é"}
        )
        nested = self.append_view(
            {
                "object": original.data["nested"],
                "array": original.data["array"],
                "reverse": original.data["array"][::-2],
                "empty": original.data["array"][0:0],
                "bytes": original.data["bytes"][::-2],
            }
        )
        self.assertEqual(
            _views.to_native(nested.data),
            {
                "object": {"integer": (1 << 63) - 1, "text": "é"},
                "array": [0, {"x": 1}, 2, {"x": 3}],
                "reverse": [{"x": 3}, {"x": 1}],
                "empty": [],
                "bytes": b"fdb",
            },
        )
        child = nested.data["reverse"]
        del original, forwarded, retagged, subtree, nested
        self.pool.close()
        self.client.close()
        gc.collect()
        self.assertEqual(_views.to_native(child), [{"x": 3}, {"x": 1}])

    def test_cycles_and_invalid_values_do_not_publish(self):
        first = self.append_view({}).seq
        cycle = []
        cycle.append(cycle)
        for value in [
            {"cycle": cycle},
            {"number": 1 << 63},
            {"number": -(1 << 63) - 1},
            {"number": float("nan")},
            {"number": float("inf")},
            {"bad\0key": 1},
            {1: "key"},
            {"unicode": "\ud800"},
        ]:
            with self.assertRaises(
                (ValueError, OverflowError, TypeError, plasmite.PlasmiteError)
            ):
                self.append_view(value)
        self.assertEqual(self.append_view({}).seq, first + 1)

    def test_subclasses_reject_without_running_hooks(self):
        calls = []

        class CustomList(list):
            def __iter__(self):
                calls.append("iter")
                return super().__iter__()

        class CustomInt(int):
            def __int__(self):
                calls.append("int")
                return 7

        class CustomString(str):
            def encode(self, *args, **kwargs):
                calls.append("encode")
                return b"changed"

        for value in [CustomList([1]), CustomInt(2), CustomString("text"), object()]:
            with self.assertRaises(TypeError):
                self.append_view({"custom": value})
        with self.assertRaises(TypeError):
            self.append_view({CustomString("key"): 1})
        self.assertEqual(calls, [])
        # Existing JSON behavior stays available explicitly.
        receipt = self.pool.feed({"custom": CustomInt(2)})
        with self.pool.fetch(since=receipt.seq) as reader:
            self.assertEqual(next(reader).data["custom"], 2)

    def test_tag_iterator_can_close_handle_before_native_use(self):
        def tags():
            self.pool.close()
            yield "tag"

        from unittest.mock import patch

        from plasmite import _views

        with patch.object(_views.backend, "append") as native_append:
            with self.assertRaises(plasmite.PlasmiteError) as caught:
                self.append_view({"value": 1}, tags())
            native_append.assert_not_called()
        self.assertEqual(caught.exception.kind, plasmite.ErrorKind.USAGE)
        self.assertIn("pool is closed", str(caught.exception))

    def test_durability_conversion_can_close_handle_before_native_use(self):
        pool = self.pool

        class ClosePool:
            def __int__(self):
                pool.close()
                return 0

        from unittest.mock import patch

        from plasmite import _views

        with patch.object(_views.backend, "append") as native_append:
            with self.assertRaises(plasmite.PlasmiteError) as caught:
                self.append_view({"value": 1}, durability=ClosePool())
            native_append.assert_not_called()
        self.assertEqual(caught.exception.kind, plasmite.ErrorKind.USAGE)
        self.assertIn("pool is closed", str(caught.exception))

    def test_growth_runs_tag_iterable_once(self):
        calls = []

        def tags():
            calls.append("tags")
            yield "large"

        message = self.append_view({"large": "x" * (1024 * 1024)}, tags())
        self.assertEqual(calls, ["tags"])
        self.assertEqual(len(message.data["large"]), 1024 * 1024)
        self.assertEqual(list(message.tags), ["large"])

    @unittest.skipIf(__import__("sys").platform == "win32", "uses Unix flock")
    def test_waiting_for_storage_does_not_hold_the_gil(self):
        import subprocess
        import sys

        code = r"""
import fcntl
from pathlib import Path
from tempfile import TemporaryDirectory
import threading
import time
import plasmite

with TemporaryDirectory() as directory, plasmite.Client(directory) as client:
    with client.open("blocked", create=True) as pool:
        with (Path(directory) / "blocked.plasmite").open("r+b") as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            output = []
            worker = threading.Thread(target=lambda: output.append(pool.feed({"value": 1})))
            worker.start()
            # The main Python thread must run while native append waits on flock.
            time.sleep(.05)
            assert not output
            fcntl.flock(file, fcntl.LOCK_UN)
            worker.join(2)
            assert not worker.is_alive()
            with pool.fetch(since=output[0].seq) as reader:
                assert next(reader).data["value"] == 1
"""
        subprocess.run([sys.executable, "-c", code], check=True, timeout=5)

    def test_forwarding_uses_stored_bytes_after_editing_data(self):
        receipt = self.pool.feed({"value": 7})
        with self.pool.fetch(since=receipt.seq) as reader:
            message = next(reader)
        message.data["value"] = 9
        self.assertEqual(message.data["value"], 9)
        forwarded = self.pool.feed(message)
        self.pool.feed(message.data)
        with self.pool.fetch(since=forwarded.seq) as reader:
            self.assertEqual([item.data["value"] for item in reader], [7, 9])


if __name__ == "__main__":
    unittest.main()
