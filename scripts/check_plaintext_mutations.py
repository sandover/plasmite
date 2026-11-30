#!/usr/bin/env python3
"""Run the standalone extractor against a reproducible damaged-pool corpus."""

import argparse
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile

from test_read_plaintext_pool import BODY, SCRIPT, U64_MAX, change_checked_body_length, pool


def write_seeds(directory):
    directory.mkdir(parents=True, exist_ok=True)
    pool(directory / "wrapped")
    pool(directory / "invalid-value", bodies=(BODY, b'{"meta":{"tags":[]},"data":{"bad":NaN}}'))
    pool(directory / "required-extension", requires=["unsupported/example"])
    oversized = directory / "oversized-length"
    pool(oversized)
    change_checked_body_length(oversized, U64_MAX)


def bounded_memory():
    import resource

    limit = 384 * 2**20
    resource.setrlimit(resource.RLIMIT_AS, (limit, limit))


def check(iterations):
    randomizer = random.Random(20261130)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        seeds = directory / "seeds"
        write_seeds(seeds)
        original = (seeds / "wrapped").read_bytes()
        guide = json.loads(original[:8192])
        ring = int(guide["ring_start"])
        # Put most mutations where the extractor reads instead of in the unused ring.
        spans = [(0, 8192), (8192, 16384), (16384, 16896),
                 (ring, ring + 384), (len(original) - 384, len(original))]
        candidate = directory / "mutated.plasmite"
        for index in range(iterations):
            damaged = bytearray(original)
            start, end = randomizer.choice(spans)
            at = randomizer.randrange(start, end)
            if index % 7 == 0:
                del damaged[at:]
            else:
                for position in range(at, min(end, at + randomizer.randint(1, 32))):
                    damaged[position] ^= randomizer.randint(1, 255)
            candidate.write_bytes(damaged)
            result = subprocess.run(
                [sys.executable, "-B", str(SCRIPT), str(candidate)],
                capture_output=True, timeout=3, check=False,
                preexec_fn=bounded_memory if sys.platform.startswith("linux") else None,
            )
            if result.returncode not in (0, 1, 2) or b"Traceback" in result.stderr:
                raise RuntimeError(f"extractor failed on mutation {index}: {result.stderr!r}")
            rows = [int(json.loads(line)["seq"]) for line in result.stdout.splitlines()]
            if rows != [U64_MAX - 1, U64_MAX][:len(rows)]:
                raise RuntimeError(f"extractor returned unverified sequences on mutation {index}: {rows}")
    print(f"Checked {iterations} mutated pools with the Python extractor.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--corpus", type=Path, help="write seed pools for cargo-fuzz")
    parser.add_argument("--iterations", type=int, default=256)
    args = parser.parse_args()
    if args.corpus:
        write_seeds(args.corpus)
    else:
        check(args.iterations)
