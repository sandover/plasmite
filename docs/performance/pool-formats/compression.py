#!/usr/bin/env python3
"""Measure verified backup and JSON-line compression on a plaintext build."""

import argparse
import base64
import hashlib
import json
import platform
import random
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
BLOCK = 16 * 1024


def run(*argv, data=None):
    return subprocess.run(argv, input=data, check=True, stdout=subprocess.PIPE).stdout


def digest(data):
    return hashlib.sha256(data).hexdigest()


def workloads(fixture_revision):
    readings = (
        {"id": index, "station": f"rack-{index % 20}", "temperature": 22 + index % 30 / 10}
        for index in range(24_000)
    )
    files = run("git", "-C", ROOT, "ls-tree", "-r", "--name-only", fixture_revision,
                "src").decode().splitlines()
    code = b"\n".join(
        run("git", "-C", ROOT, "show", f"{fixture_revision}:{name}")
        for name in files if name.endswith(".rs")
    )
    # Select overlapping blocks to represent successive prompts carrying code
    # from the same project. Vary the selection deterministically.
    sampler = random.Random(1313)
    prompt_offsets = [sampler.randrange(len(code) - BLOCK) for _ in range(300)]
    prompts = (
        {"id": index, "prompt": code[offset:offset + BLOCK].decode(errors="replace")}
        for index, offset in enumerate(prompt_offsets)
    )
    opaque = random.Random(2020)
    images = (
        {"id": index, "base64": base64.b64encode(opaque.randbytes(192 * 1024)).decode()}
        for index in range(36)
    )
    yield "small-json", readings
    yield "code-prompts", prompts
    yield "opaque-bytes-as-base64", images


def compressed(data):
    codecs = {
        "zstd-3": (["zstd", "-q", "-3", "-c"], ["zstd", "-q", "-dc"]),
        "gzip-6": (["gzip", "-n", "-6", "-c"], ["gzip", "-dc"]),
    }
    sizes = {}
    for name, (compress, decompress) in codecs.items():
        packed = run(*compress, data=data)
        if run(*decompress, data=packed) != data:
            raise ValueError(f"{name} changed the decoded bytes")
        sizes[name] = len(packed)
    return {"input_bytes": len(data), "sha256": digest(data), "compressed_bytes": sizes}


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("cli", type=Path)
    args.add_argument("build_revision")
    args.add_argument("fixture_revision")
    config = args.parse_args()
    cli = config.cli.resolve()
    gzip_version = subprocess.run(
        ["gzip", "--version"], check=True, text=True,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    ).stdout.splitlines()[0]
    result = {
        "platform": platform.platform(),
        "python": platform.python_version(),
        "zstd": run("zstd", "--version").decode().strip(),
        "gzip": gzip_version,
        "build_revision": config.build_revision,
        "fixture_revision": config.fixture_revision,
        "cli_sha256": digest(cli.read_bytes()),
        "pool_bytes": 4 * 1024 * 1024,
        "workloads": {},
    }
    with tempfile.TemporaryDirectory(prefix="plasmite-compression-") as scratch:
        for name, records in workloads(config.fixture_revision):
            expected = list(records)
            input_json = b"".join(
                json.dumps(record, separators=(",", ":")).encode() + b"\n"
                for record in expected
            )
            run(cli, "--dir", scratch, "pool", "create", name, "--text", "--size", "4M")
            receipts = run(cli, "--dir", scratch, "feed", name, data=input_json)
            if receipts.count(b"\n") != len(expected):
                raise ValueError(f"{name} failed to write every fixture")
            retained = run(cli, "--dir", scratch, "fetch", name, "--format", "json")
            actual = [json.loads(line) for line in retained.splitlines()]
            first = len(expected) - len(actual) + 1
            if not actual or any(
                message["seq"] != sequence or message["data"] != expected[sequence - 1]
                for sequence, message in enumerate(actual, start=first)
            ):
                raise ValueError(f"{name} failed to recover the expected retained messages")
            result["workloads"][name] = {
                "retained": len(actual),
                "backup": compressed((Path(scratch) / f"{name}.plasmite").read_bytes()),
                "json_lines": compressed(retained),
            }
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
