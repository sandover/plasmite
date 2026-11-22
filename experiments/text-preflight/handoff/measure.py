import argparse
from pathlib import Path
import hashlib
import json
import os
import platform
import re
import statistics
import subprocess
import tempfile
import sys

args_parser = argparse.ArgumentParser(description="Compare local JSON feed, follow and field reads.")
args_parser.add_argument("--c", type=Path, required=True)
args_parser.add_argument("--go", type=Path, required=True)
args_parser.add_argument("--output", type=Path, required=True)
args_parser.add_argument("--revision", required=True)
args_parser.add_argument("--rss", action="store_true", help="include maximum process RSS (macOS)")
args = args_parser.parse_args()
suite = Path(__file__).resolve().parent
root = suite.parents[2]
release = root / "target" / "release"
if args.rss and platform.system() != "Darwin":
    args_parser.error("--rss requires macOS")
env = dict(os.environ,
           PLASMITE_LIB_DIR=str(release),
           DYLD_LIBRARY_PATH=str(release),
           PYTHONPATH=str(root / "bindings" / "python"),
           PLASMITE_PYTHON_VIEWS="1")
lanes = {
    "Rust": [release / "examples" / "bench_review_handoff"],
    "C": [args.c.resolve()],
    "Python": [sys.executable, "-B", suite / "review_handoff.py"],
    "JavaScript": ["node", suite / "review_handoff.cjs"],
    "Go": [args.go.resolve()],
}
workloads = {
    "small": (b'{"kind":"heartbeat","value":21}', 10000),
    "16 KiB": (b'{"value":21,"text":"' + b"x" * (16 * 1024) + b'"}', 4000),
}
runs = []
for repeat in range(6):
    for lane in (list(lanes) if repeat % 2 == 0 else list(lanes)[::-1]):
        for shape in (list(workloads) if repeat % 2 == 0 else list(workloads)[::-1]):
            for codec in (["lite3", "plaintext"] if repeat % 2 == 0 else ["plaintext", "lite3"]):
                payload, count = workloads[shape]
                with tempfile.TemporaryDirectory(dir=root) as directory:
                    directory = Path(directory)
                    input_path = directory / "input.json"
                    input_path.write_bytes(payload)
                    size = 4 * 1024 * 1024 + (len(payload) + 4096) * count
                    subprocess.run([release / "plasmite", "--dir", directory, "pool", "create",
                                    "--size", str(size), *(["--text"] if codec == "plaintext" else []),
                                    "events"], env=env, check=True, timeout=10, capture_output=True)
                    command = lanes[lane] + [directory, input_path, str(count)]
                    if args.rss:
                        command = ["/usr/bin/time", "-l", "/usr/bin/env",
                                   "DYLD_LIBRARY_PATH=" + str(release), *command]
                    child = subprocess.run(command, cwd=root, env=env, timeout=30,
                                           capture_output=True, text=True)
                    if child.returncode:
                        raise RuntimeError(child.stderr)
                    nanos = int(child.stdout.strip())
                    if repeat != 0:
                        sample = dict(language=lane, pool=codec, shape=shape, count=count,
                                      repeat=repeat, nanos=nanos, messages_per_second=count * 1e9 / nanos)
                        if args.rss:
                            match = re.search(r"^\s*(\d+)\s+maximum resident set size", child.stderr, re.M)
                            sample["peak_rss_bytes"] = int(match.group(1))
                        runs.append(sample)
result = {
    "platform": platform.platform(),
    "source": args.revision,
    "library_sha256": next(hashlib.sha256(path.read_bytes()).hexdigest() for path in release.glob("libplasmite.*") if path.suffix in (".dylib", ".so")),
    "samples": runs,
}
args.output.write_text(json.dumps(result, indent=2) + "\n")
for lane in lanes:
    for shape in workloads:
        print(lane, shape, *[
            tuple(round(f(s["messages_per_second"] for s in runs if
                         (s["language"], s["shape"], s["pool"]) == (lane, shape, pool)))
                  for f in (min, statistics.median, max))
            for pool in ("lite3", "plaintext")
        ])
