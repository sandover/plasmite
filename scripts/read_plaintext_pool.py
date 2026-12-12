#!/usr/bin/env python3
"""Read a stopped Plasmite text pool using only the Python standard library."""

import base64
from datetime import datetime, timedelta, timezone
import json
import math
import os
from pathlib import Path
import sys


class PoolFile:
    """Seek to recorded byte offsets without mapping the whole pool."""

    def __init__(self, file):
        self.file = file
        self.size = os.fstat(file.fileno()).st_size

    def read(self, start, end):
        if not 0 <= start <= end <= self.size:
            raise ValueError("read outside the pool")
        self.file.seek(start)
        data = self.file.read(end - start)
        if len(data) != end - start:
            raise ValueError("pool size changed during extraction")
        return data


def make_crc_table():
    table = []
    for first in range(256):
        word = first
        for _ in range(8):
            word = (word >> 1) ^ (0x82f63b78 if word & 1 else 0)
        table.append(word)
    return table


CRC = make_crc_table()


def checksum(data):
    word = 0xffffffff
    for byte in data:
        word = CRC[(word ^ byte) & 255] ^ (word >> 8)
    return f"{word ^ 0xffffffff:08x}"


def reject_non_json_constant(token):
    raise ValueError(f"{token} is not a JSON value")


def decimal(value):
    if not (isinstance(value, str) and len(value) == 20 and value.isascii()
            and value.isdecimal() and int(value) <= 2**64 - 1):
        raise ValueError("invalid fixed-width decimal")
    return int(value)


def verify(raw, field, expected):
    spelling = f'"{field}":"{expected}"'.encode("ascii")
    zero = f'"{field}":"00000000"'.encode("ascii")
    at = raw.rfind(spelling)
    if at < 0 or checksum(raw[:at] + zero + raw[at + len(spelling):]) != expected:
        raise ValueError(f"{field} mismatch")


def metadata(raw, offset, width, kind):
    if not (0 <= offset < offset + width <= raw.size):
        raise ValueError(f"invalid {kind} bounds")
    record = raw.read(offset, offset + width)
    fields = json.loads(record.decode("utf-8"))
    if fields["kind"] != kind or record[-1:] != b"\n":
        raise ValueError(f"invalid {kind} record")
    verify(record, "crc32c", fields["crc32c"])
    return fields


def check_value(value, depth):
    if isinstance(value, dict):
        if depth > 31:
            raise ValueError("message exceeds 32 container levels")
        for key, child in value.items():
            if "\0" in key:
                raise ValueError("message key contains NUL")
            key.encode("utf-8")
            check_value(child, depth + 1)
    elif isinstance(value, list):
        if depth > 31:
            raise ValueError("message exceeds 32 container levels")
        for child in value:
            check_value(child, depth + 1)
    elif type(value) is int and not -(2**63) <= value < 2**63:
        raise ValueError("integer outside signed 64-bit range")
    elif isinstance(value, float) and not math.isfinite(value):
        raise ValueError("non-finite number")
    elif isinstance(value, str):
        value.encode("utf-8")


def marker_target(body, pointer):
    if not pointer.startswith("/data/"):
        raise ValueError("byte marker outside data")
    current = body["data"]
    for segment in pointer[len("/data/"):].split("/"):
        key = segment.replace("~1", "/").replace("~0", "~")
        if key.replace("~", "~0").replace("/", "~1") != segment:
            raise ValueError("invalid JSON Pointer")
        if isinstance(current, list):
            if not (key.isascii() and key.isdecimal() and str(int(key)) == key):
                raise ValueError("invalid byte marker array index")
            current = current[int(key)]
        elif isinstance(current, dict):
            current = current[key]
        else:
            raise ValueError("invalid byte marker path")
    return current


class MessageObject(dict):
    def __init__(self, pairs):
        super().__init__(pairs)
        self.has_duplicates = len(pairs) != len(self)


def verify_body(body):
    if (not isinstance(body, MessageObject) or body.has_duplicates
            or set(body) != {"meta", "data"} or not isinstance(body["data"], dict)):
        raise ValueError("invalid message body")
    check_value(body, 0)
    meta = body["meta"]
    if (not isinstance(meta, MessageObject) or meta.has_duplicates
            or set(meta) - {"tags", "sender", "source", "types"}):
        raise ValueError("invalid message metadata")
    if not isinstance(meta["tags"], list) or any(not isinstance(tag, str) for tag in meta["tags"]):
        raise ValueError("invalid message tags")
    if "sender" in meta and not isinstance(meta["sender"], str):
        raise ValueError("invalid sender")
    if "source" in meta and not isinstance(meta["source"], str):
        raise ValueError("invalid source")
    for pointer, kind in meta.get("types", {}).items():
        value = marker_target(body, pointer)
        if kind != "bytes/base64" or not isinstance(value, str):
            raise ValueError("invalid native byte marker")
        if base64.b64encode(base64.b64decode(value, validate=True)).decode("ascii") != value:
            raise ValueError("noncanonical native byte value")


def read_guide(raw):
    if raw.size < 32768:
        raise ValueError("plaintext pool is smaller than 32 KiB")
    block = raw.read(0, 8192)
    if block.find(b"\n") != 8191:
        raise ValueError("invalid guide width")
    guide = json.loads(block.decode("utf-8"))
    verify(block, "crc32c", guide["crc32c"])
    requires = guide.get("requires", [])
    if guide["format"] not in ("plasmite-text-1", "plasmite-text-2") or not isinstance(requires, list) or requires:
        raise ValueError("unsupported format or required feature")
    if decimal(guide["file_bytes"]) != raw.size:
        raise ValueError("file size disagrees with guide")
    identity = guide["pool_id"]
    if not (isinstance(identity, str) and len(identity) == 32
            and all(char in "0123456789abcdef" for char in identity)):
        raise ValueError("invalid pool identity")
    entries = (raw.size - 16960 + 8319) // 8320 + 1
    base = 16960 + 128 * entries
    size = (raw.size - base) // 64 * 64
    geometry = {"description_at": 8192, "description_bytes": 8192, "control_at": 16384,
                "control_bytes": 256, "wake_at": 16896, "wake_word": 16920, "index_start": 16960,
                "index_entries": entries, "entry_bytes": 128, "checkpoint_stride": 32,
                "ring_start": base, "ring_bytes": size}
    if entries >= 2**32 or any(decimal(guide[key]) != expected
                                                  for key, expected in geometry.items()):
        raise ValueError("inconsistent pool geometry")
    return guide, base, base + size


def read_controls(raw, guide, base, end):
    width = decimal(guide["control_bytes"])
    start = decimal(guide["control_at"])
    if not (0 < width <= 4096 and 0 < start < start + 2 * width <= base):
        raise ValueError("invalid control geometry")
    valid = []
    for slot in range(2):
        try:
            obj = metadata(raw, start + slot * width, width, "control")
            fields = ("generation", "oldest", "newest", "head", "tail", "last")
            if tuple(obj) != ("kind", *fields, "crc32c"):
                raise ValueError("invalid control fields")
            canonical = json.dumps(obj, separators=(",", ":")).encode("ascii")
            at = start + slot * width
            if raw.read(at, at + width) != canonical.ljust(width - 1, b" ") + b"\n":
                raise ValueError("noncanonical control")
            row = {key: decimal(obj[key]) for key in fields}
            addresses = [row["head"]]
            if row["oldest"] != 0:
                if not 0 < row["oldest"] <= row["newest"]:
                    raise ValueError("invalid retained range")
                if row["newest"] - row["oldest"] + 1 > (end - base) // 256:
                    raise ValueError("retained range exceeds pool capacity")
                addresses.extend((row["tail"], row["last"]))
            elif row["tail"] != 0 or row["last"] != 0:
                raise ValueError("empty pool has retained addresses")
            if any(not (base <= addr < end) or (addr - base) % 64 for addr in addresses):
                raise ValueError("control address outside the ring")
            valid.append(row)
        except (ValueError, KeyError, TypeError):
            continue
    if not valid:
        raise ValueError("no valid control establishes retained history")
    valid.sort(key=lambda row: row["generation"])
    selected = valid[-1]
    if len(valid) == 2:
        older = valid[0]
        if (older["generation"] == selected["generation"] and older != selected
                or older["newest"] > selected["newest"]):
            raise ValueError("conflicting publication controls")
    return selected, len(valid) == 1


def all_spaces(raw, start, end):
    return all(not raw.read(block, min(end, block + 65536)).strip(b" ")
               for block in range(start, end, 65536))


def records(raw, guide, control, base, end):
    prefix = decimal(guide["prefix_bytes"])
    legacy = guide["format"] == "plasmite-text-1"
    if prefix != (180 if legacy else 168) or decimal(guide["minimum_record_bytes"]) != 256:
        raise ValueError("unsupported record geometry")
    address = control["tail"]
    wrapped = False
    if not control["oldest"]:
        return
    for expected in range(control["oldest"], control["newest"] + 1):
        if address == end or (address > base and raw.read(address, address + 1) == b" "):
            if wrapped or not all_spaces(raw, address, end):
                raise ValueError(f"invalid wrap before sequence {expected}")
            address = base
            wrapped = True
        try:
            if not base <= address <= end - prefix:
                raise ValueError("prefix outside ring")
            header_bytes = raw.read(address, address + prefix)
            header = json.loads(header_bytes + b"{}}" if legacy else header_bytes)
            if header["kind"] != "message" or decimal(header["seq"]) != expected:
                raise ValueError("unexpected retained sequence")
            time_ns = decimal(header["time_ns"])
            verify(header_bytes, "header_crc32c", header["header_crc32c"])
            nbytes = decimal(header["body_bytes"])
            fields = ("kind", "seq", "time_ns", "body_bytes", "body_crc32c", "header_crc32c")
            canonical = json.dumps({key: header[key] for key in fields}, separators=(",", ":"))
            if legacy:
                canonical = canonical[:-1] + ',  "message":'
            if header_bytes != canonical.encode("ascii"):
                raise ValueError("noncanonical record prefix")
            width = ((prefix + nbytes + 2 + 63) // 64) * 64
            after = address + width
            if nbytes == 0 or nbytes > 256 * 1024 * 1024 or after > end:
                raise ValueError("record exceeds ring")
            if legacy:
                line = raw.read(address + prefix, address + prefix + nbytes)
                padding = raw.read(address + prefix + nbytes, after - 2)
                if padding.strip(b" ") or raw.read(after - 2, after) != b"}\n":
                    raise ValueError("invalid record suffix")
                body_bytes = line
            else:
                line_at = after - 1 - nbytes
                line = raw.read(line_at, after - 1)
                padding = raw.read(address + prefix, line_at)
                if (not padding.endswith(b"\n") or padding[:-1].strip(b" ")
                        or raw.read(after - 1, after) != b"\n"):
                    raise ValueError("invalid record line endings or padding")
                seconds, nanos = divmod(time_ns, 1_000_000_000)
                date = datetime(1970, 1, 1, tzinfo=timezone.utc) + timedelta(seconds=seconds)
                stamp = f"{date:%Y-%m-%dT%H:%M:%S}.{nanos:09d}Z"
                identity = f'{{"seq":{expected},"time":"{stamp}",'.encode("ascii")
                if not line.startswith(identity + b'"meta":'):
                    raise ValueError("message identity disagrees with integrity line")
                body_bytes = b"{" + line[len(identity):]
            if checksum(line) != header["body_crc32c"]:
                raise ValueError("body checksum mismatch")
            if b"\r" in line or b"\n" in line:
                raise ValueError("line break in message body")
            verify_body(json.loads(
                body_bytes.decode("utf-8"), parse_constant=reject_non_json_constant,
                object_pairs_hook=MessageObject,
            ))
            if expected == control["newest"] and (address != control["last"]
                    or (after if after < end else base) != control["head"]):
                raise ValueError("last record disagrees with control")
        except (ValueError, KeyError, TypeError, IndexError, AttributeError, OSError, RecursionError) as error:
            raise ValueError(f"sequence {expected} at byte {address}: {error}") from error
        # Keep the original body bytes, including native type markers, exact
        # integer spellings and negative zero. Export only checked records.
        yield (
            b'{"seq":"' + header["seq"].encode("ascii") + b'","time_ns":"'
            + header["time_ns"].encode("ascii") + b'","message":' + body_bytes + b"}\n"
        )
        address = after


def main(name):
    with Path(name).open("rb") as file:
        raw = PoolFile(file)
        guide, base, end = read_guide(raw)
        control, degraded = read_controls(raw, guide, base, end)
        print(f"pool {guide['pool_id']}", file=sys.stderr)
        try:
            desc = metadata(raw, decimal(guide["description_at"]), decimal(guide["description_bytes"]), "description")
            for field in ("about", "example"):
                if field in desc:
                    print(f"{field} = {json.dumps(desc[field], ensure_ascii=False)}", file=sys.stderr)
        except (ValueError, KeyError, TypeError) as error:
            print(f"description unavailable: {error}", file=sys.stderr)
        if degraded:
            print("only one valid control; newest published history is uncertain", file=sys.stderr)
        for line in records(raw, guide, control, base, end):
            sys.stdout.buffer.write(line)
        return 2 if degraded else 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 read_plaintext_pool.py STOPPED-POOL")
    try:
        sys.exit(main(sys.argv[1]))
    except (ValueError, OSError, KeyError, TypeError, RecursionError) as error:
        sys.exit(f"{error}; export did not complete")
