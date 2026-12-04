"""JSON view fallback; native wheels avoid these ctypes field crossings.

The bytes subclass supplies a safe readonly buffer on Python 3.10 too. It keeps
an encoded copy for that buffer; it never constructs an eager native data tree.
"""

import ctypes as c
import operator
from collections.abc import Mapping, Sequence
from threading import Lock

from . import _LIB as lib
from . import _take_error, _tag_array, pls_buf_t, pls_error_t, pls_feed_options_t, pls_pool_t, pls_reader_t


class Ref(c.Structure):
    _fields_ = [("owner", c.c_void_p), ("offset", c.c_size_t)]


class Info(c.Structure):
    _fields_ = [
        ("kind", c.c_uint32),
        ("integer", c.c_int64),
        ("real", c.c_double),
        ("bytes", c.c_void_p),
        ("len", c.c_size_t),
    ]


class Text(c.Structure):
    _fields_ = [("data", c.c_void_p), ("len", c.c_size_t)]


class Entry(c.Structure):
    _fields_ = [("key", c.c_void_p), ("key_len", c.c_size_t), ("value", Ref)]


_ready = False
_configure_lock = Lock()


def _configure():
    # Freeze ctypes signatures before concurrent free-threaded calls can use them.
    with _configure_lock:
        _configure_unlocked()


def _configure_unlocked():
    global _ready
    if _ready:
        return
    err = c.POINTER(c.POINTER(pls_error_t))
    owner = c.POINTER(c.c_void_p)
    signatures = {
        "pls_internal_view_from_snapshot": (
            [c.c_char_p, c.c_size_t, c.c_uint64, c.c_uint64, owner, err],
            c.c_int,
        ),
        "pls_internal_view_stream_next": (
            [
                c.POINTER(pls_reader_t),
                c.c_uint64,
                c.c_size_t,
                c.c_size_t,
                c.POINTER(c.c_void_p),
                c.POINTER(c.c_size_t),
                err,
            ],
            c.c_int,
        ),
        "pls_reader_next": ([c.POINTER(pls_reader_t), c.c_uint64, owner, err], c.c_int),
        "pls_internal_reader_try_next_view": ([c.POINTER(pls_reader_t), owner, err], c.c_int),
        "pls_internal_pool_feed_view": (
            [c.POINTER(pls_pool_t), c.c_void_p, c.POINTER(pls_feed_options_t), owner, c.c_void_p, err],
            c.c_int,
        ),
        "pls_builder_copy_value": (
            [c.c_void_p, c.c_size_t, c.c_char_p, c.c_size_t, Ref, err],
            c.c_int,
        ),
        "pls_message_release": ([c.c_void_p], None),
        "pls_message_seq": ([c.c_void_p], c.c_uint64),
        "pls_message_time": ([c.c_void_p], c.c_uint64),
        "pls_view_root": ([c.c_void_p], Ref),
        "pls_message_data": ([c.c_void_p], Ref),
        "pls_internal_message_native_json": (
            [c.c_void_p, c.c_bool, c.POINTER(c.c_size_t)], c.c_void_p,
        ),
        "pls_internal_view_snapshot": (
            [c.c_void_p, c.POINTER(c.c_size_t)],
            c.c_void_p,
        ),
        "pls_value_read": ([Ref, c.POINTER(Info), err], c.c_int),
        "pls_value_get": ([Ref, c.c_char_p, c.c_size_t, c.POINTER(Ref), err], c.c_int),
        "pls_value_index": ([Ref, c.c_uint32, c.POINTER(Ref), err], c.c_int),
        "pls_value_iter": ([Ref, owner, err], c.c_int),
        "pls_cursor_next": (
            [c.c_void_p, c.POINTER(Entry), c.c_size_t, c.POINTER(c.c_size_t), err],
            c.c_int,
        ),
        "pls_cursor_free": ([c.c_void_p], None),
        "pls_value_to_json": ([Ref, c.POINTER(pls_buf_t), err], c.c_int),
        "pls_message_to_json": ([c.c_void_p, c.POINTER(pls_buf_t), err], c.c_int),
    }
    signatures.update(
        {
            "pls_internal_pool_feed_json_view": (
                [
                    c.POINTER(pls_pool_t),
                    c.c_char_p,
                    c.c_size_t,
                    c.POINTER(pls_feed_options_t),
                    owner,
                    err,
                ],
                c.c_int,
            ),
            "pls_builder_new": (
                [c.POINTER(Text), c.c_size_t, owner, c.POINTER(c.c_size_t), err],
                c.c_int,
            ),
            "pls_builder_put": (
                [
                    c.c_void_p,
                    c.c_size_t,
                    c.c_char_p,
                    c.c_size_t,
                    c.POINTER(Info),
                    c.POINTER(c.c_size_t),
                    err,
                ],
                c.c_int,
            ),
            "pls_internal_pool_feed_builder_view": (
                [c.POINTER(pls_pool_t), c.c_void_p, c.POINTER(pls_feed_options_t), owner, err],
                c.c_int,
            ),
            "pls_builder_free": ([c.c_void_p], None),
            "pls_internal_builder_finish": ([c.c_void_p, owner, err], c.c_int),
        }
    )
    try:
        for name, (arguments, result) in signatures.items():
            function = getattr(lib, name)
            function.argtypes, function.restype = arguments, result
    except AttributeError as exc:
        raise NotImplementedError(
            "view APIs require a libplasmite SDK with owned-view support"
        ) from exc
    _ready = True


def _call(function, *args):
    error = c.POINTER(pls_error_t)()
    if function(*args, c.byref(error)):
        raise _take_error(error)


def _info(ref):
    out = Info()
    _call(lib.pls_value_read, ref, c.byref(out))
    return out


def _wrap(snapshot, ref):
    # A ctypes structure field can borrow a reusable iterator buffer. Copy the
    # two logical reference fields before retaining a child beyond this chunk.
    ref = Ref(ref.owner, ref.offset)
    info = _info(ref)
    if info.kind == 1:
        return None
    if info.kind == 2:
        return bool(info.integer)
    if info.kind == 3:
        return info.integer
    if info.kind == 4:
        return info.real
    if info.kind == 5:
        return c.string_at(info.bytes, info.len).decode("utf-8")
    if info.kind == 6:
        return memoryview(c.string_at(info.bytes, info.len))
    if info.kind == 7:
        return ObjectView(snapshot, ref, info.len)
    if info.kind == 8:
        return ArrayView(snapshot, ref, range(info.len))
    raise TypeError("missing value has no representation")


def _entries(snapshot, ref):
    cursor = c.c_void_p()
    _call(lib.pls_value_iter, ref, c.byref(cursor))
    try:
        slots = (Entry * 16)()
        while True:
            count = c.c_size_t()
            _call(lib.pls_cursor_next, cursor, slots, 16, c.byref(count))
            if not count.value:
                break
            for i in range(count.value):
                entry = slots[i]
                key = (
                    c.string_at(entry.key, entry.key_len).decode("utf-8")
                    if entry.key
                    else None
                )
                yield key, _wrap(snapshot, entry.value)
    finally:
        lib.pls_cursor_free(cursor)


class MessageView:
    def __init__(self, ptr):
        self._ptr = ptr

    def _snapshot(self):
        size = c.c_size_t()
        address = lib.pls_internal_view_snapshot(self._ptr, c.byref(size))
        return memoryview(c.string_at(address, size.value))

    def __bytes__(self):
        return self._snapshot().tobytes()

    def __del__(self):
        ptr = getattr(self, "_ptr", None)
        if ptr:
            self._ptr = None
            lib.pls_message_release(ptr)

    @property
    def _owner_address(self):
        return c.cast(self._ptr, c.c_void_p).value

    @property
    def seq(self):
        return lib.pls_message_seq(self._ptr)

    @property
    def time(self):
        return lib.pls_message_time(self._ptr)

    @property
    def data(self):
        return _wrap(self, lib.pls_message_data(self._ptr))

    def _data_native(self, parse):
        length = c.c_size_t()
        pointer = lib.pls_internal_message_native_json(self._ptr, False, c.byref(length))
        if pointer:
            return parse(c.string_at(pointer, length.value))
        return self.data._native()

    @property
    def _root(self):
        return _wrap(self, lib.pls_view_root(self._ptr))

    def _json(self):
        output = pls_buf_t()
        _call(lib.pls_message_to_json, self._ptr, c.byref(output))
        try:
            return c.string_at(output.data, output.len).decode("utf-8")
        finally:
            lib.pls_buf_free(c.byref(output))

    def __repr__(self):
        return f"<plasmite.MessageView seq={self.seq}>"

    def __eq__(self, other):
        return self is other

    def __ne__(self, other):
        return self is not other

    __hash__ = object.__hash__


class ObjectView(Mapping):
    __slots__ = ("_snapshot", "_ref", "_length")

    def __init__(self, snapshot, ref, length):
        self._snapshot, self._ref, self._length = snapshot, ref, length

    def __len__(self):
        return self._length

    def __getitem__(self, key):
        if not isinstance(key, str):
            hash(key)
            raise KeyError(key)
        try:
            text = str.encode(key, "utf-8")
        except UnicodeEncodeError:
            raise KeyError(key) from None
        out = Ref()
        _call(lib.pls_value_get, self._ref, text, len(text), c.byref(out))
        if not out.owner:
            raise KeyError(key)
        return _wrap(self._snapshot, out)

    def __contains__(self, key):
        if not isinstance(key, str):
            hash(key)
            return False
        try:
            text = str.encode(key, "utf-8")
        except UnicodeEncodeError:
            return False
        out = Ref()
        _call(lib.pls_value_get, self._ref, text, len(text), c.byref(out))
        return bool(out.owner)

    def __iter__(self):
        return (key for key, _ in _entries(self._snapshot, self._ref))

    def _items(self):
        return _entries(self._snapshot, self._ref)

    def _values(self):
        return (value for _, value in self._items())

    def _native(self):
        from ._views import to_native

        return {key: to_native(value) for key, value in self._items()}

    def _json(self):
        return _json(self._ref)

    def __repr__(self):
        return f"<plasmite.ObjectView len={len(self)}>"


class ArrayView(Sequence):
    __slots__ = ("_snapshot", "_ref", "_indices", "_sliced")

    def __init__(self, snapshot, ref, indices, sliced=False):
        self._snapshot, self._ref = snapshot, ref
        self._indices, self._sliced = indices, sliced

    def __len__(self):
        return len(self._indices)

    def __getitem__(self, key):
        if isinstance(key, slice):
            return ArrayView(self._snapshot, self._ref, self._indices[key], True)
        index = self._indices[operator.index(key)]
        out = Ref()
        _call(lib.pls_value_index, self._ref, index, c.byref(out))
        return _wrap(self._snapshot, out)

    def __iter__(self):
        if self._sliced:
            return (self[i] for i in range(len(self)))
        return (value for _, value in _entries(self._snapshot, self._ref))

    def _native(self):
        from ._views import to_native

        return [to_native(value) for value in self]

    def _json(self):
        if self._sliced:
            raise TypeError("slice has no standalone encoded subtree")
        return _json(self._ref)

    def __repr__(self):
        return f"<plasmite.ArrayView len={len(self)}>"


def _json(ref):
    output = pls_buf_t()
    _call(lib.pls_value_to_json, ref, c.byref(output))
    try:
        return c.string_at(output.data, output.len).decode("utf-8")
    finally:
        lib.pls_buf_free(c.byref(output))


def from_bytes(payload, seq, timestamp_ns):
    _configure()
    out = c.c_void_p()
    _call(
        lib.pls_internal_view_from_snapshot, payload, len(payload), seq, timestamp_ns, c.byref(out)
    )
    return MessageView(out)


def _snapshot_input(value, parents, binary):
    kind = type(value)
    if kind in (dict, list, tuple):
        if any(value is parent for parent in parents):
            raise ValueError("circular Python input")
        parents = (*parents, value)
        if kind is dict:
            out = {}
            for key, child in value.items():
                if type(key) is not str:
                    raise TypeError("append_view object keys must be exact str values")
                out[key] = _snapshot_input(child, parents, binary)
            return out
        return [_snapshot_input(child, parents, binary) for child in value]
    if kind in (ObjectView, ArrayView):
        binary[0] = True
        return value
    if kind in (bytes, bytearray, memoryview):
        binary[0] = True
        return bytes(value)
    if kind is int and not -(1 << 63) <= value < 1 << 63:
        raise OverflowError("Python int too large to convert to C long long")
    if value is None or kind in (bool, int, float, str):
        return value
    raise TypeError(
        "append_view supports exact builtins and byte buffers; use append for subclasses"
    )


class _PendingBuilder:
    def __init__(self, pointer):
        self.pointer = pointer

    def __del__(self):
        lib.pls_builder_free(self.pointer)


def capture_batch_builder(address, data, tags, durability):
    if address is not None or type(data) is not dict:
        raise TypeError("a batch builder requires an exact dict")
    return append(address, data, tags, durability, capture=True)


def append(address, data, tags, durability, *, capture=False):
    # ctypes releases the GIL. Freeze mutable inputs before its first crossing.
    _configure()
    pool = c.cast(address, c.POINTER(pls_pool_t))
    out = c.c_void_p()
    if type(data) is MessageView and tags is None:
        if address is None:
            return data
        _call(lib.pls_internal_pool_feed_view, pool, data._ptr, c.byref(pls_feed_options_t(c.sizeof(pls_feed_options_t), durability)), c.byref(out), None)
        return MessageView(out)
    if type(data) is MessageView:
        data = data.data
    if type(data) not in (dict, ObjectView):
        raise TypeError(
            "append_view data must be an exact dict, ObjectView or MessageView"
        )
    tags = [] if tags is None else tags
    if any(type(tag) is not str for tag in tags):
        raise TypeError("append_view tags must be exact str values")
    binary = [False]
    data = _snapshot_input(data, (), binary)
    encoded_tags = [tag.encode("utf-8") for tag in tags]
    _configure()
    pool = c.cast(address, c.POINTER(pls_pool_t))
    out = c.c_void_p()
    if not binary[0] and address is not None:
        # Bulk JSON avoids one ctypes call per field on compatibility runtimes.
        import json

        payload = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode(
            "utf-8"
        )
        tag_array, encoded = _tag_array(tags)
        options = pls_feed_options_t(c.sizeof(pls_feed_options_t), durability, tag_array, len(encoded))
        _call(
            lib.pls_internal_pool_feed_json_view,
            pool,
            payload,
            len(payload),
            c.byref(options),
            c.byref(out),
        )
        return MessageView(out)
    spans = (Text * len(tags))(
        *[Text(c.cast(c.c_char_p(tag), c.c_void_p), len(tag)) for tag in encoded_tags]
    )
    builder, root = c.c_void_p(), c.c_size_t()
    _call(lib.pls_builder_new, spans, len(tags), c.byref(builder), c.byref(root))
    try:
        if type(data) is ObjectView:
            _call(
                lib.pls_builder_copy_value, builder, c.c_size_t(-1), None, 0, data._ref
            )
        else:
            _write_container(builder, root.value, data)
        if capture:
            pending = _PendingBuilder(builder)
            builder = None
            return pending.pointer.value, pending
        if address is None:
            _call(lib.pls_internal_builder_finish, builder, c.byref(out))
        else:
            _call(lib.pls_internal_pool_feed_builder_view, pool, builder, c.byref(pls_feed_options_t(c.sizeof(pls_feed_options_t), durability)), c.byref(out))
        return MessageView(out)
    finally:
        if builder:
            lib.pls_builder_free(builder)


def _write_container(builder, node, value):
    items = value.items() if type(value) is dict else ((None, child) for child in value)
    for key, child in items:
        key_bytes = key.encode("utf-8") if key is not None else None
        if type(child) is ObjectView or (
            type(child) is ArrayView and not child._sliced
        ):
            _call(
                lib.pls_builder_copy_value,
                builder,
                node,
                key_bytes,
                len(key_bytes) if key_bytes is not None else 0,
                child._ref,
            )
            continue
        if type(child) is ArrayView:
            info, next_node = Info(), c.c_size_t()
            info.kind = 8
            _call(
                lib.pls_builder_put,
                builder,
                node,
                key_bytes,
                len(key_bytes) if key_bytes is not None else 0,
                c.byref(info),
                c.byref(next_node),
            )
            for index in child._indices:
                ref = Ref()
                _call(lib.pls_value_index, child._ref, index, c.byref(ref))
                _call(
                    lib.pls_builder_copy_value, builder, next_node.value, None, 0, ref
                )
            continue
        info = Info()
        encoded = None
        if child is None:
            info.kind = 1
        elif type(child) is bool:
            info.kind, info.integer = 2, child
        elif type(child) is int:
            info.kind, info.integer = 3, child
        elif type(child) is float:
            info.kind, info.real = 4, child
        elif type(child) in (str, bytes):
            info.kind = 5 if type(child) is str else 6
            encoded = child.encode("utf-8") if type(child) is str else child
            info.bytes, info.len = c.cast(c.c_char_p(encoded), c.c_void_p), len(encoded)
        else:
            info.kind = 7 if type(child) is dict else 8
        key_bytes = key.encode("utf-8") if key is not None else None
        next_node = c.c_size_t()
        _call(
            lib.pls_builder_put,
            builder,
            node,
            key_bytes,
            len(key_bytes) if key_bytes is not None else 0,
            c.byref(info),
            c.byref(next_node),
        )
        if info.kind in (7, 8):
            _write_container(builder, next_node.value, child)


def adopt_owner(address):
    try:
        _configure()
    except BaseException:
        lib.pls_message_release(c.c_void_p(address))
        raise
    return MessageView(address)


def next_message(address, timeout_ms):
    _configure()
    message, error = c.c_void_p(), c.POINTER(pls_error_t)()
    status = lib.pls_reader_next(
        c.cast(address, c.POINTER(pls_reader_t)), timeout_ms, c.byref(message), c.byref(error)
    )
    if status < 0:
        raise _take_error(error)
    if status in (2, 3):
        raise StopIteration
    return MessageView(message) if status == 1 else None


def try_next_message(address):
    _configure()
    message, error = c.c_void_p(), c.POINTER(pls_error_t)()
    status = lib.pls_internal_reader_try_next_view(
        c.cast(address, c.POINTER(pls_reader_t)), c.byref(message), c.byref(error)
    )
    if status < 0:
        raise _take_error(error)
    if status in (2, 3):
        raise StopIteration
    return MessageView(message) if status == 1 else None


def next_batch(address, max_count, max_bytes, timeout_ms):
    _configure()
    owners = (c.c_void_p * max_count)()
    count = c.c_size_t()
    error = c.POINTER(pls_error_t)()
    status = lib.pls_internal_view_stream_next(
        c.cast(address, c.POINTER(pls_reader_t)),
        timeout_ms,
        max_count,
        max_bytes,
        owners,
        c.byref(count),
        c.byref(error),
    )
    items = []
    try:
        if status < 0:
            raise _take_error(error)
        for index in range(count.value):
            ptr = owners[index]
            owners[index] = None
            items.append(MessageView(ptr))
        return status, items
    finally:
        for index in range(count.value):
            if owners[index]:
                lib.pls_message_release(owners[index])
