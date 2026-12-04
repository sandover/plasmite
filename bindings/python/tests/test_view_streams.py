"""Owned streaming preserves per-record tail rules across explicit batch sizes."""

import gc
import threading
import time
import unittest
from tempfile import TemporaryDirectory
from unittest.mock import patch

import plasmite
from plasmite import _views


class ViewStreams(unittest.TestCase):
    def setUp(self):
        self.directory = TemporaryDirectory()
        self.client = plasmite.Client(self.directory.name)
        self.pool = self.client.create_pool("streams", 1024 * 1024)

    def tearDown(self):
        self.pool.close()
        self.client.close()
        self.directory.cleanup()

    def test_mixed_batches_iteration_and_independent_lifetimes(self):
        for i in range(9):
            self.pool.feed({"index": i, "nested": [i]})
        with self.pool.fetch(since=1)._reader as stream:
            first = next(stream)
            middle = stream.next_batch(4, 1024 * 1024)
            rest = list(stream)
            self.assertEqual(
                [m.data["index"] for m in [first, *middle, *rest]], list(range(9))
            )
            child = middle[-1].data["nested"]
        del middle, first, rest
        self.pool.close()
        self.client.close()
        gc.collect()
        self.assertEqual(list(child), [4])

    def test_byte_limit_retry_and_poll(self):
        sent = self.pool.feed({"index": 0})
        with self.pool.fetch(since=sent.seq) as reader:
            message = next(reader)
        extent = len(message.json.encode("utf-8"))
        with self.pool.follow(since=1)._reader as stream:
            with self.assertRaises(plasmite.PlasmiteError):
                stream.next_batch(16, extent - 1, 0)
            self.assertEqual([m.seq for m in stream.next_batch(16, extent, 0)], [1])
            self.assertEqual(stream.next_batch(16, extent, 0), [])
            self.pool.feed({"index": 1})
            self.assertEqual(next(stream).seq, 2)

    def test_ready_read_keeps_order_when_a_large_record_needs_the_normal_path(self):
        rows = [{"index": 1}, {"padding": "x" * 65536}, {"index": 3}]
        with self.pool.follow() as reader, patch.object(reader, "_try_ready", True):
            for row in rows:
                self.pool.feed(row)
            self.assertEqual([next(reader).data for _ in rows], rows)
            self.assertIsNone(reader.get(timeout=0))

    def test_byte_budget_ignores_records_before_requested_sequence(self):
        self.pool.feed({"padding": "x" * 65536})
        sent = self.pool.feed({"index": 2})
        with self.pool.fetch(since=sent.seq) as reader:
            wanted = next(reader)
        with self.pool.fetch(since=wanted.seq)._reader as stream:
            result = stream.next_batch(16, len(wanted.json.encode("utf-8")), 0)
            self.assertEqual([message.seq for message in result], [wanted.seq])

    def test_batch_budget_applies_after_filtering(self):
        self.pool.feed({"padding": "x" * 65536}, ["skip"])
        sent = self.pool.feed({"padding": "x" * 65536}, ["keep"])
        with self.pool.fetch(since=sent.seq) as reader:
            large = next(reader)
        sent = self.pool.feed({"index": 3}, ["small"])
        with self.pool.fetch(since=sent.seq) as reader:
            small = next(reader)
        for count in (1, 16):
            with self.subTest(count=count):
                with self.pool.fetch(tags=["small"])._reader as stream:
                    batch = stream.next_batch(count, len(small.json.encode("utf-8")), 0)
                    self.assertEqual([item.seq for item in batch], [small.seq])
                with self.pool.fetch(tags=["keep"])._reader as stream:
                    with self.assertRaisesRegex(plasmite.PlasmiteError, "batch budget"):
                        stream.next_batch(count, 4096, 0)
                    batch = stream.next_batch(count, len(large.json.encode("utf-8")), 0)
                    self.assertEqual([item.seq for item in batch], [large.seq])

    def test_cancel_after_native_pull_delivers_acquired_batch(self):
        self.pool.feed({"index": 1})
        self.pool.feed({"index": 2})
        cancel = threading.Event()
        next_batch = _views.backend.next_batch

        def cancel_after_pull(*args):
            result = next_batch(*args)
            cancel.set()
            return result

        with self.pool.fetch(cancel=cancel)._reader as stream:
            with patch.object(_views.backend, "next_batch", side_effect=cancel_after_pull):
                batch = stream.next_batch(2, 4096, 0)
            self.assertEqual([item.seq for item in batch], [1, 2])
            with self.assertRaises(StopIteration):
                stream.next_batch(2, 4096, 0)

    def test_tags_count_accepted_records(self):
        for i in range(12):
            self.pool.feed({"index": i}, tags=["yes\0tag"] if i % 3 == 1 else [])
        with self.pool.fetch(since=1, tags=["yes\0tag"])._reader as stream:
            result = stream.next_batch(16, 1024 * 1024)
            # A batch takes available companions; filtering does not change sequence policy.
            result.extend(list(stream))
            self.assertEqual([m.data["index"] for m in result], [1, 4, 7, 10])
            with self.assertRaises(StopIteration):
                stream.next_batch(16, 1024 * 1024, 0)

    def test_poll_scans_available_filtered_records(self):
        self.pool.feed({"index": 0}, [])
        accepted = self.pool.feed({"index": 1}, ["keep"])
        with self.pool.follow(since=1, tags=["keep"])._reader as stream:
            self.assertEqual(
                [item.seq for item in stream.next_batch(16, 4096, 0)], [accepted.seq]
            )
            self.assertEqual(stream.next_batch(16, 4096, 0), [])

    def test_wait_for_first_without_filling(self):
        with self.pool.follow(since=1)._reader as stream:
            writer = threading.Thread(
                target=lambda: (time.sleep(0.02), self.pool.feed({"x": 7}))
            )
            writer.start()
            try:
                # With no fill wait, this returns the one record without waiting for15 more.
                result = stream.next_batch(16, 1024 * 1024, 1)
                self.assertEqual([m.data["x"] for m in result], [7])
            finally:
                writer.join()

    def test_concurrent_writers_keep_per_record_order(self):
        failures = []
        handles = [self.client.open("streams") for _ in range(2)]

        def publish(writer, handle):
            try:
                for i in range(50):
                    handle.feed({"writer": writer, "index": i})
            except BaseException as error:
                failures.append(error)

        writers = [
            threading.Thread(target=publish, args=(i, handle))
            for i, handle in enumerate(handles)
        ]
        try:
            with self.pool.follow(since=1)._reader as stream:
                for writer in writers:
                    writer.start()
                messages = []
                while len(messages) < 100:
                    batch = stream.next_batch(4, 4096, wait=5)
                    self.assertTrue(batch, "writer made no progress")
                    messages.extend(batch)
                self.assertEqual(
                    [message.seq for message in messages], list(range(1, 101))
                )
                self.assertEqual(
                    {
                        (message.data["writer"], message.data["index"])
                        for message in messages
                    },
                    {(writer, i) for writer in range(2) for i in range(50)},
                )
        finally:
            for writer in writers:
                if writer.ident is not None:
                    writer.join(5)
            for handle in handles:
                handle.close()
        self.assertFalse(failures)
        self.assertTrue(all(not writer.is_alive() for writer in writers))

    def test_cancel_deadline_and_bounds(self):
        for key, value in [
            ("max_count", 0),
            ("max_bytes", 0),
            ("max_count", -1),
            ("max_bytes", 1 << 100),
        ]:
            with self.subTest(key=key, value=value), self.pool.follow(since="oldest")._reader as stream:
                args = {"max_count": 1, "max_bytes": 1000, key: value}
                with self.assertRaises(ValueError):
                    stream.next_batch(**args)
        with self.pool.follow(since="oldest")._reader as stream:
            self.assertEqual(stream.next_batch(4, 1000, wait=0), [])
        with self.pool.follow(since="oldest")._reader as stream:
            stream.cancel()
            with self.assertRaises(StopIteration):
                stream.next_batch(4, 1000)

    def test_cancel_blocked_read(self):
        with self.pool.follow(since=1)._reader as stream:
            outcome = []

            def wait():
                try:
                    stream.next_batch(16, 1024 * 1024)
                except StopIteration:
                    outcome.append("cancelled")

            reader = threading.Thread(target=wait)
            reader.start()
            time.sleep(0.02)
            stream.cancel()
            reader.join(2)
            self.assertFalse(reader.is_alive())
            self.assertEqual(outcome, ["cancelled"])

    def test_plain_reads_deliver_the_copied_prefix_before_a_gap(self):
        small = self.client.create_pool("overrun", 64 * 1024)
        try:
            for i in range(3):
                small.feed({"index": i})
            with small.follow(since=1)._reader as stream:
                retained = next(stream)
                self.assertEqual(retained.seq, 1)
                for i in range(100):
                    small.feed({"index": i, "text": "x" * 1000})
                self.assertEqual(retained.data["index"], 0)
                self.assertEqual(next(stream).seq, 2)
                self.assertEqual(next(stream).seq, 3)
                with self.assertRaises(plasmite.RetentionGapError) as raised:
                    next(stream)
                self.assertEqual(raised.exception.missing, 4)
                self.assertGreater(raised.exception.next_seq, 4)
        finally:
            small.close()

    def test_plain_read_reports_a_gap_when_overwrite_precedes_acquisition(self):
        small = self.client.create_pool("before-acquisition", 64 * 1024)
        try:
            small.feed({"index": 0})
            with small.follow(since=1)._reader as stream:
                for i in range(100):
                    small.feed({"index": i, "text": "x" * 1000})
                with self.assertRaises(plasmite.RetentionGapError) as raised:
                    next(stream)
                self.assertEqual(raised.exception.missing, 1)
                self.assertGreater(raised.exception.next_seq, 1)
        finally:
            small.close()

    def test_argument_close_before_handle_borrow(self):
        with self.pool.follow(since="oldest")._reader as stream:

            class Count(int):
                def __int__(self):
                    stream.close()
                    return 1

            with self.assertRaises(StopIteration):
                stream.next_batch(Count(1), 1000, 0)


if __name__ == "__main__":
    unittest.main()
