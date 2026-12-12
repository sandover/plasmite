import asyncio
import gc
import os
import socket
import subprocess
import sys
import threading
import unittest
import weakref
from contextlib import AsyncExitStack
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from plasmite import BusyError, Client, Message, NotFoundError, PermissionDeniedError, RetentionGapError, UsageError, aio


class AsyncReadDeadlineTests(unittest.IsolatedAsyncioTestCase):
    async def test_cancelled_udp_open_does_not_block_the_event_loop(self):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as silent:
            silent.bind(("127.0.0.1", 0))
            async with aio.UdpClient(f"udp://127.0.0.1:{silent.getsockname()[1]}") as client:
                async with client.open("events") as pool:
                    with self.assertRaises(asyncio.TimeoutError):
                        await asyncio.wait_for(pool.follow(), 0.01)


class NetworkResultTests(unittest.TestCase):
    def test_closing_stopped_loop_releases_queued_message(self):
        loop = asyncio.new_event_loop()
        token = None

        def start(result_token, _report, _out, _error):
            nonlocal token
            token = result_token
            return 0

        async def open_job():
            return aio._NetworkJob(start)

        try:
            job = loop.run_until_complete(open_job())
            with patch.object(aio._LIB, "pls_message_release") as release:
                aio._network_result(token, 1, 123, None)
                self.assertFalse(job.future.done())
                loop.close()
                release.assert_called_once_with(123)
        finally:
            loop.close()


class LocalAsyncTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        scope = AsyncExitStack()
        self.addAsyncCleanup(scope.aclose)
        directory = scope.enter_context(TemporaryDirectory())
        self.client = await scope.enter_async_context(aio.Client(directory))
        self.pool = await scope.enter_async_context(self.client.create_pool("events", 65536))

    async def test_batch_reads_preserve_items_after_cancelled_wait(self):
        receipts = await self.pool.feed_many([{"raw": b"\x00\xff"}, {"raw": b"\x01"}])
        self.assertEqual([receipt.seq for receipt in receipts], [1, 2])
        async with self.pool.fetch() as reader:
            pulled = asyncio.Event()
            release = threading.Event()
            loop = asyncio.get_running_loop()
            original = aio._poll

            def hold_batch(reader, count):
                result = original(reader, count)
                loop.call_soon_threadsafe(pulled.set)
                if not release.wait(3):
                    raise AssertionError("test never released the worker")
                return result

            with patch.object(aio, "_poll", hold_batch):
                task = asyncio.create_task(reader.get_many(max=2))
                try:
                    await asyncio.wait_for(pulled.wait(), 2)
                    task.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await task
                finally:
                    release.set()
            first = await reader.get()
            self.assertEqual(first.field("raw"), b"\x00\xff")
            batch = await reader.get_many(max=2)
            self.assertEqual([(message.seq, message.field("raw")) for message in batch], [(2, b"\x01")])
            self.assertEqual(await reader.get_many(max=2), [])

    async def test_follow_tags_and_fetch_freeze_their_positions_on_open(self):
        follow = await self.pool.follow(tags=["keep"])
        self.assertIsNone(await follow.get_many(max=2, timeout=0.01))
        await self.pool.feed({"index": 0}, tags=["keep"])
        async with follow:
            fetch = await self.pool.fetch(last=2)
            await self.pool.feed({"index": 1})
            async with fetch:
                sent = await self.pool.feed({"index": 2}, tags=["keep"], durability="flush")
                received = await asyncio.wait_for(anext(follow), 2)
                self.assertIsInstance(received, Message)
                self.assertEqual(received.seq, 1)
                self.assertEqual((await asyncio.wait_for(anext(follow), 2)).seq, sent.seq)
                self.assertEqual([message.seq async for message in fetch], [1])
        self.assertEqual([m.field("index") async for m in await self.pool.fetch(tags=["keep"])], [0, 2])

    async def test_blocked_opens_leave_workers_for_an_open_follower(self):
        async with self.client.create_pool("locked", 65536) as locked, await self.pool.follow() as follower:
            locked_native = await locked._get_pool()
            loop = asyncio.get_running_loop()
            started = asyncio.Queue()
            release = threading.Event()
            original = aio._open_reader

            def blocked_open(pool, *args):
                if pool is locked_native:
                    loop.call_soon_threadsafe(started.put_nowait, None)
                    if not release.wait(5):
                        raise AssertionError("test never released the opening worker")
                return original(pool, *args)

            readers = [locked.follow() for _ in range(aio._workers._max_workers)]
            with patch.object(aio, "_open_reader", blocked_open):
                opening = [asyncio.ensure_future(reader) for reader in readers]
                try:
                    for _ in readers:
                        await asyncio.wait_for(started.get(), 2)
                    sent = await self.pool.feed({"ready": True})
                    received = await asyncio.wait_for(follower.next(), 2)
                    self.assertEqual(received.seq, sent.seq)
                finally:
                    release.set()
                    opened = await asyncio.gather(*opening, return_exceptions=True)
                    await asyncio.gather(*(reader.aclose() for reader in opened if isinstance(reader, aio.Reader)))

    async def test_wait_expiry_concurrent_reads_and_close(self):
        async with self.pool.follow() as reader:
            self.assertIsNone(await reader.get(timeout=0))
            self.assertIsNone(await reader.get(timeout=0.01))
            pending = asyncio.create_task(reader.next())
            await asyncio.sleep(0)
            with self.assertRaises(BusyError):
                await anext(reader)
            first = await self.pool.feed({"index": 1})
            self.assertEqual((await asyncio.wait_for(pending, 2)).seq, first.seq)
            pending = asyncio.create_task(reader.next())
            await asyncio.sleep(0)
            await reader.aclose()
            with self.assertRaises(StopAsyncIteration):
                await asyncio.wait_for(pending, 2)

    async def test_cancelled_read_preserves_message_already_pulled(self):
        await self.pool.feed({"index": 1}, tags=["keep"])
        pulled = asyncio.Event()
        ready = threading.Event()
        loop = asyncio.get_running_loop()
        original = aio._poll

        def hold_result(reader, count):
            messages = original(reader, count)
            loop.call_soon_threadsafe(pulled.set)
            if not ready.wait(3):
                raise AssertionError("test never released the worker")
            return messages

        async with await self.pool.follow(since=1, tags=["keep"]) as reader:
            with patch.object(aio, "_poll", hold_result):
                task = asyncio.create_task(reader.next())
                try:
                    await asyncio.wait_for(pulled.wait(), 2)
                    task.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await task
                finally:
                    ready.set()
            self.assertEqual((await asyncio.wait_for(reader.next(), 2)).seq, 1)

    async def test_ready_replay_skips_worker_and_allows_other_tasks_to_run(self):
        await self.pool.feed_many([{"index": index} for index in range(128)])
        async with self.pool.fetch() as reader:
            seen = []
            at_turn = []
            asyncio.get_running_loop().call_soon(lambda: at_turn.append(len(seen)))
            with patch.object(aio, "_poll", side_effect=AssertionError("ready reads should stay inline")):
                async for message in reader:
                    seen.append(message.field("index"))
            self.assertEqual(seen, list(range(128)))
            self.assertTrue(0 < at_turn[0] < len(seen))

    async def test_large_feed_keeps_captured_input_when_deferred(self):
        native = await self.pool._get_pool()
        if not hasattr(native._backend, "try_append_receipt"):
            self.skipTest("typed inline feed needs the native extension")
        text = "a" * (24 * 1024)
        value = {"text": text}
        entered = asyncio.Event()
        release = threading.Event()
        loop = asyncio.get_running_loop()
        original = native._finish_fast_feed

        def wait_before_commit(pending):
            loop.call_soon_threadsafe(entered.set)
            if not release.wait(3):
                raise AssertionError("test never released the worker")
            return original(pending)

        with patch.object(native, "_finish_fast_feed", wait_before_commit):
            task = asyncio.create_task(self.pool.feed(value))
            try:
                await asyncio.wait_for(entered.wait(), 2)
                value["text"] = "changed"
            finally:
                release.set()
            receipt = await task
        async with self.pool.fetch(since=receipt.seq) as reader:
            self.assertEqual((await anext(reader)).field("text"), text)

    async def test_ready_text_feeds_allow_other_tasks_to_run(self):
        async with self.client.create_pool("text", 4 * 1024 * 1024) as pool:
            native = await pool._get_pool()
            if not hasattr(native._backend, "try_append_receipt"):
                self.skipTest("typed inline feed needs the native extension")
            value = {"text": "a" * (16 * 1024)}
            sequences = []
            at_turn = []
            asyncio.get_running_loop().call_soon(lambda: at_turn.append(len(sequences)))
            with patch.object(native, "_finish_fast_feed", side_effect=AssertionError("ready feed must stay inline")):
                for _ in range(96):
                    sequences.append((await pool.feed(value)).seq)
            self.assertEqual(sequences, list(range(1, 97)))
            self.assertTrue(0 < at_turn[0] < len(sequences))

    async def test_text_feed_defers_when_retiring_large_records(self):
        native = await self.pool._get_pool()
        if not hasattr(native._backend, "try_append_receipt"):
            self.skipTest("typed inline feed needs the native extension")
        value = {"text": "a" * (16 * 1024)}
        with patch.object(native, "_finish_fast_feed", wraps=native._finish_fast_feed) as worker:
            receipts = [await self.pool.feed(value) for _ in range(8)]
            self.assertGreater(worker.call_count, 0)
        self.assertEqual([receipt.seq for receipt in receipts], list(range(1, 9)))
        async with self.pool.fetch(since=receipts[-1].seq) as reader:
            self.assertEqual((await anext(reader)).data, value)

    async def test_retention_gap_survives_cancelled_wait(self):
        async with self.pool.follow() as reader:
            task = asyncio.create_task(reader.next())
            await asyncio.sleep(0)
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task
            for _ in range(100):
                await self.pool.feed({"fill": "x" * 2048})
            with self.assertRaises(RetentionGapError):
                await asyncio.wait_for(reader.next(), 2)

    @unittest.skipUnless(sys.implementation.name == "cpython", "reference counting test")
    async def test_break_releases_a_temporary_reader(self):
        await self.pool.feed({})
        opened, closed = [], threading.Event()
        original_open = aio._open_reader

        def tracked_open(*args):
            native = original_open(*args)
            original_close = native.close

            def tracked_close():
                original_close()
                closed.set()

            native.close = tracked_close
            return native

        async def follow():
            reader = await self.pool.follow(since=1)
            opened.append(weakref.ref(reader))
            return reader

        with patch.object(aio, "_open_reader", tracked_open):
            async for _ in await follow():
                break
        self.assertIsNone(opened[0]())
        self.assertTrue(await asyncio.to_thread(closed.wait, 2))

    async def test_many_quiet_followers_receive_the_same_write(self):
        readers = await asyncio.gather(*(self.pool.follow() for _ in range(100)))
        try:
            waits = [asyncio.create_task(reader.next()) for reader in readers]
            await asyncio.sleep(0.02)
            first = await self.pool.feed({"ready": True})
            results = await asyncio.wait_for(asyncio.gather(*waits), 4)
            self.assertEqual([result.seq for result in results], [first.seq] * len(readers))
        finally:
            await asyncio.gather(*(reader.aclose() for reader in readers))

    async def test_waiting_reader_reports_pool_deletion(self):
        async with self.pool.follow() as reader:
            pending = asyncio.create_task(reader.next())
            await asyncio.sleep(0)
            await self.client.delete_pool("events")
            with self.assertRaises(NotFoundError):
                await asyncio.wait_for(pending, 3)


class NetworkAsyncTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        root = Path(__file__).resolve().parents[3]
        binary = Path(os.environ.get("PLASMITE_BIN", root / "target" / "debug" / "plasmite"))
        if not binary.exists():
            self.skipTest("build the Plasmite CLI to exercise network transports")
        self.binary = str(binary)
        scope = AsyncExitStack()
        self.addAsyncCleanup(scope.aclose)
        directory = Path(scope.enter_context(TemporaryDirectory()))
        self.pool_dir = directory / "pools"
        self.pool_dir.mkdir()
        access = directory / "access"
        access.mkdir()
        scope.enter_context(patch.dict(os.environ, {
            "HOME": str(access), "APPDATA": str(access), "XDG_CONFIG_HOME": str(access / ".config"),
        }))
        self.client = await scope.enter_async_context(aio.Client(str(self.pool_dir)))
        self.local = await scope.enter_async_context(self.client.create_pool("events", 65536))
        ready = directory / "ready"
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as held:
            held.bind(("127.0.0.1", 0))
            self.udp = held.getsockname()[1]
        self.server = await asyncio.create_subprocess_exec(
            self.binary, "--dir", str(self.pool_dir), "serve", "--bind", "127.0.0.1:0",
            "--remote-bind", "127.0.0.1:0", f"--udp=127.0.0.1:{self.udp}", "--udp-follow",
            "--shared-address", "https://localhost:9743", "--ready-file", str(ready),
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        self.addAsyncCleanup(self.stop_server)

        async def ready_address():
            while not ready.exists() or not ready.read_text().strip():
                if self.server.returncode is not None:
                    self.fail((await self.server.stderr.read()).decode())
                await asyncio.sleep(0.02)
            return ready.read_text().strip()

        address = await asyncio.wait_for(ready_address(), 10)
        self.origin = "https://localhost:" + address.rsplit(":", 1)[-1]

    async def stop_server(self):
        if self.server.returncode is None:
            self.server.terminate()
        try:
            await asyncio.wait_for(self.server.communicate(), 5)
        except asyncio.TimeoutError:
            self.server.kill()
            await self.server.communicate()

    async def test_https_feed_follow_and_finite_fetch(self):
        import json

        invite = await asyncio.create_subprocess_exec(
            self.binary, "--dir", str(self.pool_dir), "access", "invite", "async-test",
            "--format", "json", stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        output, error = await invite.communicate()
        self.assertEqual(invite.returncode, 0, error.decode())
        key = json.loads(output)["access_key"]
        connect = await asyncio.create_subprocess_exec(
            self.binary, "access", "connect", self.origin, stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        _, error = await connect.communicate((key + "\n").encode())
        self.assertEqual(connect.returncode, 0, error.decode())

        async with self.client.open(self.origin + "/events", source="async:writer") as pool:
            with self.assertRaisesRegex(UsageError, r"9223372036854775809 at /data/n"):
                await pool.feed({"n": 2**63 + 1})
            async with await pool.follow(tags=["keep"]) as reader:
                self.assertIsNone(await reader.next(0.02))
                sent = await pool.feed({"value": b"binary"}, ["keep"], durability="flush")
                message = await reader.next(3)
                self.assertEqual((message.seq, message.time), (sent.seq, sent.time))
                self.assertEqual(message.data, {"value": b"binary"})
                self.assertEqual(message.sender, "async-test")
                self.assertEqual(message.meta["source"], "async:writer")
            self.assertEqual([m.seq async for m in await pool.fetch(last=1)], [sent.seq])
            unlabeled = await self.local.feed({"value": "forwarded"})
            async with self.local.fetch(since=unlabeled.seq) as reader:
                original = await reader.get()
            copied = await pool.feed(original)
            async with pool.fetch(since=copied.seq) as reader:
                self.assertNotIn("source", (await reader.get()).meta)
            forwarded = await pool.feed(message)
            async with pool.fetch(after=copied.seq) as reader:
                forwarded_message = await reader.get()
                self.assertEqual(forwarded_message.seq, forwarded.seq)
                self.assertEqual(forwarded_message.meta["source"], "async:writer")

            with self.assertRaisesRegex(UsageError, r"-9223372036854775809 at /data/value"):
                await pool.feed_many([{"value": "unpublished"}, {"value": -(2**63) - 1}])

            batch_values = [{"value": bytes([0, index])} for index in range(8)]
            receipts = await pool.feed_many(batch_values, ["batch"], durability="flush")
            self.assertEqual([r.seq for r in receipts], list(range(forwarded.seq + 1, forwarded.seq + 9)))
            async with pool.fetch(after=forwarded.seq, tags=["batch"]) as reader:
                messages = []
                while len(messages) < len(receipts):
                    batch = await reader.get_many(max=3, timeout=2)
                    self.assertTrue(batch)
                    self.assertLessEqual(len(batch), 3)
                    messages.extend(batch)
                self.assertEqual([(m.seq, m.time) for m in messages], [(r.seq, r.time) for r in receipts])
                self.assertEqual([m.data for m in messages], batch_values)
                self.assertTrue(all(m.sender == "async-test" for m in messages))
                self.assertTrue(all(m.meta["source"] == "async:writer" for m in messages))
                self.assertEqual(await reader.get_many(max=3), [])

            def feed_synchronously():
                with Client(str(self.pool_dir)) as client:
                    with client.open(self.origin + "/events", source="sync:writer") as writer:
                        return writer.feed({"value": b"native receipt"})

            sync_receipt = await asyncio.to_thread(feed_synchronously)
            async with self.local.fetch(since=sync_receipt.seq) as reader:
                synchronous = await reader.get()
                self.assertEqual((synchronous.seq, synchronous.time), (sync_receipt.seq, sync_receipt.time))
                self.assertEqual(synchronous.data, {"value": b"native receipt"})
                self.assertEqual(synchronous.source, "sync:writer")
                self.assertEqual(synchronous.sender, "async-test")

            # The TLS connection stays open while the server revokes this credential.
            keys = await asyncio.create_subprocess_exec(
                self.binary, "--dir", str(self.pool_dir), "access", "keys", "--format", "json",
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            output, error = await keys.communicate()
            self.assertEqual(keys.returncode, 0, error.decode())
            key_id = next(row["id"] for row in json.loads(output)["keys"] if row["name"] == "async-test")
            revoke = await asyncio.create_subprocess_exec(
                self.binary, "--dir", str(self.pool_dir), "access", "revoke", key_id,
                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
            )
            _, error = await revoke.communicate()
            self.assertEqual(revoke.returncode, 0, error.decode())
            with self.assertRaises(PermissionDeniedError):
                await pool.feed({"denied": True})
            self.assertEqual([m.seq async for m in await self.local.fetch(last=1)], [sync_receipt.seq])

    async def test_udp_feed_follow_and_finite_fetch(self):
        async with await aio.open(f"udp://127.0.0.1:{self.udp}/events", source="async:udp") as pool:
            async with pool.follow() as reader:
                self.assertIsNone(await reader.get(timeout=0.02))
                self.assertIsNone(await pool.feed({"n": 1, "blob": b"\xff"}))
                message = await reader.get(timeout=3)
                self.assertEqual(message.data, {"n": 1, "blob": b"\xff"})
                self.assertEqual(message.source, "async:udp")
                self.assertEqual([m.seq async for m in await pool.fetch(last=1)], [message.seq])
