"""Check retained plaintext records after writer process crashes on a running system.

Usage: python3 scripts/check_plaintext_process_recovery.py /path/to/plasmite
"""

import json
import os
import random
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if len(sys.argv) != 2:
    sys.exit(__doc__)

binary = sys.argv[1]
jitter = random.Random(42)
rounds = 24


def rows(output):
    return [json.loads(line) for line in output.splitlines()]


with tempfile.TemporaryDirectory(prefix="plasmite-process-kill-") as directory:
    base = [binary, "--dir", directory, "--format", "json"]
    subprocess.run(base + ["pool", "create", "--size", "64K", "stress"],
                   check=True, capture_output=True, timeout=5)
    highest = 0
    for round_no in range(rounds):
        receipts = {}
        victim_index = round_no % 3
        with tempfile.TemporaryDirectory(dir=directory) as lane:
            processes = []
            logs = []
            try:
                for writer in range(3):
                    Path(lane, f"{writer}.input").write_text("".join(json.dumps({
                        "writer": writer, "iteration": round_no, "ordinal": i, "text": "λ" * 128
                    }) + "\n" for i in range(512)), encoding="utf-8")
                for writer in range(3):
                    inputs = Path(lane, f"{writer}.input")
                    with inputs.open("rb") as source, Path(lane, f"{writer}.out").open("wb") as out:
                        processes.append(subprocess.Popen(
                            base + ["feed", "-i", "json", "stress"],
                            stdin=subprocess.PIPE if writer == victim_index else source,
                            stdout=out, stderr=subprocess.PIPE
                        ))
                    logs.append(Path(lane, f"{writer}.out"))
                victim = processes[victim_index]
                # Keep the victim's pipe open so a fast writer cannot exit
                # before the test can kill it.
                with Path(lane, f"{victim_index}.input").open("rb") as source:
                    victim.stdin.write(b"".join(source.readline() for _ in range(64)))
                    victim.stdin.flush()
                deadline = time.monotonic() + 5
                while not logs[victim_index].stat().st_size:
                    if victim.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError("target writer stopped producing")
                    time.sleep(0.0001)
                time.sleep(jitter.uniform(0, 0.0007))
                if victim.poll() is None:
                    victim.kill()
                for writer, proc in enumerate(processes):
                    _, error = proc.communicate(timeout=10)
                    killed = 1 if os.name == "nt" else -signal.SIGKILL
                    expected = killed if proc is victim else 0
                    assert proc.returncode == expected, (round_no, proc.returncode, error.decode())
                    output = logs[writer].read_bytes()
                    # A killed writer can leave an incomplete receipt on stdout.
                    messages = rows(output[:output.rfind(b"\n") + 1])
                    assert len(messages) < 512 if proc is victim else len(messages) == 512
                    for ordinal, receipt in enumerate(messages):
                        seq = receipt["seq"]
                        assert seq > highest and seq not in receipts
                        receipts[seq] = {
                            "seq": seq, "time": receipt["time"], "meta": {"tags": []},
                            "data": {
                                "writer": writer, "iteration": round_no,
                                "ordinal": ordinal, "text": "λ" * 128,
                            },
                        }
            finally:
                for proc in processes:
                    if proc.poll() is None:
                        proc.kill()
                        proc.communicate(timeout=5)
        fetched = rows(subprocess.check_output(
            base + ["fetch", "--since", "oldest", "stress"], timeout=5
        ))
        seqs = [m["seq"] for m in fetched]
        assert seqs == list(range(seqs[0], seqs[-1] + 1))
        assert seqs[-1] >= max(receipts)
        by_seq = {m["seq"]: m for m in fetched}
        assert all(by_seq.get(seq) == m for seq, m in receipts.items() if seq >= seqs[0])
        highest = seqs[-1]
    print(
        f"{rounds} killed writers, {rounds * 2} completed writers, "
        f"{highest} published sequences. Retained receipts matched after each reopen."
    )
