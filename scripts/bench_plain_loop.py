#!/usr/bin/env python3
"""Compare ordinary checked local feed and read loops against Plasmite 1.3."""

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
from time import perf_counter_ns

from bench_retained_reads import child, file_hash, object_line, payload


HERE = Path(__file__).resolve().parent / "performance"
WORKERS = ("plain_loop.py", "plain_loop.cjs", "plain_loop.c", "plain_loop.rs",
           "plain_loop_go_common.go", "plain_loop_go_current.go", "plain_loop_go_legacy.go")
SURFACES = ("rust", "c", "python", "async-python", "node", "go", "cli")
OPERATIONS = ("retained", "handoff")
LARGE_TEXT_BYTES = 256 << 10
_TEXT_LINE = "function next() { return 'café → done'; }\n"
_TEXT_REPEATS, _TEXT_PAD = divmod(LARGE_TEXT_BYTES, len(_TEXT_LINE.encode()))
FIXTURES = {
    "small": ("checked", (), 14_000),
    "text16k": ("0123456789abcdef" * 1024, (), 2_400),
    "tag1": ("checked", ("handoff",), 14_000),
    "tag2": ("checked", ("handoff", "from:tests"), 14_000),
    "text256k": (_TEXT_LINE * _TEXT_REPEATS + " " * _TEXT_PAD, (), 96),
}


@dataclass
class Build:
    role: str
    revision: str
    cli: Path
    library: Path
    python: Path
    node: Path
    native_workers: Path
    version: str

    @classmethod
    def from_args(cls, args):
        revision, *paths = args
        cli, library, python, node, workers = (Path(path).resolve() for path in paths)
        version = subprocess.check_output([cli, "--version"], text=True).strip()
        return cls("", revision, cli, library, python, node, workers, version)

    @property
    def legacy(self):
        return self.version.split()[-1].startswith("1.")

    @property
    def api(self):
        return "legacy" if self.legacy else "candidate"

    def env(self, root):
        library = str(self.library.parent)
        environment = {**os.environ, "HOME": str(root), "APPDATA": str(root),
                       "PYTHONPATH": str(self.python), "LD_LIBRARY_PATH": library,
                       "DYLD_LIBRARY_PATH": library,
                       "PATH": library + os.pathsep + os.environ["PATH"]}
        if self.legacy:
            environment["PLASMITE_LIB_DIR"] = library
        else:
            environment.pop("PLASMITE_LIB_DIR", None)
        return environment

    def native(self, surface):
        name = "plain-" + surface + (".exe" if sys.platform == "win32" else "")
        return self.native_workers / name

    def history(self, pool):
        if self.legacy:
            return [self.cli, "follow", pool, "--no-follow", "--format", "json"]
        return [self.cli, "fetch", pool, "--format", "json"]

    def feed(self, pool, tags):
        return [self.cli, "feed", pool, "--format", "json", "--input-format", "json",
                *(part for tag in tags for part in ("--tag", tag))]

    def describe(self, surfaces, unavailable):
        files = [self.cli, self.library]
        for surface in surfaces:
            if (self.role, surface) in unavailable:
                continue
            if surface in {"rust", "c", "go"}:
                files.append(self.native(surface))
            elif surface in {"python", "async-python"}:
                package = self.python / "plasmite"
                for pattern in ("*.py", "_views_native.*", "_native/*"):
                    files.extend(file for file in sorted(package.glob(pattern)) if file.is_file())
            elif surface == "node":
                for pattern in ("*.js", "package.json", "index.node", "native/*/*"):
                    files.extend(file for file in sorted(self.node.glob(pattern)) if file.is_file())
        return {"cli_version": self.version, "revision": self.revision,
                "sha256": {str(file): file_hash(file) for file in dict.fromkeys(files)}}


def encode(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def check(row, expected_seq, expected, tags):
    if row["seq"] != expected_seq or row["data"] != expected or tuple(row["meta"]["tags"]) != tags:
        raise ValueError(f"incorrect CLI read at sequence {expected_seq}")


def verified_cli(build, pool, data, environment, operation, tags):
    if operation == "retained":
        began = perf_counter_ns()
        with child(build.history(pool), env=environment) as reader:
            for seq, value in enumerate(data, 1):
                check(object_line(reader), seq, value, tags)
            if reader.stdout.readline() or reader.wait(timeout=5):
                raise ValueError("CLI retained read did not end cleanly")
        return {"verified": len(data), "elapsed_ns": perf_counter_ns() - began}

    warm = payload(0, "warm")
    with child(build.feed(pool, tags), stdin=subprocess.PIPE, env=environment) as writer:
        def feed(value):
            writer.stdin.write(encode(value) + "\n")
            writer.stdin.flush()
            return object_line(writer)

        if feed(warm)["seq"] != 1:
            raise ValueError("wrong warm-up receipt")
        lookback = "--tail" if build.legacy else "--last"
        with child([build.cli, "follow", pool, "--format", "json", lookback, "1"],
                   env=environment) as reader:
            check(object_line(reader), 1, warm, tags)
            began = perf_counter_ns()
            for seq, value in enumerate(data, 2):
                receipt = feed(value)
                message = object_line(reader)
                check(message, seq, value, tags)
                if receipt["seq"] != seq or receipt["time"] != message["time"]:
                    raise ValueError("wrong CLI write receipt")
            elapsed = perf_counter_ns() - began
        writer.stdin.close()
        if writer.wait(timeout=5):
            raise ValueError("CLI writer did not end cleanly")
    return {"verified": len(data), "elapsed_ns": elapsed}


def trial(build, root, case, data, fixture, node, tags):
    surface, operation = case
    environment = build.env(root)
    pool = root / "events.plasmite"
    # Small records also need room for frame metadata, alignment and indexes.
    size = max(1024 * 1024, fixture.stat().st_size * 2 + len(data) * 512 + 131_072)
    subprocess.run([build.cli, "pool", "create", pool, "--size", str(size)],
                   env=environment, check=True, stdout=subprocess.DEVNULL, timeout=15)
    with pool.open("rb") as source:
        if (source.read(4) == b"PLSM") != (build.legacy):
            raise ValueError("unexpected pool format")
    if operation == "retained":
        with fixture.open("rb") as source:
            subprocess.run(build.feed(pool, tags), env=environment, stdin=source,
                           check=True, stdout=subprocess.DEVNULL, timeout=45)
    if surface == "cli":
        return verified_cli(build, pool, data, environment, operation, tags)
    # The 1.3 C ABI recognizes an explicit path by its forward slashes.
    path = pool.as_posix()
    if surface == "node":
        command = [node, HERE / "plain_loop.cjs", build.api, operation, path, fixture, build.node]
    elif surface in {"python", "async-python"}:
        mode = "sync" if surface == "python" or build.legacy else "async"
        command = [sys.executable, "-B", HERE / "plain_loop.py", build.api, operation,
                   mode, path, fixture]
    else:
        command = [build.native(surface), operation, path, fixture]
    output = subprocess.check_output([*command, *tags], env=environment, text=True, timeout=45, encoding="utf-8")
    return json.loads(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for role in ("legacy", "candidate"):
        parser.add_argument("--" + role, nargs=6, required=True, metavar=(
            "REVISION", "CLI", "LIBRARY", "PYTHON_BINDINGS", "NODE_BINDINGS", "WORKERS",
        ))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--host", required=True)
    parser.add_argument("--temp-dir", type=Path)
    parser.add_argument("--node", default="node")
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--surface", action="append", choices=SURFACES)
    parser.add_argument("--shape", action="append", choices=FIXTURES)
    parser.add_argument("--operation", action="append", choices=OPERATIONS)
    parser.add_argument("--count", type=int, help="override per-case counts for a short functional smoke")
    parser.add_argument("--unavailable", nargs=3, action="append", default=[],
                        metavar=("BUILD", "SURFACE", "REASON"))
    args = parser.parse_args()
    if args.rounds <= 0 or (args.count is not None and args.count <= 0):
        parser.error("rounds and count must be positive")
    surfaces = tuple(dict.fromkeys(args.surface or SURFACES))
    unavailable = {(role, surface): reason for role, surface, reason in args.unavailable}
    if any(role not in {"legacy", "candidate"} or surface not in SURFACES
           for role, surface in unavailable):
        parser.error("each unavailable case needs a known build and surface")
    builds = [Build.from_args(getattr(args, role)) for role in ("legacy", "candidate")]
    for build, role in zip(builds, ("legacy", "candidate")):
        build.role = role
    with args.output.open("x", encoding="utf-8", buffering=1) as output:
        print(encode({"host": args.host, "os": platform.platform(), "machine": platform.machine(),
                      "python": sys.version, "node": subprocess.check_output(
                          [args.node, "--version"], text=True).strip() if "node" in surfaces else None,
                      "builds": {build.role: build.describe(surfaces, unavailable) for build in builds},
                      "harness_sha256": {path.name: file_hash(path) for path in (
                          Path(__file__), Path(__file__).with_name("bench_retained_reads.py"),
                          *(HERE / name for name in WORKERS),
                      )}}), file=output)
        with tempfile.TemporaryDirectory(prefix="plasmite-plain-", dir=args.temp_dir) as temporary:
            directory = Path(temporary)
            fixture = directory / "input.jsonl"
            for surface in surfaces:
                for shape in dict.fromkeys(args.shape or FIXTURES):
                    log, tags, default_count = FIXTURES[shape]
                    for operation in dict.fromkeys(args.operation or OPERATIONS):
                        count = args.count or default_count
                        if surface == "cli" and operation == "handoff" and args.count is None:
                            count = min(count, 300)
                        data = [payload(seq, log) for seq in range(1, count + 1)]
                        fixture.write_bytes("".join(encode(value) + "\n" for value in data).encode())
                        descriptor = {"surface": surface, "shape": shape, "operation": operation,
                                      "count": count, "tags": tags, "fixture_sha256": file_hash(fixture),
                                      "comparison": "sync-1.x-reference" if surface == "async-python" and any(b.legacy for b in builds) else "matched"}
                        observed = [build for build in builds if (build.role, surface) not in unavailable]
                        for build in builds:
                            if build not in observed:
                                print(encode({**descriptor, "build": build.role, "status": "unsupported",
                                              "reason": unavailable[build.role, surface]}), file=output)
                        for round_number in range(-1, args.rounds):
                            order = observed if round_number % 2 == 0 else list(reversed(observed))
                            for build in order:
                                with tempfile.TemporaryDirectory(prefix="trial-", dir=directory) as root:
                                    result = trial(build, Path(root), (surface, operation), data,
                                                   fixture, args.node, tags)
                                if result["verified"] != count or result["elapsed_ns"] <= 0:
                                    raise ValueError("trial did not verify every expected message")
                                print(encode({**descriptor, "build": build.role, "round": round_number,
                                              "status": "warmup" if round_number < 0 else "measured",
                                              **result}), file=output)


if __name__ == "__main__":
    main()
