"""A live-load participant that keeps a public Plasmite CLI pipe open."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
from threading import Event, Thread

from load_schedule import Clock, reading, write_results

# Native readers also know this fixture. The runner omits untimed sequences.
WARMUP = {"device": "roof", "id": 9007199254740991, "reading": 21}
DIFF = (
    "diff --git a/service/checks.py b/service/checks.py\n"
    "--- a/service/checks.py\n+++ b/service/checks.py\n" +
    "".join(
        f"@@ -{line},2 +{line},2 @@ def check_{line}(record):\n"
        f"-    return record.status == 'ready' and record.code == {line}\n"
        f"+    return record.enabled and record.status == 'ready' and record.code == {line}\n"
        for line in range(40, 3240, 20)
    )
)[:16 * 1024]


def agent_diff(identifier):
    return {"id": identifier, "path": "service/checks.py", "diff": DIFF}


def feed_command(cli, path, durability):
    return [cli, "feed", path, "--format", "json", "--durability", durability]


@contextmanager
def open_pipe(command, *, writing=False, datagram_send=False):
    with subprocess.Popen(
        command, stdin=subprocess.PIPE if writing else subprocess.DEVNULL,
        stdout=subprocess.DEVNULL if datagram_send else subprocess.PIPE,
        stderr=subprocess.PIPE if datagram_send else None, text=True, encoding="utf-8",
    ) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=1)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def next_message(process):
    line = process.stdout.readline()
    return json.loads(line) if line else None


def feed_through_pipe(cli, path, clock, ready, args, payload):
    datagram_send = path.startswith("udp://")
    with open_pipe(feed_command(cli, path, args[4]), writing=True, datagram_send=datagram_send) as process:
        def feed(payload):
            process.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
            process.stdin.flush()
            if datagram_send:
                return None
            message = next_message(process)
            if message is None or message["data"] != payload:
                raise ValueError(f"invalid CLI write receipt: {message!r}")
            return message["seq"]

        if datagram_send:
            # This notice says the sender is ready. It acknowledges no datagram.
            line = process.stderr.readline()
            if not line or json.loads(line).get("notice", {}).get("kind") != "udp-send":
                raise ValueError(f"UDP sender did not become ready: {line!r}")
            startup_key = "cli_start_to_send_notice_ns"
        else:
            feed(WARMUP)
            startup_key = "cli_start_to_first_warmup_receipt_ns"
        started_ns = clock.now()
        result = write_results(feed, clock, ready, args[:4], payload)
        process.stdin.close()
        if process.wait(timeout=5):
            detail = process.stderr.read() if datagram_send else ""
            raise RuntimeError(f"CLI feed exited with {process.returncode}: {detail}")
        if datagram_send:
            result["submitted"] = [(identifier, started, submitted)
                                   for identifier, _, started, submitted in result.pop("written")]
        return result, startup_key, started_ns


def follow_through_pipe(cli, legacy, path, clock, ready, payload):
    lookback = "--tail" if legacy else "--last"
    datagram_read = path.startswith("udp://")
    command = [cli, "follow", path, "--format", "json", lookback, "1"]
    if not datagram_read:
        command += ["--timeout", "40s"]
    verified = []
    with open_pipe(command) as process:
        warmup = next_message(process)
        if warmup is None or warmup["data"] != WARMUP:
            raise ValueError(f"CLI follow did not read its warm-up message: {warmup!r}")
        first_receipt_ns = clock.now()
        stopping = Event()
        if datagram_read:
            def stop_when_requested():
                sys.stdin.read()
                stopping.set()
                if process.poll() is None:
                    process.terminate()

            Thread(target=stop_when_requested, daemon=True).start()
        ready.touch()
        error = ""
        while (message := next_message(process)) is not None:
            data = message["data"]
            if data == WARMUP and datagram_read:
                continue
            if data == {"end": True}:
                break
            identifier = data["id"]
            if type(identifier) is not int or data != payload(identifier):
                raise ValueError(f"invalid benchmark payload: {data!r}")
            verified.append((identifier, message["seq"], clock.now()))
        else:
            if not stopping.is_set():
                error = "CLI follow ended before the observation window closed"
        return {"verified": verified, "error": error}, "cli_start_to_first_warmup_receipt_ns", first_receipt_ns


def terminate(_signal, _frame):
    raise SystemExit(1)


def main():
    cli, release, role, *args = sys.argv[1:]
    if role == "--version":
        subprocess.run([cli, "--version"], check=True)
        return
    path, *args = args
    if role in {"finish", "warmup"}:
        payload = {"end": True} if role == "finish" else WARMUP
        subprocess.run(
            [*feed_command(cli, path, "fast"), json.dumps(payload)],
            stdout=subprocess.DEVNULL, check=True, timeout=5,
        )
        return

    signal.signal(signal.SIGTERM, terminate)
    ready, output = map(Path, args[:2])
    fixture = os.environ.get("PLASMITE_BENCH_FIXTURE", "small-json")
    payload = {"small-json": reading, "agent-diff": agent_diff}[fixture]
    clock = Clock()
    started = clock.now()
    if role == "write":
        result, startup_key, first_receipt_ns = feed_through_pipe(cli, path, clock, ready, args[2:], payload)
    elif role == "read":
        result, startup_key, first_receipt_ns = follow_through_pipe(cli, release == "legacy", path, clock, ready, payload)
    else:
        raise ValueError(f"unknown role {role}")
    result[startup_key] = first_receipt_ns - started
    output.write_text(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
