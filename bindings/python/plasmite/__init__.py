"""Read, write and manage Plasmite pools from Python."""

from __future__ import annotations

from dataclasses import dataclass
from ctypes import (
    CDLL,
    POINTER,
    Structure,
    byref,
    c_bool,
    c_char_p,
    c_int,
    c_size_t,
    c_uint32,
    c_uint64,
    c_uint8,
    c_void_p,
    cast,
    sizeof,
    string_at,
)
from datetime import datetime, timedelta, timezone
from enum import IntEnum
from functools import wraps
from threading import Event, Lock, RLock
import json
from json import loads as _load_json
import os
import re
import sys
from pathlib import Path
from typing import Callable, Generator, Iterable, Literal, ParamSpec, TypeVar, TypedDict, cast as type_cast
from urllib.parse import unquote, urlsplit


class ErrorKind(IntEnum):
    INTERNAL = 1
    USAGE = 2
    NOT_FOUND = 3
    ALREADY_EXISTS = 4
    BUSY = 5
    PERMISSION = 6
    CORRUPT = 7
    IO = 8
    RETENTION_GAP = 9


class Durability(IntEnum):
    FAST = 0
    FLUSH = 1


class PlasmiteError(RuntimeError):
    def __init__(
        self,
        kind: ErrorKind,
        message: str,
        path: str | None = None,
        seq: int | None = None,
        offset: int | None = None,
    ) -> None:
        super().__init__(message)
        self.kind = kind
        self.path = path
        self.seq = seq
        self.offset = offset


class NotFoundError(PlasmiteError, LookupError):
    pass


class AlreadyExistsError(PlasmiteError):
    pass


class BusyError(PlasmiteError):
    pass


class PermissionDeniedError(PlasmiteError):
    pass


class CorruptError(PlasmiteError):
    pass


class IoError(PlasmiteError):
    pass


class UsageError(PlasmiteError, ValueError):
    pass


class InternalError(PlasmiteError):
    pass


class RetentionGapError(PlasmiteError):
    def __init__(self, *args, missing: int | None = None, next_seq: int | None = None):
        super().__init__(*args)
        self.missing = missing
        self.next_seq = next_seq


class _OptionalMessageMeta(TypedDict, total=False):
    sender: str
    source: str


class MessageMeta(_OptionalMessageMeta):
    tags: list[str]


class PoolBounds(TypedDict, total=False):
    oldest: int
    newest: int


class _OptionalPoolInfo(TypedDict, total=False):
    name: str
    metrics: dict[str, object]
    about: str
    example: dict[str, object]
    warning: str


class PoolInfo(_OptionalPoolInfo):
    path: str
    file_size: int
    index_offset: int
    index_capacity: int
    index_size_bytes: int
    ring_offset: int
    ring_size: int
    bounds: PoolBounds


@dataclass(frozen=True)
class Receipt:
    """A committed sequence and its time in Unix nanoseconds."""

    seq: int
    time: int


class Message:
    """One stored message. Its bytes outlive the pool and reader that returned it."""

    __slots__ = ("_view", "_data")

    def __init__(self, view) -> None:
        self._view = view
        self._data = None

    @property
    def seq(self) -> int:
        return self._view.seq

    @property
    def time(self) -> int:
        """The time the pool stored this message, in Unix nanoseconds."""
        return self._view.time

    @property
    def tags(self) -> list[str]:
        return list(self._view.tags)

    @property
    def sender(self) -> str | None:
        return self._view.meta.get("sender")

    @property
    def source(self) -> str | None:
        return self._view.meta.get("source")

    @property
    def meta(self) -> MessageMeta:
        result: MessageMeta = {"tags": self.tags}
        if (sender := self.sender) is not None:
            result["sender"] = sender
        if (source := self.source) is not None:
            result["source"] = source
        return result

    @property
    def datetime(self) -> datetime:
        """UTC time rounded down to the nearest microsecond."""
        return datetime(1970, 1, 1, tzinfo=timezone.utc) + timedelta(microseconds=self.time // 1000)

    @property
    def json(self) -> str:
        return type_cast(str, self._view._json())

    def __str__(self) -> str:
        return self.json

    def _snapshot(self) -> memoryview:
        native_export = getattr(self._view, "_snapshot", None)
        return native_export() if native_export else memoryview(self._view)

    @property
    def data(self) -> dict[str, object]:
        """Decode the application's object on first access."""
        if self._data is None:
            self._data = self._view._data_native(_load_json)
        return self._data

    def field(self, name: str, default=None):
        """Read one data field without decoding the rest of the object."""
        if self._data is not None:
            return self._data.get(name, default)
        try:
            value = self._view.data[name]
        except KeyError:
            return default
        if value is None or type(value) in (bool, int, float, str):
            return value
        from ._views import to_native

        return to_native(value)

    def __repr__(self) -> str:
        return f"<plasmite.Message seq={self.seq}>"


class pls_client_t(Structure):
    pass


class pls_pool_t(Structure):
    pass


class pls_reader_t(Structure):
    pass


class pls_udp_client_t(Structure):
    pass


class pls_udp_pool_t(Structure):
    pass


class pls_udp_follow_t(Structure):
    pass


class pls_buf_t(Structure):
    _fields_ = [
        ("data", c_void_p),
        ("len", c_size_t),
    ]


class pls_udp_event_t(Structure):
    _fields_ = [
        ("kind", c_uint32),
        ("reason", c_uint32),
        ("seq", c_uint64),
        ("time", c_uint64),
        ("first", c_uint64),
        ("last", c_uint64),
        ("start_seq", c_uint64),
        ("next_seq", c_uint64),
        ("end_seq", c_uint64),
        ("has_end", c_uint8),
        ("terminal", c_uint8),
        ("reserved", c_uint8),
        ("payload", pls_buf_t),
    ]


class pls_error_t(Structure):
    _fields_ = [
        ("kind", c_int),
        ("message", c_char_p),
        ("path", c_char_p),
        ("seq", c_uint64),
        ("offset", c_uint64),
        ("has_seq", c_uint8),
        ("has_offset", c_uint8),
        ("missing", c_uint64),
        ("next_seq", c_uint64),
    ]


class pls_text_t(Structure):
    _fields_ = [("data", c_char_p), ("len", c_size_t)]


class pls_open_options_t(Structure):
    _fields_ = [
        ("struct_size", c_uint32),
        ("create", c_uint32),
        ("source", c_char_p),
    ]


class pls_read_options_t(Structure):
    _fields_ = [
        ("struct_size", c_uint32),
        ("start_kind", c_uint32),
        ("start_value", c_uint64),
        ("tags", POINTER(pls_text_t)),
        ("tags_len", c_size_t),
    ]


class pls_feed_options_t(Structure):
    _fields_ = [
        ("struct_size", c_uint32),
        ("durability", c_uint32),
        ("tags", POINTER(pls_text_t)),
        ("tags_len", c_size_t),
    ]



class _NativeReceipt(Structure):
    _fields_ = [("seq", c_uint64), ("time", c_uint64)]


def _load_lib() -> CDLL:
    if sys.platform == "win32":
        versioned = "plasmite2.dll"
    elif sys.platform == "darwin":
        versioned = "libplasmite.2.dylib"
    else:
        versioned = "libplasmite.so.2"
    candidate = Path(__file__).resolve().parent / "_native" / versioned
    if candidate.is_file():
        return _check_abi(CDLL(str(candidate)))
    return _check_abi(CDLL(versioned))


def _check_abi(lib: CDLL) -> CDLL:
    try:
        major = lib.pls_abi_major
    except AttributeError as exc:
        raise ImportError("Plasmite requires ABI major 2; library does not report its ABI") from exc
    major.argtypes = []
    major.restype = c_uint32
    actual = major()
    if actual != 2:
        raise ImportError(f"Plasmite requires ABI major 2; found {actual}")
    return lib


_LIB = _load_lib()
_LIB.pls_internal_pool_feed_many_builders.argtypes = [
    POINTER(pls_pool_t), POINTER(c_void_p), c_size_t, POINTER(pls_feed_options_t),
    POINTER(_NativeReceipt), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_internal_pool_feed_many_builders.restype = c_int


DEFAULT_POOL_SIZE_BYTES = 4 * 1024 * 1024
_UINT64_MAX = (1 << 64) - 1


def default_pool_dir() -> str:
    if os.name == "nt":
        home = os.environ.get("USERPROFILE", "")
        if not os.path.isabs(home):
            import ctypes
            import uuid
            profile_id = ctypes.create_string_buffer(uuid.UUID("5e6c858f-0e22-4760-9afe-ea3317b67173").bytes_le)
            directory = ctypes.c_void_p()
            shell = ctypes.WinDLL("shell32")
            shell.SHGetKnownFolderPath.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
            shell.SHGetKnownFolderPath.restype = ctypes.c_long
            status = shell.SHGetKnownFolderPath(profile_id, 0, None, ctypes.byref(directory))
            home = ""
            if status >= 0 and directory.value:
                try:
                    home = ctypes.wstring_at(directory)
                finally:
                    ole = ctypes.WinDLL("ole32")
                    ole.CoTaskMemFree.argtypes = [ctypes.c_void_p]
                    ole.CoTaskMemFree(directory)
    else:
        home = os.environ.get("HOME", "")
        if not os.path.isabs(home):
            import pwd
            try:
                home = pwd.getpwuid(os.getuid()).pw_dir
            except (KeyError, OSError):
                home = ""
    if not home or not os.path.isabs(home):
        raise ValueError("cannot determine the user home directory; supply an explicit pool directory")
    return os.path.join(home, ".plasmite", "pools")


try:
    DEFAULT_POOL_DIR = default_pool_dir()
except ValueError:
    DEFAULT_POOL_DIR = None

_LIB.pls_client_new.argtypes = [c_char_p, POINTER(POINTER(pls_client_t)), POINTER(POINTER(pls_error_t))]
_LIB.pls_client_new.restype = c_int
_LIB.pls_client_free.argtypes = [POINTER(pls_client_t)]
_LIB.pls_client_free.restype = None

_LIB.pls_pool_create.argtypes = [
    POINTER(pls_client_t),
    c_char_p,
    c_uint64,
    POINTER(POINTER(pls_pool_t)),
    POINTER(POINTER(pls_error_t)),
]
_LIB.pls_pool_create.restype = c_int
_LIB.pls_pool_create_described.argtypes = [
    POINTER(pls_client_t), c_char_p, c_uint64, c_char_p, c_size_t,
    POINTER(POINTER(pls_pool_t)), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_pool_create_described.restype = c_int
_LIB.pls_pool_set_description.argtypes = [
    POINTER(pls_pool_t), c_char_p, c_size_t, POINTER(POINTER(pls_error_t)),
]
_LIB.pls_pool_set_description.restype = c_int
_LIB.pls_pool_open.argtypes = [
    POINTER(pls_client_t), c_char_p, POINTER(pls_open_options_t),
    POINTER(POINTER(pls_pool_t)), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_pool_open.restype = c_int
_LIB.pls_pool_feed_json.argtypes = [
    POINTER(pls_pool_t), c_char_p, c_size_t, POINTER(pls_feed_options_t),
    POINTER(_NativeReceipt), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_pool_feed_json.restype = c_int
for _open_reader in (
    _LIB.pls_pool_follow, _LIB.pls_pool_fetch,
):
    _open_reader.argtypes = [
        POINTER(pls_pool_t), POINTER(pls_read_options_t),
        POINTER(POINTER(pls_reader_t)), POINTER(POINTER(pls_error_t)),
    ]
    _open_reader.restype = c_int

_LIB.pls_internal_pool_info_json.argtypes = [POINTER(pls_pool_t), POINTER(pls_buf_t), POINTER(POINTER(pls_error_t))]
_LIB.pls_internal_pool_info_json.restype = c_int
_LIB.pls_internal_pool_is_remote.argtypes = [POINTER(pls_pool_t)]
_LIB.pls_internal_pool_is_remote.restype = c_bool
_LIB.pls_internal_pool_list_json.argtypes = [POINTER(pls_client_t), POINTER(pls_buf_t), POINTER(POINTER(pls_error_t))]
_LIB.pls_internal_pool_list_json.restype = c_int
_LIB.pls_pool_delete.argtypes = [POINTER(pls_client_t), c_char_p, POINTER(POINTER(pls_error_t))]
_LIB.pls_pool_delete.restype = c_int

_LIB.pls_pool_free.argtypes = [POINTER(pls_pool_t)]
_LIB.pls_pool_free.restype = None


_LIB.pls_reader_cancel.argtypes = [POINTER(pls_reader_t)]
_LIB.pls_reader_cancel.restype = None
_LIB.pls_reader_free.argtypes = [POINTER(pls_reader_t)]
_LIB.pls_reader_free.restype = None

_LIB.pls_buf_free.argtypes = [POINTER(pls_buf_t)]
_LIB.pls_buf_free.restype = None

_LIB.pls_error_free.argtypes = [POINTER(pls_error_t)]
_LIB.pls_error_free.restype = None

_LIB.pls_udp_client_new.argtypes = [
    c_char_p,
    POINTER(POINTER(pls_udp_client_t)),
    POINTER(POINTER(pls_error_t)),
]
_LIB.pls_udp_client_new.restype = c_int
_LIB.pls_udp_client_free.argtypes = [POINTER(pls_udp_client_t)]
_LIB.pls_udp_client_free.restype = None
_LIB.pls_internal_udp_client_open_pool.argtypes = [
    POINTER(pls_udp_client_t),
    c_char_p,
    c_char_p,
    POINTER(POINTER(pls_udp_pool_t)),
    POINTER(POINTER(pls_error_t)),
]
_LIB.pls_internal_udp_client_open_pool.restype = c_int
_LIB.pls_udp_pool_free.argtypes = [POINTER(pls_udp_pool_t)]
_LIB.pls_udp_pool_free.restype = None
_LIB.pls_udp_pool_follow.argtypes = _LIB.pls_udp_pool_fetch.argtypes = [
    POINTER(pls_udp_pool_t), POINTER(pls_read_options_t),
    POINTER(POINTER(pls_udp_follow_t)), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_udp_pool_follow.restype = _LIB.pls_udp_pool_fetch.restype = c_int
_LIB.pls_internal_udp_pool_feed_device.argtypes = [
    POINTER(pls_udp_pool_t), c_char_p, c_size_t, POINTER(POINTER(pls_error_t)),
]
_LIB.pls_internal_udp_pool_feed_device.restype = c_int
_LIB.pls_udp_pool_feed_json.argtypes = [
    POINTER(pls_udp_pool_t), c_char_p, c_size_t, POINTER(pls_feed_options_t), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_udp_pool_feed_json.restype = c_int
_LIB.pls_internal_udp_pool_feed_view.argtypes = [
    POINTER(pls_udp_pool_t), c_void_p, c_bool, POINTER(POINTER(pls_error_t)),
]
_LIB.pls_internal_udp_pool_feed_view.restype = c_int
_LIB.pls_udp_follow_next_view.argtypes = [
    POINTER(pls_udp_follow_t), c_uint64, POINTER(pls_udp_event_t),
    POINTER(c_void_p), POINTER(POINTER(pls_error_t)),
]
_LIB.pls_udp_follow_next_view.restype = c_int
_LIB.pls_udp_follow_cancel.argtypes = [POINTER(pls_udp_follow_t)]
_LIB.pls_udp_follow_cancel.restype = None
_LIB.pls_udp_follow_free.argtypes = [POINTER(pls_udp_follow_t)]
_LIB.pls_udp_follow_free.restype = None
_LIB.pls_udp_event_free.argtypes = [POINTER(pls_udp_event_t)]
_LIB.pls_udp_event_free.restype = None
_ERROR_KIND_TO_CLASS: dict[ErrorKind, type[PlasmiteError]] = {
    ErrorKind.INTERNAL: InternalError,
    ErrorKind.USAGE: UsageError,
    ErrorKind.NOT_FOUND: NotFoundError,
    ErrorKind.ALREADY_EXISTS: AlreadyExistsError,
    ErrorKind.BUSY: BusyError,
    ErrorKind.PERMISSION: PermissionDeniedError,
    ErrorKind.CORRUPT: CorruptError,
    ErrorKind.IO: IoError,
    ErrorKind.RETENTION_GAP: RetentionGapError,
}


def _take_error(err_ptr: POINTER(pls_error_t) | None) -> PlasmiteError:
    if not err_ptr:
        return PlasmiteError(ErrorKind.INTERNAL, "plasmite: unknown error")
    err = err_ptr.contents
    raw_kind = int(err.kind)
    message = err.message.decode("utf-8") if err.message else ""
    path = err.path.decode("utf-8") if err.path else None
    seq = int(err.seq) if err.has_seq else None
    offset = int(err.offset) if err.has_offset else None
    missing = int(err.missing) or None
    next_seq = int(err.next_seq) or None
    _LIB.pls_error_free(err_ptr)
    try:
        kind = ErrorKind(raw_kind)
    except ValueError:
        kind = ErrorKind.INTERNAL
    if not message:
        message = _default_error_message(kind)
    if kind == ErrorKind.RETENTION_GAP:
        return RetentionGapError(kind, message, path, seq, offset, missing=missing, next_seq=next_seq)
    error_cls = _ERROR_KIND_TO_CLASS.get(kind, PlasmiteError)
    return error_cls(kind, message, path, seq, offset)


def _default_error_message(kind: ErrorKind) -> str:
    mapping = {
        ErrorKind.INTERNAL: "internal error",
        ErrorKind.USAGE: "usage error",
        ErrorKind.NOT_FOUND: "not found",
        ErrorKind.ALREADY_EXISTS: "already exists",
        ErrorKind.BUSY: "busy",
        ErrorKind.PERMISSION: "permission denied",
        ErrorKind.CORRUPT: "corrupt",
        ErrorKind.IO: "io error",
        ErrorKind.RETENTION_GAP: "retention gap",
    }
    return mapping.get(kind, "error")


def _buf_to_bytes(buf: pls_buf_t) -> bytes:
    if not buf.data or buf.len == 0:
        _LIB.pls_buf_free(byref(buf))
        return b""
    out = string_at(buf.data, buf.len)
    _LIB.pls_buf_free(byref(buf))
    return out


def _pool_info(inspect, handle):
    buf = pls_buf_t()
    error = POINTER(pls_error_t)()
    if inspect(handle, byref(buf), byref(error)) != 0:
        raise _take_error(error)
    return json.loads(_buf_to_bytes(buf))


def _tag_array(values: Iterable[str]):
    encoded = [_ensure_bytes(value.encode("utf-8"), "tag") for value in values]
    if not encoded:
        return POINTER(pls_text_t)(), encoded
    array = (pls_text_t * len(encoded))(*(pls_text_t(value, len(value)) for value in encoded))
    return array, encoded


def _closed_error(target: str) -> PlasmiteError:
    return UsageError(ErrorKind.USAGE, f"plasmite: {target} is closed")


def _require_open(ptr: object, target: str) -> None:
    if not ptr:
        raise _closed_error(target)


_P = ParamSpec("_P")
_T = TypeVar("_T")


def _serialized_handle(method: Callable[_P, _T]) -> Callable[_P, _T]:
    """Keep handle checks, native calls, and owned-result cleanup together."""
    @wraps(method)
    def locked(self, *args, **kwargs):
        with self._lock:
            return method(self, *args, **kwargs)

    return type_cast(Callable[_P, _T], locked)


def _ensure_bytes(payload: bytes | bytearray | memoryview, name: str) -> bytes:
    if isinstance(payload, bytes):
        return payload if type(payload) is bytes else bytes.__getitem__(payload, slice(None))
    if isinstance(payload, (bytearray, memoryview)):
        encoded = bytes(payload)
        return encoded if type(encoded) is bytes else bytes.__getitem__(encoded, slice(None))
    raise TypeError(f"{name} must be bytes-like")


def _feed_input(value, format, tags):
    if format not in (None, "json"):
        raise UsageError(ErrorKind.USAGE, "feed accepts JSON input")
    if isinstance(value, (bytes, bytearray, memoryview)):
        if format is None:
            raise TypeError("encoded input requires format='json'")
        return _ensure_bytes(value, "payload")
    if format is not None:
        raise TypeError("format requires a bytes-like value")
    if isinstance(value, Message):
        if tags is not None:
            raise UsageError(ErrorKind.USAGE, "cannot supply tags when forwarding a message")
    elif not isinstance(value, dict):
        raise UsageError(ErrorKind.USAGE, "feed data must be an object")
    return value


def _description_json(about, example) -> bytes:
    if about is not None and not isinstance(about, str):
        raise TypeError("about must be a string")
    if example is not None and not isinstance(example, dict):
        raise TypeError("example must be a JSON object")
    fields = {key: value for key, value in (("about", about), ("example", example)) if value is not None}
    return json.dumps(fields, ensure_ascii=False, allow_nan=False).encode("utf-8")


def _encode_c_string(value: str, name: str) -> bytes:
    encoded = _ensure_bytes(value.encode("utf-8"), name)
    if b"\0" in encoded:
        raise UsageError(ErrorKind.USAGE, f"{name} must not contain NUL")
    return encoded


def _ensure_non_negative_int(value: int, name: str) -> int:
    if not isinstance(value, int):
        raise TypeError(f"{name} must be an int")
    if value < 0:
        raise UsageError(ErrorKind.USAGE, f"{name} must be >= 0")
    if value > _UINT64_MAX:
        raise UsageError(ErrorKind.USAGE, f"{name} must fit an unsigned 64-bit integer")
    return value


@dataclass(frozen=True)
class _Instant:
    nanoseconds: int


def at(nanoseconds: int) -> _Instant:
    """Select a Unix nanosecond instant instead of a sequence."""
    return _Instant(_ensure_non_negative_int(nanoseconds, "time"))


_DURATION_UNITS = dict(ns=1, us=1000, ms=1000000, s=10**9, m=60*10**9,
                       h=3600*10**9, d=86400*10**9)


def _timedelta_ns(value: timedelta) -> int:
    return ((value.days * 86400 + value.seconds) * 10**6 + value.microseconds) * 1000


def _wait_deadline(wait):
    if wait is None:
        return None

    from math import isfinite
    from time import monotonic_ns

    if isinstance(wait, timedelta):
        nanos = _timedelta_ns(wait)
    elif type(wait) is int or type(wait) is float and isfinite(wait * 10**9):
        nanos = int(wait * 10**9)
    else:
        raise UsageError(ErrorKind.USAGE, "wait must be a duration in seconds or a timedelta")
    if nanos < 0:
        raise UsageError(ErrorKind.USAGE, "wait must be non-negative")
    return monotonic_ns() + nanos


def _wait_ms(deadline, cancel):
    limit = 50 if cancel is not None else _UINT64_MAX
    if deadline is None:
        return limit

    from time import monotonic_ns

    return min(limit, max(0, (deadline - monotonic_ns() + 999_999) // 1_000_000))


def _parse_time_ns(text: str) -> int:
    pattern = r"(\d{4}-\d{2}-\d{2}[Tt]\d{2}:\d{2}:\d{2})(?:\.(\d+))?([Zz]|[+-]\d{2}:\d{2})"
    parsed = re.fullmatch(pattern, text.strip(), re.ASCII)
    if parsed is None:
        raise ValueError("expected an RFC 3339 timestamp")
    seconds, fraction, zone = parsed.groups()
    whole = datetime.fromisoformat(seconds + ("+00:00" if zone.upper() == "Z" else zone))
    epoch = datetime(1970, 1, 1, tzinfo=timezone.utc)
    return _timedelta_ns(whole - epoch) + int((fraction or "")[:9].ljust(9, "0"))


ReadStart = int | str | datetime | timedelta | _Instant
FeedValue = dict[str, object] | Message | bytes | bytearray | memoryview
FeedDurability = Durability | Literal["fast", "flush"]
FeedFormat = Literal["json"]


def _durability_code(durability: FeedDurability) -> int:
    if durability == "fast":
        return Durability.FAST
    if durability == "flush":
        return Durability.FLUSH
    try:
        return int(durability)
    except (TypeError, ValueError) as exc:
        raise UsageError(ErrorKind.USAGE, "durability must be 'fast' or 'flush'") from exc


def _read_start(since: ReadStart | None, last: int | None, after: int | None = None) -> tuple[int, int]:
    try:
        if sum(value is not None for value in (since, last, after)) > 1:
            raise ValueError("since, after and last are mutually exclusive")
        if after is not None:
            return 6, _ensure_non_negative_int(after, "after")
        if last is not None:
            return 5, _ensure_non_negative_int(last, "last")
        if since is None:
            return 0, 0
        if isinstance(since, _Instant):
            return 3, since.nanoseconds
        if isinstance(since, datetime):
            if since.utcoffset() is None:
                raise ValueError("since datetime requires a timezone")
            nanos = _timedelta_ns(since - datetime(1970, 1, 1, tzinfo=timezone.utc))
            return 3, max(0, min(_UINT64_MAX, nanos))
        if isinstance(since, timedelta):
            return 4, _ensure_non_negative_int(_timedelta_ns(since), "since")
        if isinstance(since, int):
            return 2, _ensure_non_negative_int(since, "since")
        if isinstance(since, str):
            if since == "oldest":
                return 1, 0
            if duration := re.fullmatch(r"([0-9]+)(ns|us|ms|s|m|h|d)", since.strip(), re.I):
                value = int(duration[1]) * _DURATION_UNITS[duration[2].lower()]
                return 4, min(_UINT64_MAX, value)
            return 3, max(0, min(_UINT64_MAX, _parse_time_ns(since)))
        raise ValueError("since must be oldest, a sequence, an instant or a duration")
    except ValueError as exc:
        raise UsageError(ErrorKind.USAGE, str(exc)) from exc


class Client:
    def __init__(self, pool_dir: str | None = None) -> None:
        self._lock = RLock()
        self._ptr = None
        if pool_dir is None:
            pool_dir = default_pool_dir()
        if not pool_dir:
            raise UsageError(ErrorKind.USAGE, "pool_dir is required")
        out_client = POINTER(pls_client_t)()
        out_err = POINTER(pls_error_t)()
        rc = _LIB.pls_client_new(_encode_c_string(pool_dir, "pool_dir"), byref(out_client), byref(out_err))
        if rc != 0:
            raise _take_error(out_err)
        self._ptr = out_client

    @_serialized_handle
    def create_pool(
        self,
        pool_ref: str,
        size_bytes: int = DEFAULT_POOL_SIZE_BYTES,
        *,
        about: str | None = None,
        example: dict | None = None,
    ) -> Pool:
        _require_open(self._ptr, "client")
        if not pool_ref:
            raise UsageError(ErrorKind.USAGE, "pool_ref is required")
        size_bytes = _ensure_non_negative_int(size_bytes, "size_bytes")
        out_pool = POINTER(pls_pool_t)()
        out_err = POINTER(pls_error_t)()
        encoded_ref = _encode_c_string(pool_ref, "pool_ref")
        native_size = c_uint64(size_bytes)
        description = None if about is None and example is None else _description_json(about, example)
        create = _LIB.pls_pool_create if description is None else _LIB.pls_pool_create_described
        fields = () if description is None else (description, len(description))
        _require_open(self._ptr, "client")
        rc = create(
            self._ptr,
            encoded_ref,
            native_size,
            *fields,
            byref(out_pool),
            byref(out_err),
        )
        if rc != 0:
            raise _take_error(out_err)
        return Pool(out_pool)

    @_serialized_handle
    def open(self, pool_ref: str, *, create: bool = False, source: str | None = None) -> Pool | UdpPool:
        _require_open(self._ptr, "client")
        if not pool_ref:
            raise UsageError(ErrorKind.USAGE, "pool_ref is required")
        if pool_ref.lower().startswith("udp://"):
            return _open_udp_pool(pool_ref, create, source)
        out_pool = POINTER(pls_pool_t)()
        out_err = POINTER(pls_error_t)()
        encoded_ref = _encode_c_string(pool_ref, "pool_ref")
        encoded_source = None if source is None else _encode_c_string(source, "source")
        options = pls_open_options_t(sizeof(pls_open_options_t), int(create), encoded_source)
        _require_open(self._ptr, "client")
        rc = _LIB.pls_pool_open(
            self._ptr, encoded_ref, byref(options), byref(out_pool), byref(out_err),
        )
        if rc != 0:
            raise _take_error(out_err)
        return Pool(out_pool)

    @_serialized_handle
    def list_pools(self) -> list[PoolInfo]:
        _require_open(self._ptr, "client")
        return type_cast(list[PoolInfo], _pool_info(_LIB.pls_internal_pool_list_json, self._ptr))

    @_serialized_handle
    def delete_pool(self, pool_ref: str) -> None:
        _require_open(self._ptr, "client")
        error = POINTER(pls_error_t)()
        encoded = _encode_c_string(pool_ref, "pool_ref")
        _require_open(self._ptr, "client")
        if _LIB.pls_pool_delete(self._ptr, encoded, byref(error)) != 0:
            raise _take_error(error)

    @_serialized_handle
    def close(self) -> None:
        if getattr(self, "_ptr", None):
            _LIB.pls_client_free(self._ptr)
            self._ptr = None

    def __enter__(self) -> Client:
        with self._lock:
            _require_open(self._ptr, "client")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


def _append_native(append, address, value, tags, durability):
    try:
        return append(address, value, tags, durability)
    except OverflowError:
        def oversized(item, path, active):
            if type(item) is int and not -(1 << 63) <= item < 1 << 63:
                return item, path
            if type(item) not in (dict, list, tuple) or id(item) in active:
                return None
            active.add(id(item))
            children = item.items() if type(item) is dict else enumerate(item)
            try:
                for key, child in children:
                    segment = str(key).replace("~", "~0").replace("/", "~1")
                    result = oversized(child, f"{path}/{segment}", active)
                    if result is not None:
                        return result
            finally:
                active.remove(id(item))
            return None

        result = oversized(value, "/data", set())
        if result is None:
            raise
        number, path = result
        raise UsageError(
            ErrorKind.USAGE,
            f"integer {number} at {path} is outside the signed 64-bit range; send it as a string",
        ) from None


class Pool:
    def __init__(self, ptr: POINTER(pls_pool_t)) -> None:
        from ._views import backend

        self._lock = RLock()
        self._ptr = ptr
        self._address = cast(ptr, c_void_p).value
        self._backend = backend

    @_serialized_handle
    def info(self) -> PoolInfo:
        _require_open(self._ptr, "pool")
        return type_cast(PoolInfo, _pool_info(_LIB.pls_internal_pool_info_json, self._ptr))

    @_serialized_handle
    def set_description(self, *, about: str | None = None, example: dict | None = None) -> None:
        """Replace the pool's description and example. Omitted fields are cleared."""
        _require_open(self._ptr, "pool")
        description = _description_json(about, example)
        out_err = POINTER(pls_error_t)()
        _require_open(self._ptr, "pool")
        if _LIB.pls_pool_set_description(self._ptr, description, len(description), byref(out_err)):
            raise _take_error(out_err)

    def feed(
        self, value: FeedValue, tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
        *, format: FeedFormat | None = None,
    ) -> Receipt:
        """Store a message and return its assigned sequence and time."""
        return self._feed_receipt(value, tags, durability, format=format)

    def _try_fast_feed(self, value, tags):
        append = getattr(self._backend, "try_append_receipt", None)
        if append is None or not self._lock.acquire(blocking=False):
            return None
        try:
            _require_open(self._ptr, "pool")
            try:
                result = _append_native(append, self._address, value, tags, Durability.FAST)
            except TypeError:
                return None
            return Receipt(*result) if type(result) is tuple else result
        finally:
            self._lock.release()

    @_serialized_handle
    def _finish_fast_feed(self, pending):
        _require_open(self._ptr, "pool")
        return Receipt(*self._backend.commit_pending_builder(self._address, pending))

    @_serialized_handle
    def feed_many(
        self, values: Iterable[dict[str, object]], tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
    ) -> list[Receipt]:
        """Validate a batch of objects and publish all its receipts together."""
        _require_open(self._ptr, "pool")
        labels = None if tags is None else list(tags)
        policy = _durability_code(durability)
        inputs = []
        capture = self._backend.capture_batch_builder
        for value in values:
            if not isinstance(value, dict):
                raise UsageError(ErrorKind.USAGE, "batch values must be objects")
            try:
                pending = _append_native(capture, None, value, labels, policy)
            except TypeError:
                pending = _append_native(capture, None, json.loads(json.dumps(value)), labels, policy)
            inputs.append(pending)
        if not inputs:
            return []
        builders = (c_void_p * len(inputs))(*(address for address, _ in inputs))
        options = pls_feed_options_t(sizeof(pls_feed_options_t), policy, None, 0)
        receipts = (_NativeReceipt * len(inputs))()
        error = POINTER(pls_error_t)()
        _require_open(self._ptr, "pool")
        rc = _LIB.pls_internal_pool_feed_many_builders(
            self._ptr, builders, len(inputs), byref(options), receipts, byref(error),
        )
        if rc != 0:
            raise _take_error(error)
        return [Receipt(receipt.seq, receipt.time) for receipt in receipts]

    @_serialized_handle
    def _feed_receipt(
        self, value: FeedValue, tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
        *, format: FeedFormat | None = None,
    ) -> Receipt:
        """Store an object or forward a message with a new sequence and time."""
        _require_open(self._ptr, "pool")
        if type(value) is not dict or format is not None:
            value = _feed_input(value, format, tags)
        # Normalize callbacks before using the handle they can close.
        tags = None if tags is None else list(tags)
        durability_code = _durability_code(durability)
        if format is None:
            _require_open(self._ptr, "pool")
            if isinstance(value, Message):
                view = self._backend.append(self._address, value._view, None, durability_code)
                return Receipt(view.seq, view.time)
            try:
                append_receipt = getattr(self._backend, "append_receipt", None)
                if type(value) is dict and append_receipt is not None:
                    return Receipt(*_append_native(
                        append_receipt, self._address, value, tags, durability_code
                    ))
                view = _append_native(
                    self._backend.append, self._address, value, tags, durability_code
                )
                return Receipt(view.seq, view.time)
            except TypeError:
                # The native builder uses exact builtins. Python's JSON encoder
                # also accepts subclasses that feed has always supported.
                value, format = json.dumps(value).encode("utf-8"), "json"
        encoded_tags, keepalive = _tag_array([] if tags is None else tags)
        options = pls_feed_options_t(sizeof(pls_feed_options_t), durability_code,
                                      encoded_tags, len(keepalive))
        receipt, error = _NativeReceipt(), POINTER(pls_error_t)()
        _require_open(self._ptr, "pool")
        if _LIB.pls_pool_feed_json(self._ptr, value, len(value),
                                   byref(options), byref(receipt), byref(error)):
            raise _take_error(error)
        return Receipt(receipt.seq, receipt.time)

    @_serialized_handle
    def _open_reader(self, open_native, since, after, last, tags, cancel):
        _require_open(self._ptr, "pool")
        kind, value = _read_start(since, last, after)
        tag_array, encoded_tags = _tag_array([] if tags is None else tags)
        options = pls_read_options_t(sizeof(pls_read_options_t), kind, value,
                                      tag_array, len(encoded_tags))
        from ._views import ViewStream

        native = POINTER(pls_reader_t)()
        error = POINTER(pls_error_t)()
        _require_open(self._ptr, "pool")
        if open_native(self._ptr, byref(options), byref(native), byref(error)) != 0:
            raise _take_error(error)
        try_ready = (
            sys.platform == "win32" and not encoded_tags and cancel is None
            and not _LIB.pls_internal_pool_is_remote(self._ptr)
        )
        return Reader(ViewStream(_Stream(native), cancel), try_ready=try_ready)

    def fetch(self, *, since: ReadStart | None = None, after: int | None = None, last: int | None = None,
               tags: Iterable[str] | None = None, cancel: Event | None = None) -> Reader:
        """Read through the last sequence present when this call opens the reader."""
        return self._open_reader(_LIB.pls_pool_fetch, since, after, last, tags, cancel)

    def follow(self, *, since: ReadStart | None = None, after: int | None = None, last: int | None = None,
               tags: Iterable[str] | None = None, cancel: Event | None = None) -> Reader:
        """Open a live reader now. With no selection, read new messages."""
        return self._open_reader(_LIB.pls_pool_follow, since, after, last, tags, cancel)

    @_serialized_handle
    def close(self) -> None:
        if getattr(self, "_ptr", None):
            _LIB.pls_pool_free(self._ptr)
            self._ptr = None

    def __enter__(self) -> Pool:
        with self._lock:
            _require_open(self._ptr, "pool")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class _Stream:
    def __init__(self, ptr: POINTER(pls_reader_t)) -> None:
        self._lock = RLock()
        self._state_lock = RLock()
        self._ptr = ptr

    def cancel(self) -> None:
        """Permanently cancel a read, including one running on another thread."""
        with self._state_lock:
            if self._ptr:
                _LIB.pls_reader_cancel(self._ptr)

    def close(self) -> None:
        if not hasattr(self, "_state_lock"):
            return
        self.cancel()
        with self._lock:
            with self._state_lock:
                if self._ptr:
                    _LIB.pls_reader_free(self._ptr)
                    self._ptr = None

    def __enter__(self) -> _Stream:
        with self._lock:
            _require_open(self._ptr, "stream")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class Reader:
    """Read messages, bound a wait, or close the reader to stop it."""

    def __init__(self, reader, *, try_ready: bool = False) -> None:
        self._reader = reader
        self._read_lock = Lock()
        self._try_ready = try_ready

    def __iter__(self) -> Reader:
        return self

    def __next__(self) -> Message:
        message = self.get()
        assert message is not None
        return message

    def get(self, *, timeout: timedelta | float | None = None) -> Message | None:
        """Return a message, or None if the wait expires."""
        if not self._read_lock.acquire(blocking=False):
            raise BusyError(ErrorKind.BUSY, "a read is already in progress")
        try:
            view = self._reader.try_next() if self._try_ready and timeout is None else None
            if view is None:
                view = self._reader.next(timeout)
        except StopIteration:
            self.close()
            raise
        finally:
            self._read_lock.release()
        return None if view is None else Message(view)

    def get_many(self, *, max: int, timeout: timedelta | float | None = None) -> list[Message] | None:
        """Return up to max messages, None on timeout, or [] at the end."""
        try:
            return self._get_many(max, timeout) or None
        except StopIteration:
            return []

    def _get_many(self, max: int, timeout: timedelta | float | None) -> list[Message]:
        import sys

        if not self._read_lock.acquire(blocking=False):
            raise BusyError(ErrorKind.BUSY, "a read is already in progress")
        try:
            return [Message(view) for view in self._reader.next_batch(max, sys.maxsize, timeout)]
        except StopIteration:
            self.close()
            raise
        finally:
            self._read_lock.release()

    def next(self, wait: timedelta | float | None = None) -> Message | None:
        return self.get(timeout=wait)

    def cancel(self) -> None:
        self._reader.cancel()

    def close(self) -> None:
        self._reader.close()

    def __enter__(self) -> Reader:
        self._reader.__enter__()
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()


@dataclass(frozen=True)
class UdpSkip:
    """A range the server explicitly skipped."""

    first: int
    last: int
    reason: str


@dataclass(frozen=True)
class UdpProgress:
    start_seq: int
    next_seq: int
    end_seq: int | None
    terminal: bool


UdpEvent = Message | UdpSkip | UdpProgress


class UdpClient:
    """Client for one explicit UDP endpoint."""

    def __init__(self, endpoint: str) -> None:
        self._lock = RLock()
        self._ptr = None
        if not endpoint:
            raise UsageError(ErrorKind.USAGE, "endpoint is required")
        out_client = POINTER(pls_udp_client_t)()
        out_err = POINTER(pls_error_t)()
        rc = _LIB.pls_udp_client_new(_encode_c_string(endpoint, "endpoint"), byref(out_client), byref(out_err))
        if rc != 0:
            raise _take_error(out_err)
        self._ptr = out_client

    @_serialized_handle
    def open(self, pool_name: str, *, source: str | None = None) -> UdpPool:
        _require_open(self._ptr, "UDP client")
        if not pool_name:
            raise UsageError(ErrorKind.USAGE, "pool_name is required")
        encoded_source = None if source is None else _encode_c_string(source, "source")
        out_pool = POINTER(pls_udp_pool_t)()
        out_err = POINTER(pls_error_t)()
        encoded_name = _encode_c_string(pool_name, "pool_name")
        _require_open(self._ptr, "UDP client")
        rc = _LIB.pls_internal_udp_client_open_pool(
            self._ptr,
            encoded_name,
            encoded_source,
            byref(out_pool),
            byref(out_err),
        )
        if rc != 0:
            raise _take_error(out_err)
        return UdpPool(out_pool, source)

    @_serialized_handle
    def close(self) -> None:
        if self._ptr:
            _LIB.pls_udp_client_free(self._ptr)
            self._ptr = None

    def __enter__(self) -> UdpClient:
        with self._lock:
            _require_open(self._ptr, "UDP client")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class UdpPool:
    """A named pool on one UDP endpoint."""

    def __init__(self, ptr: POINTER(pls_udp_pool_t), source: str | None = None) -> None:
        self._lock = RLock()
        self._ptr = ptr
        self._source = source

    @_serialized_handle
    def feed(
        self, value: FeedValue, tags: Iterable[str] | None = None,
        durability: FeedDurability = Durability.FAST,
        *, format: FeedFormat | Literal["raw"] | None = None,
    ) -> None:
        _require_open(self._ptr, "UDP pool")
        if _durability_code(durability) != Durability.FAST:
            raise UsageError(ErrorKind.USAGE, "UDP feed supports fast durability only")
        labels = [] if tags is None else list(tags)
        if format == "raw":
            data = _ensure_bytes(value, "payload")
            if not labels and self._source is None:
                return self._send_device(b"\0" + data)
            value = {"bytes": data}
            format = None
        value = _feed_input(value, format, tags)
        forwarded = isinstance(value, Message)
        view = None
        if forwarded:
            view = value._view
        elif format is None:
            from ._views import backend

            try:
                view = _append_native(backend.append, None, value, labels, Durability.FAST)
            except TypeError:
                # Match local feeds for JSON-compatible subclasses.
                value = json.dumps(value).encode("utf-8")
        error = POINTER(pls_error_t)()
        if view is not None:
            owner = view._owner_address
            _require_open(self._ptr, "UDP pool")
            rc = _LIB.pls_internal_udp_pool_feed_view(self._ptr, owner, not forwarded, byref(error))
        else:
            spans, keepalive = _tag_array(labels)
            options = pls_feed_options_t(sizeof(pls_feed_options_t), Durability.FAST, spans, len(keepalive))
            _require_open(self._ptr, "UDP pool")
            rc = _LIB.pls_udp_pool_feed_json(self._ptr, value, len(value), byref(options), byref(error))
        if rc != 0:
            raise _take_error(error)

    def _send_device(self, body: bytes) -> None:
        error = POINTER(pls_error_t)()
        _require_open(self._ptr, "UDP pool")
        if _LIB.pls_internal_udp_pool_feed_device(self._ptr, body, len(body), byref(error)) != 0:
            raise _take_error(error)

    def follow(self, *, since: ReadStart | None = None, after: int | None = None, last: int | None = None,
               tags: Iterable[str] | None = None, cancel: Event | None = None) -> UdpFollow:
        return self._read(True, since, after, last, tags, cancel)

    def fetch(self, *, since: ReadStart | None = None, after: int | None = None, last: int | None = None,
               tags: Iterable[str] | None = None, cancel: Event | None = None) -> UdpFollow:
        return self._read(False, since, after, last, tags, cancel)

    @_serialized_handle
    def _read(self, live, since, after, last, tags, cancel) -> UdpFollow:
        _require_open(self._ptr, "UDP pool")
        kind, value = _read_start(since, last, after)
        encoded, values = _tag_array([] if tags is None else tags)
        options = pls_read_options_t(sizeof(pls_read_options_t), kind, value, encoded, len(values))
        native = POINTER(pls_udp_follow_t)()
        error = POINTER(pls_error_t)()
        _require_open(self._ptr, "UDP pool")
        open_read = _LIB.pls_udp_pool_follow if live else _LIB.pls_udp_pool_fetch
        if open_read(self._ptr, byref(options), byref(native), byref(error)) != 0:
            raise _take_error(error)
        return UdpFollow(native, cancel=cancel)

    @_serialized_handle
    def close(self) -> None:
        if self._ptr:
            _LIB.pls_udp_pool_free(self._ptr)
            self._ptr = None

    def __enter__(self) -> UdpPool:
        with self._lock:
            _require_open(self._ptr, "UDP pool")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class UdpFollow:
    """Best-effort UDP event stream. Close cancels a blocked wait."""

    def __init__(self, ptr: POINTER(pls_udp_follow_t), *, cancel=None) -> None:
        from ._views import backend

        self._state_lock = RLock()
        self._read_lock = Lock()
        self._ptr = ptr
        self._closing = False
        self._cancelled = False
        self._adopt_owner = backend.adopt_owner
        self._cancel = cancel
        self._finished = False

    def next_event(self, wait: timedelta | float | None = None) -> UdpEvent | None:
        """Read a message or a UDP skip or progress event."""
        return self._next_event(_wait_deadline(wait))

    def _next_event(self, deadline) -> UdpEvent | None:
        from time import monotonic_ns

        if not self._read_lock.acquire(blocking=False):
            raise BusyError(ErrorKind.BUSY, "a read is already in progress")
        try:
            with self._state_lock:
                if not self._ptr or self._closing or self._cancelled or self._finished:
                    return None
                ptr = self._ptr
            while True:
                if self._cancel is not None and self._cancel.is_set():
                    self.cancel()
                    return None
                event = pls_udp_event_t()
                out_err = POINTER(pls_error_t)()
                wait_ms = _wait_ms(deadline, self._cancel)
                owner = c_void_p()
                rc = _LIB.pls_udp_follow_next_view(
                    ptr, c_uint64(wait_ms), byref(event), byref(owner), byref(out_err)
                )
                if rc == 1:
                    if event.kind == 1:
                        try:
                            return Message(self._adopt_owner(owner.value))
                        finally:
                            _LIB.pls_udp_event_free(byref(event))
                    return _udp_event_to_python(event)
                if rc == 2 or rc == 3:
                    with self._state_lock:
                        self._finished = True
                    return None
                if rc < 0:
                    raise _take_error(out_err)
                if deadline is not None and monotonic_ns() >= deadline:
                    return None
        finally:
            self._read_lock.release()

    def get(self, *, timeout: timedelta | float | None = None) -> Message | None:
        """Read the next message. Use next_event to include UDP controls."""
        deadline = _wait_deadline(timeout)
        while True:
            event = self._next_event(deadline)
            if isinstance(event, Message):
                return event
            if event is None:
                if self._finished or self._closing or self._cancelled or not self._ptr:
                    raise StopIteration
                return None

    def next(self, wait: timedelta | float | None = None) -> Message | None:
        return self.get(timeout=wait)

    def events(self) -> Generator[UdpEvent, None, None]:
        while True:
            event = self.next_event()
            if event is None:
                return
            yield event

    def __iter__(self) -> UdpFollow:
        return self

    def __next__(self) -> Message:
        message = self.get()
        assert message is not None
        return message

    def cancel(self) -> None:
        with self._state_lock:
            if self._ptr and not self._cancelled:
                _LIB.pls_udp_follow_cancel(self._ptr)
                self._cancelled = True

    def close(self) -> None:
        with self._state_lock:
            ptr = self._ptr
            if not ptr:
                return
            self._closing = True
            _LIB.pls_udp_follow_cancel(ptr)
        with self._read_lock:
            with self._state_lock:
                if self._ptr:
                    _LIB.pls_udp_follow_free(self._ptr)
                    self._ptr = None
                    self._cancelled = True

    def __enter__(self) -> UdpFollow:
        with self._state_lock:
            _require_open(self._ptr, "UDP follow")
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


def _udp_event_to_python(event: pls_udp_event_t) -> UdpEvent:
    try:
        if event.kind == 2:
            reasons = {0: "unknown", 1: "oversized", 2: "retention", 3: "pressure"}
            return UdpSkip(int(event.first), int(event.last), reasons.get(int(event.reason), "unknown"))
        if event.kind == 3:
            return UdpProgress(
                int(event.start_seq),
                int(event.next_seq),
                int(event.end_seq) if event.has_end else None,
                bool(event.terminal),
            )
        raise PlasmiteError(ErrorKind.INTERNAL, f"plasmite: unknown UDP event kind {event.kind}")
    finally:
        _LIB.pls_udp_event_free(byref(event))


def create_pool(
    pool_ref: str, size_bytes: int = DEFAULT_POOL_SIZE_BYTES, *,
    about: str | None = None, example: dict | None = None,
) -> Pool:
    with Client() as client:
        return client.create_pool(pool_ref, size_bytes, about=about, example=example)


def _open_udp_pool(pool_ref: str, create: bool, source: str | None) -> UdpPool:
    if create:
        raise UsageError(ErrorKind.USAGE, "pool creation requires local or HTTP access")
    try:
        url = urlsplit(pool_ref)
        _, separator, path = url.path.partition("/")
        name = unquote(path, errors="strict")
        if (not url.hostname or not url.port or url.username is not None or "?" in pool_ref
                or "#" in pool_ref or not separator or not name or any(c in name for c in "/\\\0")):
            raise ValueError("expected udp://HOST:PORT/POOL")
    except ValueError as exc:
        raise UsageError(ErrorKind.USAGE, f"invalid UDP pool reference: {exc}") from exc
    with UdpClient(f"udp://{url.netloc}") as client:
        return client.open(name, source=source)


def open(pool_ref: str, *, create: bool = False, source: str | None = None) -> Pool | UdpPool:
    if pool_ref.lower().startswith("udp://"):
        return _open_udp_pool(pool_ref, create, source)
    with Client() as client:
        return client.open(pool_ref, create=create, source=source)


def list_pools() -> list[PoolInfo]:
    with Client() as client:
        return client.list_pools()


def delete_pool(pool_ref: str) -> None:
    with Client() as client:
        client.delete_pool(pool_ref)


__all__ = [
    "Client",
    "Pool",
    "Message",
    "Receipt",
    "MessageMeta",
    "PoolInfo",
    "PoolBounds",
    "Reader",
    "at",
    "create_pool",
    "open",
    "list_pools",
    "delete_pool",
    "UdpClient",
    "UdpPool",
    "UdpFollow",
    "UdpSkip",
    "UdpProgress",
    "Durability",
    "ErrorKind",
    "PlasmiteError",
    "NotFoundError",
    "AlreadyExistsError",
    "BusyError",
    "PermissionDeniedError",
    "CorruptError",
    "IoError",
    "UsageError",
    "InternalError",
    "RetentionGapError",
    "DEFAULT_POOL_DIR",
    "DEFAULT_POOL_SIZE_BYTES",
    "default_pool_dir",
]
