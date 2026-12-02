"""Run on the LAN peer. Receive one setup request, then return checked timings."""

import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
from threading import Thread
from time import perf_counter_ns, sleep


PACE_NS = 100_000_000


def message(identifier):
    return {"id": identifier, "device": "roof", "reading": 21}


def call(cli, *args, environment, input=None):
    return subprocess.check_output([cli, *args], input=input, env=environment,
                                   text=True, encoding="utf-8", timeout=60)


def paced_ticks(count):
    deadline = perf_counter_ns() + 2 * PACE_NS
    for _ in range(count):
        sleep(max(0, deadline - perf_counter_ns()) / 1e9)
        yield perf_counter_ns()
        deadline += PACE_NS


def echo(link, count):
    replies = []

    def collect():
        for _ in range(count):
            if link.recv(1) != b"e":
                return
            replies.append(perf_counter_ns())

    receiving = Thread(target=collect, daemon=True)
    receiving.start()
    starts = []
    for began in paced_ticks(count):
        starts.append(began)
        link.sendall(b"e")
    receiving.join(timeout=10)
    if len(replies) != count:
        raise ValueError("incorrect or incomplete TCP echo")
    return {"samples_ns": [end - start for start, end in zip(starts, replies)]}


def delivery(options, env, link):
    transport, count = options["transport"], options["count"]
    cli = options["cli"]
    with tempfile.TemporaryFile(mode="w+t", encoding="utf-8") as receipts:
        writer = subprocess.Popen([cli, "feed", options["origin"] + "/live",
                                   "--format", "json", "--input-format", "json"],
                                  env=env, stdin=subprocess.PIPE, stdout=receipts, encoding="utf-8")
        acks = []

        def collect():
            with link.makefile("rb") as incoming:
                for line in incoming:
                    acks.append((int(line), perf_counter_ns()))

        receiving = Thread(target=collect, daemon=True)
        receiving.start()
        starts = {}
        try:
            # A line period longer than the 1.3 poll interval gives the
            # follower a chance to park again before each write.
            for identifier, began in enumerate(paced_ticks(count)):
                starts[identifier] = began
                writer.stdin.write(json.dumps(message(identifier)) + "\n")
                writer.stdin.flush()
            writer.stdin.close()
            if writer.wait(timeout=10):
                raise ValueError("LAN feed failed")
            limit = perf_counter_ns() + 600_000_000
            while len(acks) < count and perf_counter_ns() < limit:
                sleep(0.01)
            link.shutdown(socket.SHUT_RDWR)
            receiving.join(timeout=2)
        finally:
            if writer.poll() is None:
                writer.kill()
                writer.wait()
        receipts.seek(0)
        if transport == "https":
            sequences = [json.loads(line)["seq"] for line in receipts]
            if sequences != list(range(2, count + 2)):
                raise ValueError("LAN writer receipts do not match the trial")
        latencies = {}
        for identifier, finished in acks:
            if identifier not in starts or finished < starts[identifier]:
                raise ValueError("unexpected LAN acknowledgement")
            latencies.setdefault(identifier, finished - starts[identifier])
        if transport == "https" and len(latencies) != count:
            raise ValueError("HTTPS lost a committed message")
        return {"samples_ns": list(latencies.values()), "sent": count,
                "acks": [identifier for identifier, _ in acks]}


def main():
    request = json.loads(sys.stdin.readline())
    with tempfile.TemporaryDirectory(prefix="plasmite-lan-peer-") as scratch:
        environment = {**os.environ, "HOME": scratch, "APPDATA": scratch, "USERPROFILE": scratch,
                       "XDG_CONFIG_HOME": str(Path(scratch) / ".config")}
        for metric, options in request.items():
            if metric in {"echo", "https", "udp"}:
                if metric == "https":
                    call(options["cli"], "access", "connect", options["origin"],
                         input=options["access_key"] + "\n", environment=environment)
                with socket.create_connection((options["host"], options["port"]), timeout=10) as link:
                    if metric == "echo":
                        report = echo(link, options["count"])
                    else:
                        report = delivery(options, environment, link)
            else:
                call(options["cli"], "access", "connect", options["origin"],
                     input=options["access_key"] + "\n", environment=environment)
                began = perf_counter_ns()
                output = call(options["cli"], *options["args"], environment=environment)
                elapsed = perf_counter_ns() - began
                rows = [json.loads(line) for line in output.splitlines()]
                expected = list(range(options["first"], options["last"] + 1))
                if ([row["seq"] for row in rows] != expected or any(
                    row["data"] != message(row["seq"]) or row["meta"]["tags"] for row in rows
                )):
                    raise ValueError("LAN catch-up returned different history")
                report = {"samples_ns": [elapsed], "checked": len(rows)}
            print(json.dumps({"metric": metric, **report}), flush=True)


if __name__ == "__main__":
    main()
