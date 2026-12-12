"""Shared controls for the Python binding benchmarks."""

from ctypes import CDLL
import os
from pathlib import Path
import sys

import plasmite
from plasmite import _views


def library_path():
    """Resolve the loaded SDK before hashing it, even when ctypes used a basename."""
    name = Path(plasmite._LIB._name)
    if name.is_absolute():
        return name
    key = {"darwin": "DYLD_LIBRARY_PATH", "win32": "PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
    for directory in os.environ.get(key, "").split(os.pathsep):
        if not directory:
            continue
        candidate = Path(directory).resolve() / name
        if candidate.is_file() and CDLL(str(candidate))._handle == plasmite._LIB._handle:
            return candidate
    raise RuntimeError(f"Put the SDK directory on {key} so this benchmark can hash {name}")


def append_view(pool, value, tags=None):
    """Exercise the private retained-view control. Public feed returns a receipt."""
    with pool._lock:
        return _views.append_view(pool, value, tags, plasmite.Durability.FAST)
