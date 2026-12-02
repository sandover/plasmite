"""Measure checked tag-filtered waits and paced large text on a local pool."""

from contextlib import ExitStack
import json
import os
from pathlib import Path
from queue import Empty, Queue
import shutil
from statistics import median, quantiles
import subprocess
import sys
import tempfile
from threading import Thread
from time import perf_counter_ns, sleep

from bench_plain_loop import Build, FIXTURES, encode
from bench_retained_reads import child, object_line, payload
from performance.scorecard_scenarios import HANDOFF, cli_json, cpu_ns


MATCH = "answer:41"
MATCH_TAGS = ("handoff", MATCH)
HANDOFF_DATA = json.loads(HANDOFF.read_bytes())


def data_for(identifier, large):
    if large:
        return payload(identifier, FIXTURES["text256k"][0])
    return {**HANDOFF_DATA, "id": identifier}


def envelope(identifier, large):
    tags = () if large else MATCH_TAGS if identifier % 10 == 0 else ("handoff", "answer:42")
    return {"seq": 1, "time": "2026-01-01T00:00:00Z", "meta": {"tags": tags},
            "data": data_for(identifier, large)}


def check_message(message, identifier, sequence, large):
    expected = envelope(identifier, large)
    if (message["seq"] != sequence or message["data"] != expected["data"]
            or tuple(message["meta"]["tags"]) != expected["meta"]["tags"]):
        raise ValueError(f"waiting reader received unexpected message at sequence {sequence}")


def python_reader(version, pool_path, tag):
    import plasmite

    path = Path(pool_path)
    legacy = version == "legacy"
    with plasmite.Client(str(path.parent)) as client:
        open_pool = client.open_pool if legacy else client.open
        with open_pool(path.as_posix()) as pool:
            reader = (pool.tail(since_seq=1, tags=[tag], error_on_gap=True) if legacy else
                      pool.follow(since="oldest", tags=[tag]))
            try:
                for message in reader:
                    print(encode({"seq": message.seq, "meta": {"tags": list(message.tags)},
                                  "data": message.data}), flush=True)
            finally:
                reader.close()


def reader_command(build, pool, surface, large):
    if surface == "python":
        return [sys.executable, "-B", Path(__file__), "_read", build.api, pool, MATCH]
    if surface == "node":
        return [shutil.which("node"), Path(__file__).with_name("scorecard_tag_reader.cjs"),
                build.api, pool, build.node, MATCH]
    lookback = "--tail" if build.legacy else "--last"
    command = [build.cli, "follow", pool, lookback, "1", "--format", "json"]
    return command if large else [*command, "--tag", MATCH]


def write_message(writer, identifier, sequence, large):
    writer.stdin.write(encode(envelope(identifier, large)) + "\n")
    writer.stdin.flush()
    if object_line(writer)["seq"] != sequence:
        raise ValueError("paced feed acknowledged the wrong sequence")


def drain(reader, expected, results, large):
    try:
        reads = []
        for identifier in expected:
            check_message(object_line(reader), identifier, identifier + 1, large)
            reads.append(perf_counter_ns())
        results.put(reads)
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        results.put(error)


def paced(build, pool, directory, surfaces, large, count):
    import psutil

    environment = build.env(directory)
    environment["PYTHONPATH"] += os.pathsep + str(Path(__file__).resolve().parents[1])
    subprocess.run([build.cli, "pool", "create", pool, "--size", "8M" if large else "1M"],
                   stdout=subprocess.DEVNULL, env=environment, check=True, timeout=10)
    expected = list(range(1 if large else 10, count + 1, 1 if large else 10))
    with ExitStack() as stack:
        writer = stack.enter_context(child(build.feed(pool, ()), env=environment, stdin=subprocess.PIPE))
        write_message(writer, 0, 1, large)
        readers = {}
        for surface in surfaces:
            reader = stack.enter_context(child(reader_command(build, pool, surface, large), env=environment))
            check_message(object_line(reader), 0, 1, large)
            results = Queue()
            Thread(target=drain, args=(reader, expected, results, large), daemon=True).start()
            readers[surface] = (psutil.Process(reader.pid), results)
        # Let all readers finish the warm-up before sampling CPU or sending data.
        sleep(0.1)
        before = {label: cpu_ns(process) for label, (process, _) in readers.items()}
        start = perf_counter_ns()
        sent = []
        for identifier in range(1, count + 1):
            deadline = start + identifier * 200_000_000
            sleep(max(0, (deadline - perf_counter_ns()) / 1e9))
            sent.append(perf_counter_ns())
            write_message(writer, identifier, identifier + 1, large)
        for surface, (process, results) in readers.items():
            try:
                arrivals = results.get(timeout=10)
            except Empty as error:
                raise ValueError(f"{surface} did not deliver every matching message") from error
            if isinstance(arrivals, Exception):
                raise arrivals
            finished = perf_counter_ns()
            yield {"surface": surface, "latency_ns": [arrival - sent[n - 1] for n, arrival in
                                                     zip(expected, arrivals, strict=True)],
                   "cpu_ns": cpu_ns(process) - before[surface], "elapsed_ns": finished - start}


def fetch_tail(build, directory, smoke):
    pool = directory / "history.plasmite"
    environment = build.env(directory)
    subprocess.run([build.cli, "pool", "create", pool, "--size", "1M"],
                   stdout=subprocess.DEVNULL, env=environment, check=True, timeout=10)
    count = 200 if smoke else 6_000
    fixture = "".join(encode(envelope(n, False)) + "\n" for n in range(count)).encode()
    subprocess.run(build.feed(pool, ()), input=fixture, stdout=subprocess.DEVNULL,
                   env=environment, check=True, timeout=30)
    bounds = cli_json(build, "pool", "info", pool)["bounds"]
    if bounds["newest"] != count or (not smoke and bounds["oldest"] <= 1):
        raise ValueError("tag fetch did not fill the expected pool")
    if bounds["oldest"] > count - 199:
        raise ValueError("tag fetch lost part of its requested window")
    if build.legacy:
        command = [build.cli, "follow", pool, "--no-follow", "--tail", "200"]
    else:
        command = [build.cli, "fetch", pool, "--last", "200"]
    start = perf_counter_ns()
    with child([*command, "--format", "json", "--tag", MATCH], env=environment) as reader:
        for identifier in range(count - 200, count, 10):
            check_message(object_line(reader), identifier, identifier + 1, False)
        if reader.stdout.readline() or reader.wait(timeout=5):
            raise ValueError("tag fetch did not end after its 20 verified messages")
    return perf_counter_ns() - start


def trials(inputs, args, output, large):
    unavailable = {(label, surface): reason for label, surface, reason in args.unavailable}
    builds = [Build.from_args((info.revision, *info.paths)) for info in inputs]
    for index in range(args.rounds):
        order = list(zip(inputs, builds, strict=True))
        for info, build in order if index % 2 == 0 else reversed(order):
            labels = ("cli",) if large else ("cli", "python", "node")
            available = []
            for label in labels:
                reason = unavailable.get((info.label, label))
                if reason:
                    yield {"build": info.label, "round": index, "surface": label, "reason": reason}
                else:
                    available.append(label)
            with tempfile.TemporaryDirectory(prefix="plasmite-paced-", dir=output) as scratch:
                directory = Path(scratch)
                count = (3 if large else 10) if args.smoke else (30 if large else 50)
                for result in paced(build, directory / "live.plasmite", directory, available, large, count):
                    samples = result["latency_ns"]
                    if min(samples) <= 0:
                        raise ValueError("paced delivery clock did not advance")
                    yield {"build": info.label, "round": index, **result, "p50_ns": median(samples),
                           "p95_ns": quantiles(samples, n=100, method="inclusive")[94] if len(samples) > 1 else samples[0]}
                if not large:
                    yield {"build": info.label, "round": index, "fetch_ns": fetch_tail(build, directory, args.smoke)}


if __name__ == "__main__":
    if sys.argv[1] != "_read":
        raise SystemExit("Use bench_scorecard.py to run the workload")
    python_reader(*sys.argv[2:])
