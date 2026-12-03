#!/usr/bin/env python3
"""Measure checked local delivery at an independently scheduled offered rate."""

import argparse
from collections import defaultdict
from contextlib import ExitStack
from dataclasses import dataclass, replace
import gzip
import hashlib
import itertools
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import subprocess
import sys
import tempfile
import time

from performance.load_schedule import (
    BINDING_NATIVE_FIXTURES, BYTE_SIZES, DIFF, NATIVE_FIXTURES, PORTABLE_FIXTURES,
    RUST_NATIVE_FIXTURES,
)

DRIVER_DIRECTORY = Path(__file__).resolve().parent / "performance"

DEFAULT_WORKLOAD = DRIVER_DIRECTORY / "local-rust.json"
MAX_UDP_PAYLOAD = 65_507


def fixture_file(name):
    if name == "agent-diff":
        return "PLASMITE_BENCH_DIFF", DIFF.encode("utf-8")
    if name in BYTE_SIZES:
        return "PLASMITE_BENCH_BYTES", random.Random(20261123).randbytes(BYTE_SIZES[name])
    return None


def udp_supports_fixture(name):
    return name not in BYTE_SIZES or BYTE_SIZES[name] <= MAX_UDP_PAYLOAD


def binding_fixtures(build):
    return PORTABLE_FIXTURES if build.legacy else (*PORTABLE_FIXTURES, *BINDING_NATIVE_FIXTURES)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


@dataclass(frozen=True)
class Driver:
    command: tuple
    files: tuple
    environment: dict
    language: str
    write_transports: tuple = ("local",)
    read_transports: tuple = ("local",)
    fixtures: tuple = ("small-json",)

    def evidence(self):
        version = None
        if self.language != "rust":
            version = subprocess.check_output(
                [*self.command, "--version"], env=self.env(), text=True
            ).strip()
        return {
            "language": self.language,
            "transports": {"writer": self.write_transports, "reader": self.read_transports},
            "roles": ["writer", "reader"],
            "operation": "live",
            "consumption": "full",
            "fixtures": self.fixtures,
            "artifact_sha256": {str(path): digest(path) for path in self.files},
            "runtime": version,
        }

    def env(self):
        return {**os.environ, **self.environment} if self.environment else None


@dataclass(frozen=True)
class Build:
    name: str
    revision: str
    cli: Path
    drivers: dict
    pool_format: str
    legacy: bool
    batch: bool = False

    @classmethod
    def from_args(cls, values):
        name, revision, directory, pool_format = values
        directory = Path(directory).resolve()
        suffix = ".exe" if sys.platform == "win32" else ""
        rust = directory / f"examples/performance_driver{suffix}"
        cli = directory / f"plasmite{suffix}"
        version = subprocess.check_output([cli, "--version"], text=True).strip()
        legacy = version.split()[-1].startswith("1.")
        release = "legacy" if legacy else "current"
        drivers = {}
        if rust.is_file():
            fixtures = (*PORTABLE_FIXTURES, *RUST_NATIVE_FIXTURES) if legacy else (
                *PORTABLE_FIXTURES, *NATIVE_FIXTURES
            )
            drivers["rust"] = Driver((rust,), (rust,), {}, "rust", fixtures=fixtures)
        worker = DEFAULT_WORKLOAD.with_name("cli_driver.py")
        drivers["cli"] = Driver((sys.executable, "-B", worker, cli, release),
                                (worker, worker.with_name("load_schedule.py"), cli), {}, "cli",
                                ("local", "https", "udp"),
                                ("local", "https") if release == "legacy" else ("local", "https", "udp"),
                                fixtures=PORTABLE_FIXTURES)
        return cls(name, revision, cli, drivers, pool_format, legacy)

    def evidence(self):
        version = subprocess.check_output([self.cli, "--version"], text=True).strip()
        return {
            "name": self.name,
            "revision": self.revision,
            "cli_version": version,
            "cli_sha256": digest(self.cli),
            "pool_format": self.pool_format,
            "batch": self.batch,
            "drivers": {language: driver.evidence() for language, driver in self.drivers.items()},
        }


def attach_drivers(parser, builds, python_specs, node_specs, executable_specs):
    by_name = {build.name: build for build in builds}

    def add(name, driver):
        if name not in by_name or driver.language in by_name[name].drivers:
            parser.error(f"unknown build or duplicate driver: {name}/{driver.language}")
        by_name[name].drivers[driver.language] = driver

    def shared_libraries(directory):
        return tuple(sorted(path for pattern in ("libplasmite*.dylib", "libplasmite.so*", "plasmite*.dll")
                            for path in directory.glob(pattern)))

    for name, bindings, library in python_specs:
        package = Path(bindings).resolve() / "plasmite"
        library = Path(library).resolve()
        worker = DEFAULT_WORKLOAD.with_name("python_driver.py")
        files = (Path(sys.executable), worker, worker.with_name("load_schedule.py"),
                 *sorted(package.glob("*.py")),
                 *sorted(package.glob("_views_native.*")), *shared_libraries(library))
        if not (package / "__init__.py").is_file():
            parser.error(f"Python binding directory has no plasmite package: {bindings}")
        environment = {
            "PYTHONPATH": str(package.parent),
            "LD_LIBRARY_PATH": str(library),
            "DYLD_LIBRARY_PATH": str(library),
            "PATH": str(library) + os.pathsep + os.environ["PATH"],
        }
        if by_name[name].legacy:
            environment["PLASMITE_LIB_DIR"] = str(library)
        add(name, Driver((sys.executable, "-B", worker), files, environment,
                         "python", fixtures=binding_fixtures(by_name[name])))

    for name, executable, bindings in node_specs:
        executable = Path(executable).resolve()
        package = Path(bindings).resolve()
        worker = DEFAULT_WORKLOAD.with_name("node_driver.cjs")
        addons = sorted(package.glob("native/*/index.node"))
        if not addons:
            parser.error(f"Node binding directory has no native addon: {bindings}")
        files = (executable, worker, *sorted(package.glob("*.js")), *addons,
                 *(lib for addon in addons for lib in shared_libraries(addon.parent)))
        add(name, Driver((executable, worker), files, {"PLASMITE_NODE_BINDING": str(package)},
                         "node", fixtures=binding_fixtures(by_name[name])))

    for language, specifications in executable_specs.items():
        for name, executable, library in specifications:
            executable = Path(executable).resolve()
            library = Path(library).resolve()
            files = (executable, *shared_libraries(library))
            add(name, Driver((executable,), files, {
                "DYLD_LIBRARY_PATH": str(library),
                "LD_LIBRARY_PATH": str(library),
                "PATH": str(library) + os.pathsep + os.environ.get("PATH", ""),
            }, language, fixtures=binding_fixtures(by_name[name])))


def validate(workload):
    if workload.get("version") != 1 or workload.get("fixture") not in (*PORTABLE_FIXTURES, *NATIVE_FIXTURES):
        raise ValueError("choose workload version 1 and a supported fixture")
    for role in ("writers", "readers"):
        spec = workload[role]
        if spec["language"] not in {"rust", "python", "go", "c", "node", "cli"}:
            raise ValueError("choose a Rust, C, Node, Python, Go or CLI participant")
        if spec["transport"] not in {"local", "https", "udp"}:
            raise ValueError("choose a local, HTTPS or UDP transport")
        if not spec["counts"] or any(type(x) is not int or x <= 0 for x in spec["counts"]):
            raise ValueError("participant counts must be positive integers")
    if workload["readers"].get("consumption") != "full" or workload["readers"].get("tags"):
        raise ValueError("the pilot reader verifies every field in every message")
    burst = workload.get("burst", 1)
    if type(burst) is not int or burst < 1:
        raise ValueError("burst must be a positive number of messages per writer")
    if burst > 1 and (
        workload["writers"]["language"] != "rust" or workload["writers"]["transport"] != "local"
    ):
        raise ValueError("burst scheduling requires local Rust writers")
    rates = workload["rates"]
    if not rates or any(type(x) is not int or x <= 0 for x in rates):
        raise ValueError("offered rates must be positive integers")
    seconds = workload["seconds"]
    if type(seconds) is not int or seconds <= 0 or max(rates) * seconds > 10_000_000:
        raise ValueError("duration must be a positive whole second with at most 10 million arrivals")
    if workload["durability"] not in {"fast", "flush"}:
        raise ValueError("the pilot supports fast and flush durability")
    if workload["writers"]["transport"] == "udp" and workload["durability"] != "fast":
        raise ValueError("UDP sending does not support flush durability")
    quiet = workload["quiet_rate"]
    if type(quiet) is not int or not 0 < quiet < min(rates):
        raise ValueError("quiet rate must be positive and below all measured rates")


@dataclass
class Worker:
    process: subprocess.Popen
    ready: Path
    output: Path
    pool: str

    def start(self, epoch_ns):
        self.process.stdin.write(f"{epoch_ns}\n")
        self.process.stdin.close()

    def finish(self, deadline):
        if self.process.wait(timeout=max(0.1, deadline - time.monotonic())):
            raise RuntimeError(f"worker on {self.pool} exited with {self.process.returncode}")
        return json.loads(self.output.read_text())


def reap(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def start_worker(stack, driver, role, pool, label, *args, target=None, stop_by_pipe=False):
    ready = pool.with_name(f"{label}.ready")
    output = pool.with_name(f"{label}.json")
    process = subprocess.Popen(
        [*driver.command, role, target or pool, ready, output, *map(str, args)],
        env=driver.env(),
        stdin=subprocess.PIPE if role == "write" or stop_by_pipe else subprocess.DEVNULL,
        text=True,
    )
    stack.callback(reap, process)
    return Worker(process, ready, output, pool.stem)


def await_ready(workers):
    deadline = time.monotonic() + 15
    while not all(worker.ready.exists() for worker in workers):
        if any(worker.process.poll() is not None for worker in workers):
            raise RuntimeError("worker exited before becoming ready")
        if time.monotonic() >= deadline:
            raise TimeoutError("workers did not become ready")
        time.sleep(0.005)


def start_network(stack, cli, scratch, *, https, udp, udp_follow, shared_port=None,
                  network_host="127.0.0.1", enroll_local=True, dns_loopback=True):
    home = scratch / "home"
    access = {"HOME": str(home), "APPDATA": str(home), "XDG_CONFIG_HOME": str(home / ".config")}
    environment = {**os.environ, **access}
    ready = scratch / "server-ready"
    log_path = scratch / "server.log"
    pool_directory = scratch / "pools"
    pool_directory.mkdir()
    command = [cli, "--dir", pool_directory]
    port = shared_port or 0
    server_args = ["serve", "--bind", "127.0.0.1:0", "--remote-bind", f"{network_host}:{port}"]
    share_name = "localhost" if network_host == "127.0.0.1" and dns_loopback else network_host
    if https:
        server_args += ["--shared-address", f"https://{share_name}:{shared_port or 9743}"]
    if udp:
        server_args += [f"--udp={network_host}:0"]
    if udp_follow:
        server_args += ["--udp-follow"]
    help_text = subprocess.check_output([cli, "serve", "--help"], text=True)
    if "--ready-file" in help_text:
        server_args += ["--ready-file", str(ready)]
    else:
        # Published 1.x and archived 2.0 build fixtures use the old hook.
        environment["PLASMITE_SERVE_READY_FILE"] = str(ready)
    with log_path.open("w") as log:
        server = subprocess.Popen(
            [*command, *server_args], env=environment, stdout=log, stderr=log,
        )
    stack.callback(reap, server)
    deadline = time.monotonic() + 10
    while not ready.is_file():
        if server.poll() is not None or time.monotonic() >= deadline:
            detail = log_path.read_text(encoding="utf-8", errors="replace").strip()
            raise RuntimeError(f"loopback server did not become ready: {detail}")
        time.sleep(0.01)
    origins = {}
    if udp:
        match = re.search(rf"^UDP input: ({re.escape(network_host)}:[1-9][0-9]*) ",
                          log_path.read_text(), re.MULTILINE)
        if not match:
            raise RuntimeError("loopback server did not report its UDP port")
        origins["udp"] = f"udp://{match[1]}"
    if https:
        port = int(ready.read_text().strip().rsplit(":", 1)[1])
        origin = f"https://{share_name}:{port}"
        if enroll_local:
            invite = subprocess.check_output(
                [*command, "access", "invite", "load-runner", "--format", "json"],
                env=environment, text=True, timeout=10,
            )
            key = json.loads(invite)["access_key"]
            subprocess.run(
                [cli, "access", "connect", origin], env=environment, input=key + "\n", text=True,
                stdout=subprocess.DEVNULL, check=True, timeout=10,
            )
        origins["https"] = origin
    return origins, access, pool_directory, server


def create(build, path, size):
    options = []
    if build.pool_format == "plaintext":
        help_text = subprocess.check_output(
            [build.cli, "pool", "create", "--help"], text=True, timeout=10,
        )
        if "--text" in help_text:
            options.append("--text")
    subprocess.run([build.cli, "pool", "create", "--size", str(size), *options, path],
                   check=True, stdout=subprocess.DEVNULL, timeout=10)
    with path.open("rb") as pool:
        binary = pool.read(4) == b"PLSM"
    if binary != (build.pool_format == "binary"):
        raise ValueError(f"{build.name} did not create the requested {build.pool_format} pool")


def quantile(values, percentile):
    if not values:
        return None
    return sorted(values)[math.ceil(len(values) * percentile) - 1]


def summarize(writers, readers, expected, epoch_ns, seconds, warmups=0, datagram_send=False):
    due_by_id = {}
    queued_late = []
    queue_drop = 0
    produced = {}
    for writer in writers:
        for identifier, due, queued, admitted in writer["scheduled"]:
            if identifier in due_by_id:
                raise RuntimeError("writer scheduled the same arrival twice")
            due_by_id[identifier] = due
            queued_late.append(queued - due)
            queue_drop += not admitted
        receipts = ((identifier, None, started, submitted)
                    for identifier, started, submitted in writer["submitted"]) if datagram_send else writer["written"]
        for identifier, sequence, started, returned in receipts:
            if identifier in produced or identifier not in due_by_id:
                raise RuntimeError("unexpected writer receipt")
            produced[identifier] = (sequence, started, returned)
    if len(due_by_id) != expected or len(produced) + queue_drop != expected:
        raise RuntimeError("write accounting does not match the offered load")
    if not datagram_send and sorted(row[0] for row in produced.values()) != list(
        range(warmups + 1, warmups + len(produced) + 1)
    ):
        raise RuntimeError("committed sequences are not contiguous")

    reach_count = defaultdict(int)
    latest = {}
    misses = duplicates = reordered = 0
    reader_counts = []
    for reader in readers:
        highest = 0
        received = set()
        for identifier, sequence, seen in reader["verified"]:
            if sequence <= warmups:
                continue
            if identifier not in produced or (not datagram_send and produced[identifier][0] != sequence):
                raise RuntimeError("reader verified an unexpected message")
            if identifier in received:
                duplicates += 1
                continue
            reordered += sequence < highest
            highest = max(highest, sequence)
            received.add(identifier)
            reach_count[identifier] += 1
            latest[identifier] = max(latest.get(identifier, 0), seen)
        misses += len(produced) - len(received)
        reader_counts.append(len(received))
    latencies = [seen - due_by_id[identifier] for identifier, seen in latest.items()
                 if reach_count[identifier] == len(readers)]
    feed_latencies = [seen - produced[identifier][1] for identifier, seen in latest.items()
                      if reach_count[identifier] == len(readers)]
    last_event = max(
        epoch_ns + seconds * 1_000_000_000,
        max((row[2] for row in produced.values()), default=epoch_ns),
        max(latest.values(), default=epoch_ns),
    )
    duration = last_event - epoch_ns
    production_stats = ({
        "submitted_to_cli": len(produced),
        "missing_submitted_deliveries": misses,
        "submitted_to_cli_per_second": len(produced) * 1e9 / duration,
    } if datagram_send else {
        "committed": len(produced),
        "missed_committed_deliveries": misses,
        "committed_per_second": len(produced) * 1e9 / duration,
    })
    cpu_times = [row.get("cpu_ns") for row in (*writers, *readers)]
    if cpu_times and all(value is not None for value in cpu_times):
        production_stats["worker_cpu_ns"] = sum(cpu_times)
    return {
        **production_stats,
        "scheduled": expected,
        "queue_rejected": queue_drop,
        "verified_deliveries": sum(reader_counts),
        "verification_count_per_reader": reader_counts,
        "all_readers_verified": len(latencies),
        "duplicates": duplicates,
        "reordered": reordered,
        "reader_errors": [reader["error"] for reader in readers if reader["error"]],
        "fully_verified_per_second": len(latencies) * 1e9 / duration,
        "scheduled_to_last_reader_p95_ns": quantile(latencies, 0.95),
        "scheduled_to_last_reader_p99_ns": quantile(latencies, 0.99),
        "feed_start_to_last_reader_p50_ns": quantile(feed_latencies, 0.50),
        "feed_start_to_last_reader_p95_ns": quantile(feed_latencies, 0.95),
        "feed_start_to_last_reader_p99_ns": quantile(feed_latencies, 0.99),
        "generator_enqueue_late_p99_ns": quantile(queued_late, 0.99),
        "writer_start_late_p99_ns": quantile(
            [row[1] - due_by_id[identifier] for identifier, row in produced.items()], 0.99),
    }


def workload_clock(workload, windows_rust_monotonic=False):
    languages = {workload[role]["language"] for role in ("writers", "readers")}
    if windows_rust_monotonic:
        if sys.platform != "win32" or languages != {"rust"}:
            raise ValueError("the Windows monotonic clock requires Windows and two Rust roles")
        return "windows-qpc"
    if languages == {"cli"}:
        return "monotonic"
    return "wall-clock-anchored"


def check_windows_rust_clock(driver):
    # Sample between two Python reads to check both the driver capability
    # and the clock epoch before giving any writer its first deadline.
    before = time.perf_counter_ns()
    stamp = int(subprocess.check_output(
        [*driver.command, "--sample-windows-qpc"],
        stderr=subprocess.PIPE, text=True, timeout=10,
    ))
    after = time.perf_counter_ns()
    if not before <= stamp <= after:
        raise ValueError("Rust and Python monotonic clock samples do not agree")


def measure(build, workload, writer_count, reader_count, rate, layout, clock, temp_dir=None):
    seconds = workload["seconds"]
    writer_driver = build.drivers[workload["writers"]["language"]]
    reader_driver = build.drivers[workload["readers"]["language"]]
    writer_transport = workload["writers"]["transport"]
    reader_transport = workload["readers"]["transport"]
    transports = {writer_transport, reader_transport}
    datagram_send = writer_transport == "udp"
    datagram_read = reader_transport == "udp"
    with tempfile.TemporaryDirectory(prefix="plasmite-load-", dir=temp_dir) as scratch, ExitStack() as children:
        pool_directory = Path(scratch)
        fixture = {
            "PLASMITE_BENCH_FIXTURE": workload["fixture"],
            "PLASMITE_BENCH_BURST": str(workload.get("burst", 1)),
            "PLASMITE_BENCH_BATCH": "1" if build.batch else "0",
            "PLASMITE_BENCH_CLOCK": clock,
        }
        if source := fixture_file(workload["fixture"]):
            key, contents = source
            fixture_path = pool_directory / "fixture"
            fixture_path.write_bytes(contents)
            fixture[key] = str(fixture_path)
        writer_driver = replace(writer_driver, environment={**writer_driver.environment, **fixture})
        reader_driver = replace(reader_driver, environment={**reader_driver.environment, **fixture})
        origins = {}
        if transports != {"local"}:
            origins, access, pool_directory, _ = start_network(
                children, build.cli, pool_directory, https="https" in transports, udp="udp" in transports,
                udp_follow=datagram_read,
            )
            if writer_transport == "https":
                writer_driver = replace(writer_driver, environment={**writer_driver.environment, **access})
            if reader_transport == "https":
                reader_driver = replace(reader_driver, environment={**reader_driver.environment, **access})

        def target(path, transport):
            if transport == "local":
                # The 1.3 bindings distinguish paths from names with a slash.
                return path.as_posix()
            return f"{origins[transport]}/{path.stem}"

        assignment = [writer_count] if layout != "split" else [1] * writer_count
        pools = {}
        for i, writers in enumerate(assignment):
            name = f"active-{i}"
            # Distribute the remainder deterministically when rate divides unevenly.
            pool_rate = rate * writers // writer_count + int(layout == "split" and i < rate % writer_count)
            pools[name] = (writers, reader_count, pool_rate)
        if layout in {"neighbor", "split"}:
            pools["quiet"] = (1, 1, workload["quiet_rate"])
        writers = []
        readers = []
        warmups = {}
        for name, (writer_total, reader_total, pool_rate) in pools.items():
            path = pool_directory / f"{name}.plasmite"
            writer_target = target(path, writer_transport)
            reader_target = target(path, reader_transport)
            create(build, path, workload["pools"]["bytes"])
            warmups[name] = 0
            if reader_driver.language == "cli" and (writer_driver.language != "cli" or datagram_send):
                subprocess.run([*reader_driver.command, "warmup", path],
                               env=reader_driver.env(), check=True, timeout=10)
                warmups[name] = 1
            pool_writers = [
                start_worker(children, writer_driver, "write", path, f"{name}-w{index}",
                             index, writer_total, pool_rate, seconds, workload["durability"], target=writer_target)
                for index in range(writer_total)
            ]
            writers.extend(pool_writers)
            if writer_driver.language == "cli":
                # Wait for the warm-up receipt or the UDP sender notice before timing.
                await_ready(pool_writers)
                if not datagram_send:
                    warmups[name] = writer_total
            for index in range(reader_total):
                readers.append(start_worker(children, reader_driver, "read", path,
                                            f"{name}-r{index}", pool_rate * seconds, target=reader_target,
                                            stop_by_pipe=datagram_read))
        await_ready([*writers, *readers])
        now_ns = time.time_ns if clock == "wall-clock-anchored" else time.perf_counter_ns
        epoch_ns = now_ns() + 40_000_000
        deadline = time.monotonic() + seconds + 30
        for writer in writers:
            writer.start(epoch_ns)
        writer_results = [(writer.pool, writer.finish(deadline)) for writer in writers]
        if datagram_read or datagram_send:
            # Keep receiving during a fixed drain window. A datagram can arrive after later sends.
            time.sleep(1)
        if datagram_read:
            for reader in readers:
                reader.process.stdin.close()
        else:
            for name in pools:
                path = pool_directory / f"{name}.plasmite"
                finisher = [build.cli, "feed", path, '{"end":true}'] if datagram_send else [
                    *writer_driver.command, "finish", target(path, writer_transport),
                ]
                subprocess.run(finisher, env=writer_driver.env(), stdout=subprocess.DEVNULL,
                               check=True, timeout=10)
        reader_results = [(reader.pool, reader.finish(deadline)) for reader in readers]

        stats = {}
        for name, (_, _, pool_rate) in pools.items():
            writes = [rows for pool, rows in writer_results if pool == name]
            reads = [rows for pool, rows in reader_results if pool == name]
            stats[name] = summarize(writes, reads, pool_rate * seconds, epoch_ns, seconds,
                                    warmups[name], datagram_send)
        return {"pools": stats, "write_events": writer_results, "read_events": reader_results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workload", type=Path, default=DEFAULT_WORKLOAD)
    parser.add_argument("--build", nargs=4, metavar=("NAME", "REVISION", "RELEASE_DIR", "FORMAT"),
                        action="append", required=True)
    parser.add_argument("--batch-build", metavar="NAME", action="append", default=[],
                        help="exercise batched feeds and reads for this device-hub build")
    parser.add_argument("--windows-rust-monotonic", action="store_true",
                        help="use the shared Windows performance counter for a Rust-only workload")
    parser.add_argument("--python", nargs=3, metavar=("BUILD", "BINDINGS", "SDK_LIB"),
                        action="append", default=[])
    parser.add_argument("--go", nargs=3, metavar=("BUILD", "DRIVER", "SDK_LIB"),
                        action="append", default=[])
    parser.add_argument("--c", nargs=3, metavar=("BUILD", "DRIVER", "SDK_LIB"),
                        action="append", default=[])
    parser.add_argument("--node", nargs=3, metavar=("BUILD", "NODE", "BINDINGS"),
                        action="append", default=[])
    parser.add_argument("--host", required=True, help="physical or VM host and filesystem description")
    parser.add_argument("--output", type=Path, required=True, help="new gzip JSONL sample file")
    parser.add_argument("--temp-dir", type=Path, help="parent directory for temporary pool files")
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--layout", choices=["single", "neighbor", "split", "quiet"],
                        default="single")
    args = parser.parse_args()
    if args.repeat <= 0:
        parser.error("--repeat must be positive")
    workload = json.loads(args.workload.read_text())
    validate(workload)
    try:
        clock = workload_clock(workload, args.windows_rust_monotonic)
    except ValueError as error:
        parser.error(str(error))
    builds = [Build.from_args(values) for values in args.build]
    if len({build.name for build in builds}) != len(builds) or any(
        build.pool_format not in {"binary", "plaintext"} for build in builds
    ):
        parser.error("give each build a unique name and a binary or plaintext format")
    attach_drivers(parser, builds, args.python, args.node, {"go": args.go, "c": args.c})
    if args.batch_build:
        if (workload["fixture"] != "imu-native-bytes" or args.layout != "single"
                or not 2 <= workload.get("burst", 1) <= 1024
                or any(workload[role]["language"] != "rust" or workload[role]["transport"] != "local"
                       for role in ("writers", "readers"))):
            parser.error("batch builds require the local Rust device-hub workload")
        eligible = {build.name for build in builds if not build.legacy and "rust" in build.drivers}
        if not set(args.batch_build) <= eligible:
            parser.error("each batch build must name a configured 2.0 Rust driver")
        builds = [replace(build, batch=build.name in args.batch_build) for build in builds]
    if clock == "windows-qpc":
        for build in builds:
            try:
                check_windows_rust_clock(build.drivers["rust"])
            except (KeyError, ValueError, OSError, subprocess.SubprocessError) as error:
                parser.error(f"{build.name} cannot use the Windows monotonic clock: {error}")
    metadata = {build.name: build.evidence() for build in builds}
    required = [(role, workload[role]["language"], workload[role]["transport"])
                for role in ("writers", "readers")]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    if args.layout == "quiet":
        scenarios = [(1, 1, workload["quiet_rate"])]
    else:
        scenarios = list(itertools.product(workload["writers"]["counts"],
                                           workload["readers"]["counts"], workload["rates"]))
    source = fixture_file(workload["fixture"])
    fixture_evidence = {"size": len(source[1]), "sha256": hashlib.sha256(source[1]).hexdigest()} if source else None
    with gzip.open(args.output, "xt", encoding="utf-8") as output:
        output.write(json.dumps({"version": 1, "workload": workload, "builds": metadata,
                                 "fixture_content": fixture_evidence, "machine": platform.machine(), "os": platform.platform(),
                                 "host": args.host, "runner_python": platform.python_version(),
                                 "clock": clock}) + "\n")
        for repeat in range(args.repeat):
            random.Random(repeat).shuffle(scenarios)
            for writers, readers, rate in scenarios:
                order = builds if repeat % 2 == 0 else list(reversed(builds))
                for build in order:
                    missing = {language for _, language, _ in required} - build.drivers.keys()
                    unsupported = [(role, language, transport) for role, language, transport in required
                                   if language in build.drivers and transport not in (
                                       build.drivers[language].write_transports if role == "writers"
                                       else build.drivers[language].read_transports
                                   )]
                    unsupported_fixtures = sorted({
                        language for _, language, _ in required
                        if language in build.drivers and workload["fixture"] not in build.drivers[language].fixtures
                    })
                    if missing:
                        result = {"status": "missing_driver", "languages": sorted(missing)}
                    elif unsupported:
                        result = {"status": "unsupported", "role_language_transports": unsupported}
                    elif any(transport == "udp" for _, _, transport in required) and not udp_supports_fixture(workload["fixture"]):
                        result = {"status": "unsupported", "fixture": workload["fixture"],
                                  "reason": "fixture exceeds the UDP datagram limit"}
                    elif unsupported_fixtures:
                        result = {"status": "unsupported", "fixture": workload["fixture"],
                                  "languages": unsupported_fixtures}
                    else:
                        result = {"status": "measured",
                                  **measure(build, workload, writers, readers, rate, args.layout, clock, args.temp_dir)}
                    sample = {"build": build.name, "repeat": repeat, "writers": writers,
                              "readers_per_pool": readers, "offered_per_second": rate,
                              "layout": args.layout, "clock": clock, **result}
                    output.write(json.dumps(sample, separators=(",", ":")) + "\n")
                    output.flush()
                    print(build.name, writers, readers, rate, repeat,
                          json.dumps(result.get("pools", result), separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
