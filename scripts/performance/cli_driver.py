"""A live-load participant that keeps a public Plasmite CLI pipe open."""

from contextlib import contextmanager
import json
from pathlib import Path
import signal
import subprocess
import sys

from load_schedule import Clock, write_results

# Native readers also know this fixture. The runner omits untimed sequences.
WARMUP = {"device": "roof", "id": 9007199254740991, "reading": 21}


def feed_command(cli, path, durability):
    return [cli, "feed", path, "--format", "json", "--durability", durability]


@contextmanager
def open_pipe(command, *, writing=False):
    with subprocess.Popen(
        command, stdin=subprocess.PIPE if writing else subprocess.DEVNULL,
        stdout=subprocess.PIPE, text=True, encoding="utf-8",
    ) as process:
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


def next_message(process):
    line = process.stdout.readline()
    return json.loads(line) if line else None


def feed_through_pipe(cli, path, clock, ready, args):
    with open_pipe(feed_command(cli, path, args[4]), writing=True) as process:
        def feed(payload):
            process.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
            process.stdin.flush()
            message = next_message(process)
            if message is None or message["data"] != payload:
                raise ValueError(f"invalid CLI write receipt: {message!r}")
            return message["seq"]

        feed(WARMUP)
        first_receipt_ns = clock.now()
        result = write_results(feed, clock, ready, args[:4])
        process.stdin.close()
        if process.wait(timeout=5):
            raise RuntimeError(f"CLI feed exited with {process.returncode}")
        return result, first_receipt_ns


def follow_through_pipe(cli, legacy, path, clock, ready):
    lookback = "--tail" if legacy else "--last"
    command = [cli, "follow", path, "--format", "json", lookback, "1", "--timeout", "40s"]
    verified = []
    with open_pipe(command) as process:
        warmup = next_message(process)
        if warmup is None or warmup["data"] != WARMUP:
            raise ValueError(f"CLI follow did not read its warm-up message: {warmup!r}")
        first_receipt_ns = clock.now()
        ready.touch()
        while (message := next_message(process)) is not None:
            data = message["data"]
            if data == {"end": True}:
                return {"verified": verified, "error": ""}, first_receipt_ns
            identifier = data["id"]
            if type(identifier) is not int or data != {"device": "roof", "id": identifier, "reading": 21}:
                raise ValueError(f"invalid benchmark payload: {data!r}")
            verified.append((identifier, message["seq"], clock.now()))
        return {"verified": verified, "error": "CLI follow ended before sentinel"}, first_receipt_ns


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
    clock = Clock()
    started = clock.now()
    if role == "write":
        result, first_receipt_ns = feed_through_pipe(cli, path, clock, ready, args[2:])
    elif role == "read":
        result, first_receipt_ns = follow_through_pipe(cli, release == "legacy", path, clock, ready)
    else:
        raise ValueError(f"unknown role {role}")
    result["cli_start_to_first_warmup_receipt_ns"] = first_receipt_ns - started
    output.write_text(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    main()
