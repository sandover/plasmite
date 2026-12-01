#!/usr/bin/env python3
"""Schedule the native x64 watcher comparison and keep each finished trial."""

import argparse
from dataclasses import asdict, dataclass
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys


HERE = Path(__file__).resolve().parent
CONNECTIONS = ("shared-h2", "separate-h1")
REQUESTS = ("feed", "fetch", "mcp_info")


@dataclass(frozen=True)
class Case:
    group: str
    connections: str
    build: str
    pools: int
    events: int
    http_follows: int = 0
    mcp_follows: int = 0
    rate: int = 20
    repeat: int = 1
    seconds: int = 4
    controls: int = 12
    idle_seconds: int = 2
    stall: bool = False

    @property
    def name(self):
        return (
            f"{self.group}-{self.connections}-{self.build}-"
            f"{self.pools}p-{self.events}e-{self.http_follows}h-"
            f"{self.mcp_follows}m-{self.rate}r-{self.repeat}"
        )

    def arguments(self):
        flags = [
            "--https", "--connections", self.connections,
            "--events", str(self.events), "--http-follows", str(self.http_follows),
            "--mcp-follows", str(self.mcp_follows), "--pools", str(self.pools),
            "--rates", str(self.rate), "--seconds", str(self.seconds),
            "--controls", str(self.controls), "--idle-seconds", str(self.idle_seconds),
            "--idle-settle-seconds", "2", "--drain-seconds", "2",
        ]
        if self.stall:
            flags.append("--stall")
        if self.build == "baseline":
            flags.append("--legacy-pool-routes")
        return flags


def cases():
    builds = ("baseline", "candidate")
    for connections in CONNECTIONS:
        for repeat, order in enumerate((builds, builds[::-1]), 1):
            for events, follows in ((1, 0), (0, 1)):
                for build in order:
                    yield Case("single", connections, build, 1, events,
                               http_follows=follows, repeat=repeat)

    # A 64th read slot remains available to the stalled follower in the old
    # build. The candidate alone can admit the full 1,032-reader profile.
    for repeat, (order, shapes) in enumerate(
        ((builds, CONNECTIONS), (builds[::-1], CONNECTIONS[::-1])), 1,
    ):
        for connections in shapes:
            for rate in (20, 100) if repeat == 1 else (100, 20):
                for build in order:
                    yield Case("common", connections, build, 10, 31, 16, 16,
                               rate=rate, repeat=repeat, seconds=10, controls=20, stall=True)
                # Give each connection shape one idle sample spanning a heartbeat.
                idle_seconds = 32 if repeat == 1 and rate == 20 else 2
                yield Case("full", connections, "candidate", 10, 1000, 16, 16,
                           rate=rate, repeat=repeat, seconds=12, controls=30,
                           idle_seconds=idle_seconds, stall=True)

    # The old 64-slot budget is shared with fetches. Try one more stream
    # to record the rejection without repeatedly opening 1,000 old streams.
    for connections in CONNECTIONS:
        for pools in (1, 10):
            for build, counts in (("baseline", (64, 65)), ("candidate", (64, 256, 1000))):
                for events in counts:
                    yield Case("scale", connections, build, pools, events, stall=True)


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def append_summary(summary, case, trial):
    admitted = sum(trial["admitted_or_scheduled"].values())
    requested = sum(trial["requested_readers"].values())
    published = trial["published"]
    delivery = trial["delivery"]
    idle = trial["idle_controls"]["p95_ms"]
    loaded = trial["loaded_controls"]["p95_ms"]
    success = trial["loaded_controls"]["successful"]
    ratios = " / ".join(
        f"{loaded[name] / idle[name]:.2f}×" if idle.get(name) and loaded.get(name) else "—"
        for name in REQUESTS
    )
    calls = " / ".join(str(success.get(name, 0)) for name in REQUESTS)
    errors = sum(delivery["errors"].values())
    receipt_p95 = delivery["last_receipt_p95_ms"]
    p95 = f"{receipt_p95:.2f} ms" if receipt_p95 is not None else "—"
    stalled = trial.get("with_stalled_follower")
    stall = "—" if stalled is None else "failed" if "error" in stalled else "open"
    agent_call = "ok" if trial["extra_agent_call"] == "ok" else "failed"
    print(
        f"| {case.name} | {admitted}/{requested} | "
        f"{published['committed']}/{published['attempted']} | "
        f"{delivery['received_deliveries']}/{delivery['expected_deliveries']} | {errors} | "
        f"{p95} | {calls} | {ratios} | {stall} | {agent_call} |",
        file=summary, flush=True,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", nargs=2, metavar=("BINARY", "REVISION"), required=True)
    parser.add_argument("--candidate", nargs=2, metavar=("BINARY", "REVISION"), required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    if platform.machine().lower() not in {"amd64", "x86_64"}:
        parser.error("this comparison requires a native x64 host")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    builds = {}
    for role in ("baseline", "candidate"):
        binary, revision = getattr(args, role)
        path = Path(binary).resolve(strict=True)
        builds[role] = {
            "binary": str(path), "revision": revision, "sha256": digest(path),
            "version": subprocess.check_output([path, "--version"], text=True).strip(),
        }

    harness = {}
    for name in ("run_matrix.py", "measure.py", "fixture.py", "http2_transport.py"):
        shutil.copyfile(HERE / name, output / name)
        harness[name] = digest(output / name)
    plan = list(cases())
    manifest = {
        "machine": platform.machine(),
        "platform": platform.platform(),
        "python": sys.version,
        "runner_image": os.environ.get("ImageOS"),
        "runner_image_version": os.environ.get("ImageVersion"),
        "pr_base_revision": os.environ.get("PR_BASE_REVISION"),
        "pr_merge_revision": os.environ.get("PR_MERGE_REVISION"),
        "builds": builds,
        "harness_sha256": harness,
        "cases": [asdict(case) for case in plan],
    }
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    with ((output / "summary.md").open("w", encoding="utf-8") as summary,
          (output / "status.jsonl").open("w", encoding="utf-8", buffering=1) as status):
        print(
            f"# Watcher comparison on {platform.platform()}\n\n"
            "Short calls list feed, fetch and MCP info in that order. "
            "The p95 ratios compare loaded with idle on the same trial.\n\n"
            "| Trial | Readers admitted | Writes committed | Deliveries | Delivery errors | "
            "Last receipt p95 | Short calls succeeded | Short-call p95 ratios | Stall | Extra agent call |\n"
            "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |",
            file=summary, flush=True,
        )
        failed = 0
        for index, case in enumerate(plan, 1):
            print(f"[{index}/{len(plan)}] {case.name}", flush=True)
            build = builds[case.build]
            results = output / f"{case.name}.json"
            command = [
                "uv", "run", str(output / "measure.py"),
                "--binary", build["binary"], "--revision", build["revision"],
                "--output", str(results), *case.arguments(),
            ]
            print(json.dumps({"case": case.name, "command": command}), file=status)
            with (output / f"{case.name}.log").open("wb") as log:
                completed = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)
            if completed.returncode:
                failed += 1
                print(f"| {case.name} | Fixture failed | — | — | — | — | — | — | — | — |",
                      file=summary, flush=True)
            else:
                evidence = json.loads(results.read_text(encoding="utf-8"))
                append_summary(summary, case, evidence["trials"][0])
            print(json.dumps({"case": case.name, "exit_code": completed.returncode}), file=status)
    if failed:
        raise SystemExit(f"{failed} trial fixtures failed. Inspect their logs in the artifact.")


if __name__ == "__main__":
    main()
