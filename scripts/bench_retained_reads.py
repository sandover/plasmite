#!/usr/bin/env python3
"""Measure the first checked record, history drain, and transition to live."""

import argparse
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass, field
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import subprocess
import sys
import tempfile
import time

from bench_local_load import start_network

FIXTURE_LINE = '14:56:17.916 worker=compile phase="resolve dependencies" attempt=2 ✓\n'
LANES = ("fetch-sequence", "fetch-time", "follow-lookback")
SURFACES = ("cli", "python", "rust")
CLOCK = time.perf_counter_ns


def emit(stream, item):
    stream.write(json.dumps(item, separators=(",", ":"), ensure_ascii=False) + "\n")
    stream.flush()


def payload(seq, text):
    return {"id": seq, "log": text, "status": "ok"}


def verify(seq, data, expected, text, tags):
    if seq != expected or data != payload(expected, text) or tags:
        raise ValueError(f"unexpected message at requested sequence {expected}, got {seq}")


def timestamp_ns(text):
    whole, _, fraction = text.removesuffix("Z").partition(".")
    epoch = int(datetime.fromisoformat(whole).replace(tzinfo=timezone.utc).timestamp())
    return epoch * 1_000_000_000 + int(fraction.ljust(9, "0"))


def file_hash(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


@contextmanager
def child(command, **options):
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, encoding="utf-8",
                          **options) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def object_line(process):
    line = process.stdout.readline()
    if not line:
        raise RuntimeError(f"process ended before the expected record: {process.args}")
    return json.loads(line)


@dataclass
class Build:
    name: str
    revision: str
    root: Path
    format: str
    origin: str | None = None
    access: dict = field(default_factory=dict)

    @property
    def release(self):
        name = "plasmite.exe" if sys.platform == "win32" else "plasmite"
        return self.root if (self.root / name).is_file() else self.root / "target/release"

    @property
    def cli(self):
        return self.release / ("plasmite.exe" if sys.platform == "win32" else "plasmite")

    @property
    def rust(self):
        name = "retained_read_driver.exe" if sys.platform == "win32" else "retained_read_driver"
        return self.release / "examples" / name

    @property
    def binding(self):
        return self.root / "bindings/python"

    def environment(self):
        return {**os.environ, **self.access, "PLASMITE_LIB_DIR": str(self.release),
                "LD_LIBRARY_PATH": str(self.release), "DYLD_LIBRARY_PATH": str(self.release),
                "PYTHONPATH": str(self.binding)}

    def describe(self, surfaces):
        version = subprocess.check_output([self.cli, "--version"], text=True).strip()
        release = version.split()[-1].split("-", 1)[0]
        self.legacy = release.startswith("1.")
        files = [self.cli]
        python = None
        if "python" in surfaces:
            for directory, patterns in [
                (self.binding / "plasmite", ("*.py", "_views_native.*")),
                (self.release, ("libplasmite*.dylib", "libplasmite.so*", "plasmite*.dll")),
            ]:
                files.extend(path for pattern in patterns for path in sorted(directory.glob(pattern)))
            python = subprocess.check_output(
                [sys.executable, "-B", Path(__file__).resolve(), "_version"],
                env=self.environment(), text=True,
            ).strip()
        if "rust" in surfaces and self.rust.is_file():
            files.append(self.rust)
        return {"revision": self.revision, "format": self.format, "cli_version": version,
                "python": python, "sha256": {str(path.relative_to(self.root)): file_hash(path)
                                             for path in files}}

    def prepare(self, directory, fixture, count, text, pool_bytes, time_depths):
        self.path = directory / f"{self.name}.plasmite"
        command = [self.cli, "pool", "create", self.path, "--size", str(pool_bytes)]
        if self.format == "plaintext":
            help_text = subprocess.check_output(
                [self.cli, "pool", "create", "--help"], text=True, timeout=10,
            )
            if "--text" in help_text:
                command.append("--text")
        subprocess.run(command, check=True, capture_output=True, timeout=20)
        with self.path.open("rb") as pool:
            binary = pool.read(4) == b"PLSM"
        if binary != (self.format == "binary"):
            raise ValueError(f"{self.name} did not create the requested {self.format} pool")
        self.times = []
        receipt_only = False
        fixture.seek(0)
        with child(self.feed(self.path), stdin=fixture) as process:
            for seq in range(1, count + 1):
                record = object_line(process)
                if "data" in record:
                    verify(record["seq"], record["data"], seq, text, record["meta"]["tags"])
                else:
                    receipt_only = True
                    if record["seq"] != seq:
                        raise ValueError("feed returned an unexpected sequence")
                self.times.append(record["time"])
            if process.stdout.readline() or process.wait(timeout=5):
                raise RuntimeError("fixture feed did not finish cleanly")
        if receipt_only:
            with child([self.cli, "--format", "json", "fetch", self.path]) as process:
                for seq, instant in enumerate(self.times, start=1):
                    record = object_line(process)
                    verify(record["seq"], record["data"], seq, text, record["meta"]["tags"])
                    if record["time"] != instant:
                        raise ValueError("feed receipt time disagrees with stored time")
                if process.stdout.readline() or process.wait(timeout=5):
                    raise RuntimeError("fixture verification did not finish cleanly")
        if time_depths:
            nanoseconds = list(map(timestamp_ns, self.times))
            if any(a > b for a, b in zip(nanoseconds, nanoseconds[1:])):
                raise ValueError("time fixture must be ordered by timestamp")
            for depth in time_depths:
                first = count - depth
                if first and nanoseconds[first - 1] == nanoseconds[first]:
                    raise ValueError(f"time fixture depth {depth} starts inside a shared timestamp")

    def target(self):
        return f"{self.origin}/{self.path.stem}" if self.origin else self.path

    def feed(self, target=None):
        return [self.cli, "--format", "json", "feed", target or self.target(), "--input-format", "json"]

    def supports(self, surface, lane):
        if surface == "rust" and not self.rust.is_file():
            return "missing_driver"
        if self.legacy and ((surface == "cli" and lane == "fetch-sequence") or
                            (surface != "cli" and lane == "fetch-time")):
            return "unsupported"
        return "measured"

    def command(self, surface, lane, first, last, fixture):
        stamp = self.times[first - 1]
        if surface == "cli":
            common = [self.cli, "--format", "json"]
            if lane == "follow-lookback":
                key = "--tail" if self.legacy else "--last"
                return [*common, "follow", self.target(), key, str(last - first + 1), "--timeout", "30s"]
            target = self.target()
            command = ["follow", target, "--no-follow"] if self.legacy else ["fetch", target]
            return [*common, *command, "--since", stamp if lane == "fetch-time" else str(first)]
        worker = [sys.executable, "-B", Path(__file__).resolve(), "_python"] if surface == "python" else [self.rust]
        return [*worker, self.path, lane, str(first), str(last), str(timestamp_ns(stamp)), fixture]


def cli_history(process, first, last, text, began):
    result = {}
    for seq in range(first, last + 1):
        item = object_line(process)
        verify(item["seq"], item["data"], seq, text, item["meta"]["tags"])
        if seq == first:
            result["first_ns"] = CLOCK() - began
    result["history_ns"] = CLOCK() - began
    return result


def measure(build, surface, lane, depth, fixture, text):
    last = len(build.times)
    first = last - depth + 1
    following = lane == "follow-lookback"
    with ExitStack() as stack:
        if following:
            writer = stack.enter_context(child(build.feed(), stdin=subprocess.PIPE, env=build.environment()))
        began = CLOCK()
        process = stack.enter_context(
            child(build.command(surface, lane, first, last, fixture), env=build.environment())
        )
        if surface == "cli":
            result = cli_history(process, first, last, text, began)
        else:
            result = object_line(process)
        if following:
            # The reader has checked all history. Publish to its still-open pool.
            began_live = CLOCK()
            emit(writer.stdin, payload(last + 1, text))
            received = object_line(process)
            if surface == "cli":
                verify(received["seq"], received["data"], last + 1, text, received["meta"]["tags"])
            elif received != {"live_seq": last + 1}:
                raise ValueError("binding lost the history-to-live transition")
            result["live_ns"] = CLOCK() - began_live
            receipt = object_line(writer)
            if receipt["seq"] != last + 1:
                raise ValueError("live feed returned an unexpected sequence")
            if "data" in receipt:
                verify(receipt["seq"], receipt["data"], last + 1, text, receipt["meta"]["tags"])
            if surface == "cli" and received["time"] != receipt["time"]:
                raise ValueError("live feed receipt time disagrees with the delivered time")
            build.times.append(receipt["time"])
            writer.stdin.close()
            if writer.wait(timeout=5):
                raise RuntimeError("live feed exited with an error")
        else:
            if process.stdout.readline() or process.wait(timeout=5):
                raise RuntimeError("finite read returned extra data or failed")
        return {"checked_first": first, "checked_last": last, **result}


def python_worker(path, lane, first, last, instant, fixture):
    import plasmite

    first, last = int(first), int(last)
    text = Path(fixture).read_text(encoding="utf-8")
    following = lane == "follow-lookback"
    open_default = getattr(plasmite, "open", getattr(plasmite, "open_pool", None))
    legacy = open_default is None
    with ExitStack() as stack:
        began = CLOCK()
        if legacy:
            client = stack.enter_context(plasmite.Client(str(Path(path).parent)))
            pool = stack.enter_context(client.open_pool(path))
            reader = stack.enter_context(pool.open_stream(
                since_seq=first, max_messages=None if following else last - first + 1,
                timeout_ms=5000, error_on_gap=True
            ))
        else:
            pool = stack.enter_context(open_default(path))
            if following:
                reader = stack.enter_context(pool.follow(last=last - first + 1))
            else:
                position = plasmite.at(int(instant)) if lane == "fetch-time" else first
                reader = stack.enter_context(pool.fetch(since=position))

        def check(seq):
            item = next(reader) if legacy else reader.get(timeout=5)
            if legacy:
                item = plasmite.parse_message(item)
            if item is None:
                raise TimeoutError("Python reader stopped before receiving all records")
            verify(item.seq, item.data, seq, text, item.tags)

        for seq in range(first, last + 1):
            check(seq)
            if seq == first:
                first_ns = CLOCK() - began
        emit(sys.stdout, {"first_ns": first_ns, "history_ns": CLOCK() - began})
        if following:
            check(last + 1)
            emit(sys.stdout, {"live_seq": last + 1})
        elif next(reader, None) is not None:
            raise RuntimeError("finite reader returned extra records")


def load_workload(path):
    profile = json.loads(path.read_text(encoding="utf-8"))
    if (profile["version"] != 1 or profile["surface"] not in SURFACES
            or profile["lane"] not in LANES):
        raise ValueError("unsupported catch-up profile")
    seed, depth, repeats, log_bytes = (
        profile[field] for field in ("seed_records", "depth", "repeats", "log_bytes")
    )
    if any(type(value) is not int for value in (seed, depth, repeats, log_bytes)) or not (
        0 < depth <= seed and repeats > 0 and log_bytes > 0
    ):
        raise ValueError("provide a positive depth up to the seed count, repeats and log size")
    return dict(surface=[profile["surface"]], lane=[profile["lane"]],
                seed_records=seed, depth=[depth], repeats=repeats, log_bytes=log_bytes)


def main():
    settings = argparse.ArgumentParser(add_help=False)
    settings.add_argument("--workload", type=Path)
    selected, _ = settings.parse_known_args()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", nargs=4, metavar=("NAME", "REVISION", "ROOT", "FORMAT"),
                        action="append", required=True)
    parser.add_argument("--host", required=True)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--temp-dir", type=Path, help="parent directory for the temporary pools and fixture")
    parser.add_argument("--workload", type=Path, help="load a versioned catch-up profile")
    parser.add_argument("--transport", choices=("local", "https"), default="local")
    parser.add_argument("--surface", choices=SURFACES, action="append")
    parser.add_argument("--lane", choices=LANES, action="append")
    parser.add_argument("--seed-records", default=4096, type=int)
    parser.add_argument("--depth", default=[], action="append", type=int)
    parser.add_argument("--repeats", default=5, type=int)
    parser.add_argument("--log-bytes", default=16384, type=int)
    if selected.workload is not None:
        try:
            parser.set_defaults(**load_workload(selected.workload))
        except (OSError, ValueError, TypeError, KeyError) as error:
            parser.error(f"invalid workload {selected.workload}: {error}")
    args = parser.parse_args()
    depths = args.depth or [128, 2048]
    surfaces = args.surface or SURFACES
    lanes = args.lane or LANES
    if args.transport == "https" and surfaces != ["cli"]:
        parser.error("select --surface cli for HTTPS")
    if not 0 < max(depths) <= args.seed_records or min(depths) < 1 or args.repeats < 1 or args.log_bytes < 1:
        parser.error("provide positive depths up to the seed count, repeats and log size")
    builds = [Build(name, rev, Path(root).resolve(), fmt) for name, rev, root, fmt in args.build]
    if len({build.name for build in builds}) != len(builds) or any(
        build.format not in {"binary", "plaintext"} for build in builds
    ):
        parser.error("select a unique build name and binary or plaintext format")
    line = FIXTURE_LINE.encode()
    text = (line * (args.log_bytes // len(line) + 1))[:args.log_bytes].decode(errors="ignore")
    text += " " * (args.log_bytes - len(text.encode()))
    pool_bytes = max(32 << 20, args.seed_records * max(32768, args.log_bytes * 2))
    with tempfile.TemporaryDirectory(prefix="plasmite-retained-", dir=args.temp_dir) as scratch, tempfile.TemporaryFile(
        mode="w+", encoding="utf-8", dir=scratch
    ) as fixture, args.output.open("x") as output, ExitStack() as servers:
        directory = Path(scratch)
        text_path = directory / "payload.txt"
        text_path.write_bytes(text.encode())
        for seq in range(1, args.seed_records + 1):
            emit(fixture, payload(seq, text))
        metadata = {build.name: build.describe(surfaces) for build in builds}
        emit(output, {"schema": 1, "host": args.host, "os": platform.platform(),
                      "architecture": platform.machine(), "runner": platform.python_version(),
                      "runner_sha256": file_hash(Path(__file__)), "builds": metadata,
                      "payload_sha256": file_hash(text_path), "log_bytes": len(text.encode()),
                      "pool_bytes": pool_bytes, "seed_records": args.seed_records, "depths": depths,
                      "surfaces": surfaces, "lanes": lanes, "transport": args.transport,
                      "workload_sha256": file_hash(args.workload) if args.workload else None})
        for index, build in enumerate(builds):
            pool_directory = directory
            if args.transport == "https":
                server = directory / f"server-{index}"
                server.mkdir()
                origins, build.access, pool_directory, _ = start_network(
                    servers, build.cli, server, https=True, udp=False, udp_follow=False,
                )
                build.origin = origins["https"]
            build.prepare(pool_directory, fixture, args.seed_records, text, pool_bytes,
                          time_depths=depths if "fetch-time" in lanes else [])
        cases = [(surface, lane, depth) for surface in surfaces for lane in lanes for depth in depths]
        for repeat in range(args.repeats):
            random.Random(repeat).shuffle(cases)
            for surface, lane, depth in cases:
                for build in builds if repeat % 2 == 0 else reversed(builds):
                    status = build.supports(surface, lane)
                    result = measure(build, surface, lane, depth, text_path, text) if status == "measured" else {}
                    emit(output, {"build": build.name, "surface": surface, "lane": lane, "depth": depth,
                                  "repeat": repeat, "status": status, **result})


if __name__ == "__main__":
    if sys.argv[1:2] == ["_python"]:
        python_worker(*sys.argv[2:])
    elif sys.argv[1:2] == ["_version"]:
        import plasmite
        backend = "ctypes"
        if hasattr(plasmite, "open") or hasattr(plasmite, "open_pool"):
            from plasmite._views import VIEW_BACKEND
            backend = VIEW_BACKEND
        print(f"{platform.python_version()} ({backend})")
    else:
        main()
