"""Throughput, capacity and quiet-reader measurements for the release scorecard."""

import argparse
from contextlib import ExitStack
from dataclasses import replace
import json
from pathlib import Path
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

import bench_local_load as load
from bench_retained_reads import file_hash
from performance.load_schedule import reading


HERE = Path(__file__).resolve().parent
WAIT_SECONDS = 10
BULK_BATCH = 64
RUST_SINGLE = "Rust one message at a time"
RUST_WRAP = "Rust pool size comparison"
RUST_BATCH = "Rust feed and follow in batches of 64"
CLI_PIPE = "CLI peak sustained pipe feed and follow"
IMAGE_FIXTURE = HERE / "fixtures" / "scorecard-image.json"


def png(profile):
    """Generate a fixed RGB image including valid PNG framing and CRCs."""
    width, height = profile["width"], profile["height"]
    source = random.Random(profile["seed"])
    scanlines = b"".join(b"\0" + source.randbytes(width * 3) for _ in range(height))

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(scanlines, level=0))
            + chunk(b"IEND", b""))


FIXTURE = HERE / "fixtures" / "scorecard-reading.json"
HANDOFF = HERE / "fixtures" / "scorecard-handoff.json"


def fixtures():
    small = FIXTURE.read_bytes().strip()
    value = json.loads(small)
    image = png(json.loads(IMAGE_FIXTURE.read_bytes()))
    return {
        "small JSON": ("json", small),
        "1 KiB JSON": ("json", json.dumps({**value, "detail": "x" * 960}, separators=(",", ":")).encode()),
        "16 KiB text": ("json", json.dumps({**value, "log": "0123456789abcdef" * 1024},
                                          separators=(",", ":")).encode()),
        "192 KiB PNG": ("bytes", image),
        "agent handoff": ("json", HANDOFF.read_bytes().strip()),
    }


def cli_json(build, *args):
    return json.loads(subprocess.check_output([build.cli, *args, "--format", "json"],
                                             timeout=15, text=True))


def capacity_trials(builds, directory, smoke, *, large_text=None):
    if large_text is None:
        cases = fixtures()
        sizes = (1 << 20,) if smoke else (1 << 20, 64 << 20)
    else:
        cases = {"256 KiB text": ("json", json.dumps({"id": 0, "log": large_text}, ensure_ascii=False).encode())}
        sizes = (8 << 20,)
    for number, (label, (kind, contents)) in enumerate(cases.items()):
        suffix = 'png' if kind == 'bytes' else 'json'
        fixture = directory / f'capacity-{label.lower().replace(" ", "-")}.{suffix}'
        fixture.write_bytes(contents)
        for size in sizes:
            for build in builds if number % 2 == 0 else reversed(builds):
                pool = directory / f"capacity-{number}-{size}-{build.name}.plasmite"
                load.create(build, pool, size)
                worker = build.drivers["rust"].command
                next_seq = 1
                step = max(2, size // (len(contents) + 192))
                while True:
                    limit = next_seq + step - 1
                    subprocess.run([*worker, "capacity-fill", pool.as_posix(), kind, fixture,
                                    str(next_seq), str(limit)], check=True, timeout=60)
                    bounds = cli_json(build, "pool", "info", pool)["bounds"]
                    if bounds["newest"] != limit:
                        raise ValueError("capacity trial lost a write")
                    if bounds["oldest"] > 1:
                        break
                    next_seq = limit + 1
                    step *= 2
                first = bounds["oldest"]
                subprocess.run([*worker, "capacity-check", pool.as_posix(), kind, fixture,
                                str(first), str(limit)], check=True, timeout=60)
                pool.unlink()
                yield {"label": label, "build": build.name, "pool_bytes": size,
                       "fixture": fixture.name, "fixture_bytes": len(contents), "sha256": file_hash(fixture),
                       "oldest": first, "newest": limit, "retained": limit - first + 1}


def bulk_trial(build, method, directory, count, *, source=None, pool_bytes=64 << 20):
    with tempfile.TemporaryDirectory(prefix="plasmite-bulk-", dir=directory) as scratch, ExitStack() as stack:
        pool = Path(scratch) / "bulk.plasmite"
        load.create(build, pool, pool_bytes)
        cli = build.drivers["cli"]
        if method == CLI_PIPE:
            subprocess.run([*cli.command, "warmup", pool], check=True, timeout=10)
            first = 2
        else:
            first = 1
        driver = cli if method == CLI_PIPE else build.drivers["rust"]
        batch = method == RUST_BATCH
        if batch:
            driver = replace(driver, environment={**driver.environment, "PLASMITE_BENCH_BATCH": "1"})
        reader = load.start_worker(stack, driver, "read", pool, "reader", count, target=pool.as_posix())
        load.await_ready([reader])
        last = first + count - 1
        writer_cpu = None
        began = time.time_ns()
        if method == CLI_PIPE:
            command = [build.cli, "feed", pool, "--format", "json", "--input-format", "json"]
            receipts = subprocess.run(command, input=source.read_bytes(), stdout=subprocess.PIPE,
                                      check=True, timeout=60).stdout
        else:
            action = "bulk-fill" if method == RUST_WRAP else "capacity-fill"
            command = [*driver.command, action, pool.as_posix(), "json", FIXTURE, str(first), str(last)]
            if batch:
                command.append(str(BULK_BATCH))
            if method == RUST_WRAP:
                writer_cpu = json.loads(subprocess.check_output(command, timeout=60))["cpu_ns"]
            else:
                subprocess.run(command, check=True, timeout=60)
        feed_finished = time.time_ns()
        subprocess.run([*cli.command, "finish", pool], check=True, timeout=10)
        observed = reader.finish(time.monotonic() + 15)
        # The reader timestamps each full check. The sentinel is outside the timed work.
        verified = observed["verified"]
        if len(verified) > count or any(item != i or seq != i
                                        for i, (item, seq, _) in enumerate(verified, first)):
            raise ValueError("bulk reader returned a wrong or out-of-order message")
        if method == RUST_WRAP:
            bounds = cli_json(build, "pool", "info", pool)["bounds"]
            wrapped = bounds["oldest"] > 1
            if bounds["newest"] != last + 1 or wrapped != (pool_bytes == 1 << 20):
                raise ValueError(f"unexpected retained range for {pool_bytes} bytes: {bounds}")
        if observed["error"] or len(verified) != count:
            if method == RUST_WRAP:
                return {"verified": len(verified), "missed": count - len(verified), "bounds": bounds,
                        "reason": observed["error"] or "incomplete delivery"}
            raise ValueError("bulk reader did not check every expected message")
        if method == CLI_PIPE:
            if [json.loads(line)["seq"] for line in receipts.splitlines()] != list(range(first, last + 1)):
                raise ValueError("CLI bulk feed did not acknowledge every expected sequence")
        checked = max(event[2] for event in verified)
        elapsed = max(feed_finished, checked) - began
        if elapsed <= 0:
            raise ValueError("bulk clock did not advance")
        result = {"verified": count, "elapsed_ns": elapsed,
                  "feed_elapsed_ns": feed_finished - began, "reader_elapsed_ns": checked - began,
                  "reader_cpu_ns": observed.get("cpu_ns"),
                  "first_seq": first, "last_seq": last}
        if method == RUST_WRAP:
            result.update(writer_cpu_ns=writer_cpu, missed=0, bounds=bounds)
        return result


def wrap_trials(builds, rounds, smoke, directory):
    count = 8192 if smoke else 100_000
    fixture_hash = file_hash(FIXTURE)
    for index in range(rounds):
        for build in builds if index % 2 == 0 else reversed(builds):
            for mib in ((1, 64) if index % 2 == 0 else (64, 1)):
                trial = bulk_trial(build, RUST_WRAP, directory, count, pool_bytes=mib << 20)
                yield {"build": build.name, "round": index, "pool_bytes": mib << 20,
                       "fixture_sha256": fixture_hash, "sent": count, **trial}


def bulk_trials(builds, rounds, smoke, directory):
    count = 50 if smoke else 100_000
    with tempfile.TemporaryDirectory(prefix="plasmite-bulk-fixture-", dir=directory) as scratch:
        source = Path(scratch) / "messages.jsonl"
        with source.open("w", encoding="utf-8") as stream:
            for sequence in range(2, count + 2):
                stream.write(json.dumps(reading(sequence), separators=(",", ":")) + "\n")
        for method in (RUST_SINGLE, RUST_BATCH, CLI_PIPE):
            for index in range(rounds):
                for build in builds if index % 2 == 0 else reversed(builds):
                    trial = {"build": build.name, "method": method, "round": index,
                             "fixture_sha256": file_hash(source if method == CLI_PIPE else FIXTURE)}
                    if method == RUST_BATCH and build.pool_format == "binary":
                        yield {**trial, "reason": "1.x has no Rust batch API"}
                        continue
                    yield {**trial, **bulk_trial(build, method, source.parent, count, source=source)}


def cpu_readers(psutil, workers, surface):
    processes = [psutil.Process(worker.process.pid) for worker in workers]
    if surface == "cli":
        children = [process.children() for process in processes]
        if any(len(group) != 1 for group in children):
            raise ValueError("cannot identify the waiting CLI process")
        processes = [group[0] for group in children]
    return processes


def cpu_ns(process):
    cpu = process.cpu_times()
    return round((cpu.user + cpu.system) * 1e9)


def idle_trial(build, surface, readers, duration, directory):
    import psutil

    with tempfile.TemporaryDirectory(prefix="plasmite-idle-", dir=directory) as scratch, ExitStack() as stack:
        pool = Path(scratch) / "quiet.plasmite"
        load.create(build, pool, 1 << 20)
        cli = build.drivers["cli"]
        if surface == "cli":
            subprocess.run([*cli.command, "warmup", pool], check=True, timeout=10)
        driver = build.drivers[surface]
        workers = [
            load.start_worker(stack, driver, "read", pool, f"reader-{index}", 1, target=pool.as_posix())
            for index in range(readers)
        ]
        load.await_ready(workers)
        processes = cpu_readers(psutil, workers, surface)
        time.sleep(0.2)
        began = time.perf_counter_ns()
        before = [cpu_ns(process) for process in processes]
        time.sleep(duration)
        after = [cpu_ns(process) for process in processes]
        elapsed = time.perf_counter_ns() - began
        receipt = cli_json(build, "feed", pool, json.dumps(reading(0)))
        subprocess.run([*cli.command, "finish", pool], check=True, timeout=10)
        deadline = time.monotonic() + 10
        for worker in workers:
            record = worker.finish(deadline)
            if record["error"] or [event[:2] for event in record["verified"]] != [[0, receipt["seq"]]]:
                raise ValueError(f"quiet reader failed the wake check: {record}")
        samples = [end - start for start, end in zip(before, after, strict=True)]
        if min(samples) < 0:
            raise ValueError("reader CPU counter went backwards")
        return {"elapsed_ns": elapsed, "reader_cpu_ns": samples,
                "core_percent_per_reader": sum(samples) * 100 / (elapsed * readers),
                "core_percent_total": sum(samples) * 100 / elapsed}


def idle_trials(builds, inputs, rounds, smoke, unavailable, directory):
    node = shutil.which("node")
    for build, source in zip(builds, inputs, strict=True):
        load.attach_drivers(
            argparse.ArgumentParser(), [build],
            [(build.name, source.paths[2], source.root)] if (build.name, "python") not in unavailable else [],
            [(build.name, node, source.paths[3])] if (build.name, "node") not in unavailable else [],
            {},
        )
    for surface in ("cli", "python", "node"):
        for readers in ((1,) if smoke else (1, 16)):
            for index in range(rounds):
                for build in builds if index % 2 == 0 else reversed(builds):
                    trial = {"build": build.name, "surface": surface, "readers": readers, "round": index}
                    reason = unavailable.get((build.name, surface))
                    if reason:
                        yield {**trial, "reason": reason}
                        continue
                    yield {**trial, **idle_trial(build, surface, readers, 0.5 if smoke else WAIT_SECONDS, directory)}
