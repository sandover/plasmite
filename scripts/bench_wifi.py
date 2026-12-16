"""Compare live HTTPS and UDP round trips from one Mac clock through a Pi pool."""

import argparse
from contextlib import ExitStack
from dataclasses import replace
import json
import os
from pathlib import Path
import platform
import select
import shlex
import subprocess
import sys
import tempfile
import time

from bench_local_load import Build, await_ready, start_worker, summarize
from performance.cli_driver import WARMUP
from performance.load_schedule import fixture_payload


def cases(rounds):
    workloads = [("small-json", 100, 3), ("large-datagram-json", 5, 3)]
    for index in range(rounds):
        for fixture, rate, seconds in workloads:
            transports = ("https", "udp") if index % 2 == 0 else ("udp", "https")
            for transport in transports:
                yield f"{fixture}-{index + 1}-{transport}", index + 1, fixture, rate, seconds, transport


def measure(build, worker, origins, temp, case):
    name, round_number, fixture, rate, seconds, transport = case
    worker = replace(worker, environment={**worker.environment, "PLASMITE_BENCH_FIXTURE": fixture})
    udp = transport == "udp"
    https_target = f"{origins['https']}/{name}"
    target = f"{origins[transport]}/{name}"
    path = temp / f"{name}.plasmite"
    count = rate * seconds
    with ExitStack() as children:
        writer = start_worker(children, worker, "write", path, f"{name}-writer",
                              0, 1, rate, seconds, "fast", target=target)
        await_ready([writer])
        if udp:
            subprocess.run([*worker.command, "warmup", https_target],
                           env=worker.env(), check=True, timeout=10)
        reader = start_worker(children, worker, "read", path, f"{name}-reader", count,
                              target=target, stop_by_pipe=udp)
        await_ready([reader])
        epoch = time.perf_counter_ns() + 40_000_000
        deadline = time.monotonic() + seconds + 30
        writer.start(epoch)
        writes = writer.finish(deadline)
        if udp:
            time.sleep(1)
            reader.process.stdin.close()
        else:
            subprocess.run([*worker.command, "finish", https_target],
                           env=worker.env(), check=True, timeout=10)
        reads = reader.finish(deadline)
    stats = summarize([writes], [reads], count, epoch, seconds, 1, udp)
    # A separate retained read checks what reached the pool after timing ended.
    kept = subprocess.check_output([build.cli, "fetch", https_target, "--format", "json"],
                                   env=worker.env(), text=True, timeout=15)
    retained = []
    payload = fixture_payload(fixture)
    for line in kept.splitlines():
        row = json.loads(line)
        data = row["data"]
        if data in (WARMUP, {"end": True}):
            continue
        identifier = data["id"]
        if type(identifier) is not int or not 0 <= identifier < count or data != payload(identifier):
            raise ValueError(f"invalid retained data for ID {identifier}")
        retained.append((identifier, row["seq"]))
    if any(tuple(delivery[:2]) not in retained for delivery in reads["verified"]):
        raise ValueError("a verified follower delivery did not match retained data")
    produced = writes["submitted"] if udp else writes["written"]
    ids = {row[0] for row in produced}
    retained_ids = {row[0] for row in retained}
    if not retained_ids <= ids or (not udp and [row[:2] for row in produced] != [list(row) for row in retained]):
        raise ValueError("retained data did not match the writer trace")
    stats.update(retained=len(retained), distinct_retained=len(retained_ids),
                 submitted_ids_missing_from_pool=len(ids - retained_ids))
    return {"round": round_number, "fixture": fixture, "rate": rate, "seconds": seconds,
            "transport": transport, "epoch_ns": epoch, "statistics": stats,
            "write_events": writes, "read_events": reads, "retained": retained}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ssh", required=True, help="SSH destination on the private Wi-Fi LAN")
    parser.add_argument("--client-bin-dir", type=Path, required=True)
    parser.add_argument("--server-bin", required=True, help="absolute CLI path on the Pi")
    parser.add_argument("--client-revision", required=True)
    parser.add_argument("--server-revision", required=True)
    parser.add_argument("--rounds", type=int, choices=range(1, 7), default=3)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    trials = list(cases(args.rounds))
    build = Build.from_args(["wifi-client", args.client_revision, args.client_bin_dir, "plaintext"])
    setup = Path(__file__).with_name("performance") / "serve_wifi_benchmark.sh"
    # Send setup as an argument so SSH stdin can control the server lifetime.
    command = shlex.join(["bash", "-c", 'exec 3<&0; ' + setup.read_text(), "wifi",
                          args.server_bin, *(case[0] for case in trials)])
    with tempfile.TemporaryDirectory(prefix="plasmite-wifi-") as scratch, subprocess.Popen(
        ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "--", args.ssh, command],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    ) as server:
        try:
            if not select.select([server.stdout], [], [], 25)[0]:
                raise TimeoutError("Pi server did not report readiness")
            ready = json.loads(server.stdout.readline())
            key = ready.pop("access_key")
            origins = {protocol: ready.pop(protocol) for protocol in ("https", "udp")}
            access = {"HOME": scratch, "PLASMITE_BENCH_CLOCK": "monotonic"}
            worker = replace(build.drivers["cli"], environment=access)
            subprocess.run([build.cli, "access", "connect", origins["https"]], input=key + "\n",
                           text=True, env=worker.env(), stdout=subprocess.DEVNULL, check=True, timeout=10)
            evidence = {"clock": "Mac Python perf_counter_ns", "client_build": build.evidence(),
                        "client_os": platform.platform(), "client_model": subprocess.check_output(
                            ["sysctl", "-n", "hw.model"], text=True).strip(),
                        "server": {**ready, "revision": args.server_revision}, "trials": []}
            with args.output.open("x") as output:
                json.dump({**evidence, "kind": "setup"}, output)
                output.write("\n")
                output.flush()
                for case in trials:
                    trial = measure(build, worker, origins, Path(scratch), case)
                    json.dump({"kind": "trial", **trial}, output)
                    output.write("\n")
                    output.flush()
                    stats = trial["statistics"]
                    print(case[0], stats["verified_deliveries"], "/", stats["scheduled"], flush=True)
                    if stats["reader_errors"] or stats["queue_rejected"] or (
                        trial["transport"] == "https" and stats["all_readers_verified"] != stats["scheduled"]
                    ):
                        raise RuntimeError(f"trial accounting failed for {case[0]}")
        finally:
            server.stdin.close()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.terminate()
                server.wait(timeout=5)
    if server.returncode:
        raise RuntimeError(f"Pi server setup exited with {server.returncode}")


if __name__ == "__main__":
    main()
