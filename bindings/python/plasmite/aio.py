"""Asyncio access to Plasmite pools."""

from __future__ import annotations

import asyncio
import ctypes as c
import itertools
import json
import os
import sys
import weakref
from collections import deque
from concurrent.futures import Future, ThreadPoolExecutor
from datetime import timedelta
from functools import partial
from threading import Lock
from time import monotonic_ns
from typing import Awaitable, Callable, Generator, Iterable, Literal, ParamSpec, TypeVar

from . import (
    BusyError,
    Client as _SyncClient,
    DEFAULT_POOL_SIZE_BYTES,
    Durability,
    ErrorKind,
    FeedDurability,
    FeedFormat,
    FeedValue,
    Message,
    NotFoundError,
    Pool as _SyncPool,
    PoolInfo,
    ReadStart,
    Receipt,
    UdpClient as _SyncUdpClient,
    UdpPool as _SyncUdpPool,
    UsageError,
    _LIB,
    _NativeReceipt,
    _append_native,
    _durability_code,
    _feed_input,
    _read_start,
    _require_open,
    _Stream,
    _tag_array,
    _take_error,
    _wait_deadline,
    at,
    pls_error_t,
    pls_feed_options_t,
    pls_pool_t,
    pls_read_options_t,
    pls_reader_t,
    pls_udp_pool_t,
)
from ._views import ViewStream, backend


_worker_count = min(8, max(2, os.cpu_count() or 2))
_workers = ThreadPoolExecutor(max_workers=_worker_count, thread_name_prefix="plasmite")
_open_workers = ThreadPoolExecutor(max_workers=_worker_count, thread_name_prefix="plasmite-open")


_P = ParamSpec("_P")
_T = TypeVar("_T")


async def _work(call: Callable[_P, _T], *args: _P.args, **kwargs: _P.kwargs) -> _T:
    return await asyncio.get_running_loop().run_in_executor(
        _workers, partial(call, *args, **kwargs)
    )


class Client:
    """Open pools in a directory or by HTTPS URL."""

    def __init__(self, pool_dir: str | None = None) -> None:
        self._client = _SyncClient(pool_dir)

    def open(self, pool_ref: str, *, create: bool = False, source: str | None = None) -> Pool:
        return Pool(partial(self._client.open, pool_ref, create=create, source=source))

    def create_pool(
        self, pool_ref: str, size_bytes: int = DEFAULT_POOL_SIZE_BYTES, *,
        about: str | None = None, example: dict[str, object] | None = None,
    ) -> Pool:
        return Pool(partial(self._client.create_pool, pool_ref, size_bytes, about=about, example=example))

    async def list_pools(self) -> list[PoolInfo]:
        return await _work(self._client.list_pools)

    async def delete_pool(self, pool_ref: str) -> None:
        await _work(self._client.delete_pool, pool_ref)

    async def aclose(self) -> None:
        await _work(self._client.close)

    async def __aenter__(self) -> Client:
        self._client.__enter__()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()


class UdpClient:
    """Open pools on a UDP listener."""

    def __init__(self, endpoint: str) -> None:
        self._client = _SyncUdpClient(endpoint)

    def open(self, pool_name: str) -> Pool:
        return Pool(partial(self._client.open, pool_name))

    async def aclose(self) -> None:
        await _work(self._client.close)

    async def __aenter__(self) -> UdpClient:
        self._client.__enter__()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()


class Pool:
    def __init__(self, open_pool: Callable[[], _SyncPool | _SyncUdpPool]) -> None:
        self._open = open_pool
        self._native: _SyncPool | _SyncUdpPool | None = None
        self._opening: asyncio.Future[_SyncPool | _SyncUdpPool] | None = None
        self._closed = False
        self._remote = False
        self._inline_feeds = 0

    async def _get_pool(self) -> _SyncPool | _SyncUdpPool:
        if self._closed:
            raise UsageError(ErrorKind.USAGE, "pool is closed")
        if self._native is None:
            if self._opening is None:
                self._opening = asyncio.wrap_future(_open_workers.submit(self._open))
            native = await asyncio.shield(self._opening)
            if self._closed:
                raise UsageError(ErrorKind.USAGE, "pool is closed")
            self._native = native
            self._remote = isinstance(native, _SyncUdpPool) or _LIB.pls_internal_pool_is_remote(native._ptr)
        return self._native

    async def feed(
        self, value: FeedValue, tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
        *, format: FeedFormat | Literal["raw"] | None = None,
    ) -> Receipt | None:
        pool = await self._get_pool()
        if isinstance(pool, _SyncUdpPool):
            return pool.feed(value, tags, durability, format=format)
        if format == "raw":
            raise UsageError(ErrorKind.USAGE, "raw format requires a UDP pool")
        if self._remote:
            return await _feed_http(pool, value, tags, _durability_code(durability), format)
        policy = _durability_code(durability)
        if policy == Durability.FAST and type(value) is dict and format is None:
            if self._inline_feeds == 64:
                self._inline_feeds = 0
                await asyncio.sleep(0)
            tags = None if tags is None else list(tags)
            result = pool._try_fast_feed(value, tags)
            if isinstance(result, Receipt):
                self._inline_feeds += 1
                return result
            self._inline_feeds = 0
            if result is not None:
                return await _work(pool._finish_fast_feed, result)
            return await _work(pool.feed, value, tags, policy)
        # Own the caller's raw bytes before yielding. The worker handles
        # other feed forms and durability levels.
        self._inline_feeds = 0
        if format == "json":
            value = _feed_input(value, format, tags)
        return await _work(pool.feed, value, tags, policy, format=format)

    async def info(self) -> PoolInfo:
        pool = await self._get_pool()
        if isinstance(pool, _SyncUdpPool):
            raise UsageError(ErrorKind.USAGE, "UDP pools do not provide info")
        return await _work(pool.info)

    async def feed_many(
        self, values: Iterable[dict[str, object]], tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
    ) -> list[Receipt]:
        """Publish a batch together and return its receipts."""
        pool = await self._get_pool()
        if isinstance(pool, _SyncUdpPool):
            raise UsageError(ErrorKind.USAGE, "UDP does not support batched feed")
        return await _work(pool.feed_many, values, tags, durability)

    def follow(self, *, since: ReadStart | None = None, after: int | None = None,
               last: int | None = None, tags: Iterable[str] | None = None) -> _ReaderOpen:
        """Open a live reader when awaited or entered as a context manager."""
        return _ReaderOpen(partial(self._open_reader, True, since, after, last, tags))

    def fetch(self, *, since: ReadStart | None = None, after: int | None = None,
              last: int | None = None, tags: Iterable[str] | None = None) -> _ReaderOpen:
        """Open a finite reader at the pool's current history boundary."""
        return _ReaderOpen(partial(self._open_reader, False, since, after, last, tags))

    async def _open_reader(
        self, live: bool, since: ReadStart | None, after: int | None, last: int | None,
        tags: Iterable[str] | None,
    ) -> Reader:
        native = await self._get_pool()
        reader = Reader(self._remote)
        try:
            await reader._open(native, isinstance(native, _SyncUdpPool), live, since, after, last, tags)
        except BaseException:
            reader._state.close()
            raise
        return reader

    async def aclose(self) -> None:
        self._closed = True
        if self._opening is not None:
            native = await asyncio.shield(self._opening)
            await _work(native.close)

    async def _ready(self) -> Pool:
        await self._get_pool()
        return self

    def __await__(self) -> Generator[object, None, Pool]:
        return self._ready().__await__()

    async def __aenter__(self) -> Pool:
        return await self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()


class _ReaderOpen:
    def __init__(self, opener: Callable[[], Awaitable[Reader]]) -> None:
        self._open = opener
        self._reader: Reader | None = None

    async def _ready(self) -> Reader:
        if self._reader is None:
            self._reader = await self._open()
        return self._reader

    def __await__(self) -> Generator[object, None, Reader]:
        return self._ready().__await__()

    async def __aenter__(self) -> Reader:
        return await self

    async def __aexit__(self, *_: object) -> None:
        if self._reader is not None:
            await self._reader.aclose()


_WakeCallback = c.CFUNCTYPE(None, c.c_uint64, c.c_bool)
_next_token = itertools.count(1)
_listeners = {}


@_WakeCallback
def _wake_loop(token, removed):
    listener = _listeners.get(token)
    if listener is not None:
        listener.wake(removed)


class _LocalSignal:
    def __init__(self):
        self.loop = asyncio.get_running_loop()
        self.changed = asyncio.Event()
        self.token = next(_next_token)
        self.lock = Lock()
        self.scheduled = False
        self.removed = False
        _listeners[self.token] = self

    def prepare(self):
        self.changed.clear()
        with self.lock:
            self.scheduled = False

    def wake(self, removed):
        with self.lock:
            self.removed |= removed
            if self.scheduled:
                return
            self.scheduled = True
        try:
            self.loop.call_soon_threadsafe(self.changed.set)
        except RuntimeError:
            # The loop closed while a native write was in flight.
            pass

    def close(self):
        _listeners.pop(self.token, None)


def _open_reader(pool, live, since, after, last, tags, token):
    kind, value = _read_start(since, last, after)
    spans, keepalive = _tag_array([] if tags is None else tags)
    options = pls_read_options_t(c.sizeof(pls_read_options_t), kind, value, spans, len(keepalive))
    stream, error = c.POINTER(pls_reader_t)(), c.POINTER(pls_error_t)()
    with pool._lock:
        _require_open(pool._ptr, "pool")
        status = _LIB.pls_internal_local_async_read(
            pool._ptr, c.byref(options), live, _wake_loop, token, c.byref(stream), c.byref(error)
        )
    if status:
        raise _take_error(error)
    return ViewStream(_Stream(stream))


_LIB.pls_internal_pool_is_remote.argtypes = [c.POINTER(pls_pool_t)]
_LIB.pls_internal_pool_is_remote.restype = c.c_bool
_LIB.pls_internal_local_async_read.argtypes = [
    c.POINTER(pls_pool_t), c.POINTER(pls_read_options_t), c.c_bool, _WakeCallback, c.c_uint64,
    c.POINTER(c.POINTER(pls_reader_t)), c.POINTER(c.POINTER(pls_error_t)),
]
_LIB.pls_internal_local_async_read.restype = c.c_int


_NetReport = c.CFUNCTYPE(None, c.c_uint64, c.c_int, c.c_void_p, c.POINTER(pls_error_t))
_network_jobs = {}


class _NetworkResult:
    """Own a native result until asyncio delivers or discards its callback."""

    def __init__(self, status, value, error):
        self.status = status
        self.value = value
        self.error = error

    def take(self):
        status, value, error = self.status, self.value, self.error
        self.status = 0
        return status, value, error

    def __del__(self):
        if self.status == 4:
            _LIB.pls_internal_async_network_close(self.value)
        elif self.status == 5:
            _LIB.pls_internal_async_batch_free(self.value)
        elif self.status == 1:
            _LIB.pls_message_release(self.value)
        elif self.status < 0:
            _LIB.pls_error_free(self.error)


@_NetReport
def _network_result(token, status, value, error):
    if status == 6:
        native = c.cast(value, c.POINTER(_NativeReceipt)).contents
        value = Receipt(native.seq, native.time)
    result = _NetworkResult(status, value, error)
    job = _network_jobs.pop(token, None)
    if job is not None:
        try:
            job.loop.call_soon_threadsafe(job.complete, result)
        except RuntimeError:
            pass


class _NetworkReader:
    def __init__(self, address):
        self.address = address

    def close(self):
        if self.address is not None:
            _LIB.pls_internal_async_network_close(self.address)
            self.address = None

    def __del__(self):
        self.close()


class _NetworkJob:
    def __init__(self, call, *args):
        self.loop = asyncio.get_running_loop()
        self.future = self.loop.create_future()
        self.address = c.c_void_p()
        self.discard = False
        token = next(_next_token)
        _network_jobs[token] = self
        error = c.POINTER(pls_error_t)()
        try:
            status = call(*args, token, _network_result, c.byref(self.address), c.byref(error))
            if status:
                raise _take_error(error)
        except BaseException:
            _network_jobs.pop(token, None)
            raise

    def close(self):
        self.discard = True
        self._release()
        return self.future

    def _release(self):
        if self.address:
            _LIB.pls_internal_async_job_free(self.address)
            self.address = None

    def __del__(self):
        self._release()

    def complete(self, result):
        self._release()
        if self.discard:
            self.future.set_result(None)
            return
        status, value, error = result.take()
        if status < 0:
            self.future.set_exception(_take_error(error))
        elif status == 4:
            self.future.set_result(_NetworkReader(value))
        elif status == 1:
            try:
                message = Message(backend.adopt_owner(value))
            except Exception as exc:
                self.future.set_exception(exc)
            else:
                self.future.set_result(message)
        elif status == 6:
            self.future.set_result(value)
        elif status == 5:
            messages = []
            try:
                while owner := _LIB.pls_internal_async_batch_take(value, len(messages)):
                    messages.append(Message(backend.adopt_owner(owner)))
            except Exception as exc:
                self.future.set_exception(exc)
            else:
                self.future.set_result(messages)
            finally:
                _LIB.pls_internal_async_batch_free(value)
        else:
            self.future.set_result(_END)


_job_args = [
    c.c_uint64, _NetReport, c.POINTER(c.c_void_p), c.POINTER(c.POINTER(pls_error_t)),
]
_LIB.pls_internal_async_network_read.argtypes = [
    c.POINTER(pls_pool_t), c.POINTER(pls_udp_pool_t), c.POINTER(pls_read_options_t),
    c.c_bool, *_job_args,
]
_LIB.pls_internal_async_network_next.argtypes = [c.c_void_p, *_job_args]
_LIB.pls_internal_async_network_next_many.argtypes = [c.c_void_p, c.c_size_t, *_job_args]
_LIB.pls_internal_async_batch_take.argtypes = [c.c_void_p, c.c_size_t]
_LIB.pls_internal_async_batch_take.restype = c.c_void_p
_LIB.pls_internal_async_batch_free.argtypes = [c.c_void_p]
_LIB.pls_internal_async_batch_free.restype = None
_LIB.pls_internal_async_http_feed.argtypes = [
    c.POINTER(pls_pool_t), c.c_uint32, c.c_char_p, c.c_size_t, c.c_void_p,
    c.POINTER(pls_feed_options_t), *_job_args,
]
_LIB.pls_internal_async_network_close.argtypes = [c.c_void_p]
_LIB.pls_internal_async_network_close.restype = None
_LIB.pls_internal_async_job_free.argtypes = [c.c_void_p]
_LIB.pls_internal_async_job_free.restype = None
_LIB.pls_message_release.argtypes = [c.c_void_p]
_LIB.pls_message_release.restype = None


def _open_network(pool, udp, live, since, after, last, tags):
    kind, value = _read_start(since, last, after)
    spans, keepalive = _tag_array([] if tags is None else tags)
    options = pls_read_options_t(c.sizeof(pls_read_options_t), kind, value, spans, len(keepalive))
    with pool._lock:
        _require_open(pool._ptr, "pool")
        return _NetworkJob(
            _LIB.pls_internal_async_network_read,
            None if udp else pool._ptr, pool._ptr if udp else None, c.byref(options), live,
        )


async def _feed_http(pool, value, tags, durability, format):
    value = _feed_input(value, format, tags)
    view = None
    if isinstance(value, Message):
        view, tags, kind = value._view, None, 2
    elif format == "json":
        payload, kind = value, 1
    else:
        tags = None if tags is None else list(tags)
        try:
            view = _append_native(backend.append, None, value, tags, int(durability))
            kind, tags = 3, None
        except TypeError:
            # Match the synchronous feed for JSON-compatible subclasses.
            payload, kind = json.dumps(value).encode("utf-8"), 1
    if view is not None:
        payload, length, owner = None, 0, view._owner_address
    else:
        length, owner = len(payload), None
    spans, keepalive = _tag_array([] if tags is None else tags)
    options = pls_feed_options_t(c.sizeof(pls_feed_options_t), int(durability), spans, len(keepalive))
    with pool._lock:
        _require_open(pool._ptr, "pool")
        job = _NetworkJob(
            _LIB.pls_internal_async_http_feed,
            pool._ptr, kind, payload, length, owner, c.byref(options),
        )
    try:
        return await asyncio.shield(job.future)
    finally:
        job.close()


def _poll(reader, count):
    try:
        if count == 1:
            view = reader.next(0)
            return [] if view is None else [Message(view)]
        return [Message(view) for view in reader.next_batch(count, sys.maxsize, 0)]
    except StopIteration:
        return _END


_END = object()


class _ReaderState:
    def __init__(self):
        self.signal = None
        self.opening = None
        self.closing = None
        self.closed = False
        self.network_open = None
        self.network_next = None
        self.network_reader = None

    def close(self):
        if not self.closed:
            self.closed = True
            if self.signal is not None:
                self.signal.close()
            if self.network_open is not None:
                self.network_open.close()
                if self.network_reader is None and self.network_open.future.done():
                    try:
                        self.network_reader = self.network_open.future.result()
                    except Exception:
                        pass
            if self.network_next is not None:
                self.network_next.close()
            if self.network_reader is not None:
                self.network_reader.close()
            if self.opening is not None:
                self.closing = Future()
                self.opening.add_done_callback(self.schedule_release)
        return self.closing

    def schedule_release(self, opening):
        try:
            reader = opening.result()
        except Exception:
            self.closing.set_result(None)
            return
        try:
            _workers.submit(self.release, reader)
        except RuntimeError:
            # The executor can shut down before interpreter finalizers run.
            self.closing.set_result(None)

    def release(self, reader):
        try:
            reader.close()
        except Exception as error:
            self.closing.set_exception(error)
        else:
            self.closing.set_result(None)


class _WaitExpired(Exception):
    pass


async def _wait(future, deadline):
    if deadline is None:
        return await asyncio.shield(future)
    remaining = (deadline - monotonic_ns()) / 1e9
    if future.done():
        return future.result()
    if remaining > 0:
        done, _ = await asyncio.wait((future,), timeout=remaining)
        if done:
            return future.result()
    raise _WaitExpired


class Reader:
    """A reader with its starting position fixed before the caller receives it."""

    def __init__(self, remote: bool) -> None:
        self._remote = remote
        self._state = _ReaderState()
        self._reader = None
        self._pending = None
        self._buffer: deque[Message] = deque()
        self._reading = False
        self._inline_reads = 0
        self._finalize = weakref.finalize(self, self._state.close)

    async def _open(self, pool, udp, live, since, after, last, tags) -> None:
        state = self._state
        self._udp = udp
        if self._remote:
            state.network_open = _open_network(pool, udp, live, since, after, last, tags)
            state.network_reader = await asyncio.shield(state.network_open.future)
            self._reader = state.network_reader
        else:
            if live:
                state.signal = _LocalSignal()
            token = 0 if state.signal is None else state.signal.token
            state.opening = _open_workers.submit(_open_reader, pool, live, since, after, last, tags, token)
            self._reader = await asyncio.shield(asyncio.wrap_future(state.opening))

    async def get(self, *, timeout: float | timedelta | None = None) -> Message | None:
        """Return a message or None if the wait expires."""
        return await self.next(timeout)

    async def next(self, wait: float | timedelta | None = None) -> Message | None:
        messages = await self._read(1, wait)
        return messages[0] if messages else None

    async def get_many(self, *, max: int, timeout: float | timedelta | None = None) -> list[Message] | None:
        """Return up to max messages, None on timeout, or [] at the end."""
        if not isinstance(max, int):
            raise TypeError("batch bounds must be integers")
        if not 0 < max <= sys.maxsize:
            raise ValueError("batch bounds must be positive and fit address space")
        try:
            return await self._read(max, timeout) or None
        except StopAsyncIteration:
            return []

    async def _read(self, count, wait):
        if self._reading:
            raise BusyError(ErrorKind.BUSY, "a read is already in progress")
        self._reading = True
        try:
            return await self._next(_wait_deadline(wait), count)
        except _WaitExpired:
            return []
        finally:
            self._reading = False

    async def _next(self, deadline, count):
        state = self._state
        if state.closed:
            raise StopAsyncIteration
        reader = self._reader
        if self._buffer:
            return [self._buffer.popleft() for _ in range(min(count, len(self._buffer)))]
        if self._remote:
            result = await self._next_network(reader, deadline, count)
            messages = result if isinstance(result, list) else [result]
            self._buffer.extend(messages[count:])
            return messages[:count]
        # A run of immediately ready reads otherwise keeps asyncio from
        # stepping timers, I/O and other tasks.
        if self._inline_reads == 64:
            self._inline_reads = 0
            await asyncio.sleep(0)
        while not state.closed:
            if state.signal is not None and state.signal.removed:
                raise NotFoundError(ErrorKind.NOT_FOUND, "pool was removed or replaced")
            if self._pending is None:
                if count == 1:
                    try:
                        view = reader.try_next()
                    except StopIteration:
                        state.close()
                        break
                    if view is not None:
                        self._inline_reads += 1
                        return [Message(view)]
                self._inline_reads = 0
                if state.signal is not None:
                    state.signal.prepare()
                self._pending = asyncio.wrap_future(_workers.submit(_poll, reader, count))
            try:
                result = await _wait(self._pending, deadline)
            except (_WaitExpired, asyncio.CancelledError):
                raise
            except Exception:
                self._pending = None
                raise
            self._pending = None
            if state.closed:
                break
            if result is _END:
                state.close()
                break
            if result:
                self._buffer.extend(result[count:])
                return result[:count]
            if deadline is None:
                await state.signal.changed.wait()
            else:
                try:
                    await asyncio.wait_for(
                        state.signal.changed.wait(), max(0, (deadline - monotonic_ns()) / 1e9)
                    )
                except asyncio.TimeoutError:
                    return []
        raise StopAsyncIteration

    async def _next_network(self, reader, deadline, count):
        state = self._state
        if state.closed:
            raise StopAsyncIteration
        if state.network_next is None:
            if count == 1 or self._udp:
                state.network_next = _NetworkJob(_LIB.pls_internal_async_network_next, reader.address)
            else:
                state.network_next = _NetworkJob(
                    _LIB.pls_internal_async_network_next_many, reader.address, count,
                )
        job = state.network_next
        try:
            result = await _wait(job.future, deadline)
        except (_WaitExpired, asyncio.CancelledError):
            raise
        except Exception:
            state.network_next = None
            raise
        state.network_next = None
        if state.closed:
            raise StopAsyncIteration
        if result is _END:
            state.close()
            raise StopAsyncIteration
        return result

    def __aiter__(self) -> Reader:
        return self

    async def __anext__(self) -> Message:
        message = await self.next()
        assert message is not None
        return message

    async def __aenter__(self) -> Reader:
        if self._state.closed:
            raise UsageError(ErrorKind.USAGE, "reader is closed")
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.aclose()

    async def aclose(self) -> None:
        state = self._state
        self._buffer.clear()
        closing = state.close()
        if state.signal is not None:
            state.signal.changed.set()
        if closing is not None:
            await asyncio.shield(asyncio.wrap_future(closing))
        for job in (state.network_open, state.network_next):
            if job is not None and not job.future.done():
                await asyncio.shield(job.future)


def open(pool_ref: str, *, create: bool = False, source: str | None = None) -> Pool:
    return Client().open(pool_ref, create=create, source=source)


def create_pool(
    pool_ref: str, size_bytes: int = DEFAULT_POOL_SIZE_BYTES, *,
    about: str | None = None, example: dict[str, object] | None = None,
) -> Pool:
    return Client().create_pool(pool_ref, size_bytes, about=about, example=example)


async def list_pools() -> list[PoolInfo]:
    async with Client() as client:
        return await client.list_pools()


async def delete_pool(pool_ref: str) -> None:
    async with Client() as client:
        await client.delete_pool(pool_ref)


__all__ = [
    "Client", "UdpClient", "Pool", "Reader", "open", "create_pool", "list_pools",
    "delete_pool", "at",
]
