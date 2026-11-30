"""Use an explicit SDK directory in benchmarks that import Python bindings."""

import os
from pathlib import Path
import sys


def use_sdk_library(directory):
    directory = str(Path(directory).resolve())
    if os.name == "nt":
        return os.add_dll_directory(directory)
    key = "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
    search_path = os.environ.get(key, "").split(os.pathsep)
    if search_path[0] != directory:
        env = dict(os.environ)
        env[key] = os.pathsep.join([directory, *filter(None, search_path)])
        # Dynamic loaders read their search path at process startup.
        os.execve(sys.executable, sys.orig_argv, env)
    return None
