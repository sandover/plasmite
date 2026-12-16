#!/usr/bin/env python3
"""Run the same release workloads against two builds on one host."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
from decimal import Decimal
import gzip
import ipaddress
import json
from pathlib import Path
import platform
import re
import shlex
from statistics import median
import subprocess
import sys

from bench_local_load import Build as LiveBuild
from bench_retained_reads import file_hash
from bench_plain_loop import FIXTURES
from performance.scorecard_calls import call_trials
from performance.scorecard_lan import lan_trials
from performance.scorecard_tag_wait import trials as paced_trials
from performance.scorecard_scenarios import (
    CLI_PIPE, RUST_BATCH, RUST_SINGLE, bulk_trials, capacity_trials, idle_trials, wrap_trials,
)
from performance.scorecard_watchers import trials as watcher_trials


HERE = Path(__file__).resolve().parent
PROFILES = HERE / "performance"
SURFACES = ("cli", "rust", "c", "go", "python", "async-python", "node")
BUILD_LABELS = ("baseline", "candidate")
SURFACE_NAMES = {"RUST": "Rust", "GO": "Go", "PYTHON": "Python",
                 "ASYNC-PYTHON": "Python (asyncio)", "NODE": "Node"}
LIVE = {
    "latency": ("local-cli", 1, 1, 5, 10, "local"),
    "agent-team": ("agent-team", 1, 16, 5, 10, "local"),
    "agent-team-https": ("agent-team", 1, 16, 5, 10, "https"),
    "device-hub": ("device-hub", 4, 1, 4000, 5, "local"),
    "fan-in": ("fan-in", 4, 4, 1000, 2, "local"),
    "image-handoff": ("image-handoff-large", 1, 1, 5, 3, "local"),
}
WORKLOAD_TIMEOUT_SECONDS = 300
CALLS = ("cli-call", "runner-start", "mcp-stdio", "mcp-https")
ADDED_LOOPS = {"tagged-loops": ("tag1", "tag2"), "large-text-loops": ("text256k",)}
LOOP_LABELS = {"small": "small JSON", "text16k": "16 KiB text", "tag1": "one tag",
               "tag2": "two tags", "text256k": "256 KiB text"}
SCENARIOS = ("bulk", "wrap", "loops", *ADDED_LOOPS, "tag-wait", "large-text", *LIVE, "serve-readers", "logs-local", "logs-https", *CALLS, "capacity", "idle", "lan",
             "small-device")
SCENARIO_TITLES = {
    "bulk": "Sustained feed and follow",
    "wrap": "Sustained delivery in 1 MiB and 64 MiB pools",
    "loops": "Language bindings",
    "tagged-loops": "Messages with tags",
    "large-text-loops": "Large text in the bindings",
    "tag-wait": "Waiting for a tag",
    "large-text": "Large text delivery and storage",
    "latency": "Waiting for a local message",
    "agent-team": "Local agent team",
    "agent-team-https": "Agent team over HTTPS",
    "device-hub": "Device hub",
    "fan-in": "Multiple writers",
    "image-handoff": "Image handoff",
    "serve-readers": "Many HTTPS readers",
    "logs-local": "Local log catch-up",
    "logs-https": "HTTPS log catch-up",
    "cli-call": "Single CLI calls",
    "runner-start": "Package startup",
    "mcp-stdio": "MCP over stdio",
    "mcp-https": "MCP over HTTPS",
    "capacity": "Pool capacity",
    "idle": "Quiet readers",
    "lan": "Delivery across a network",
}
HEADLINES = (
    "Rust peak sustained feed and follow", CLI_PIPE,
    "Waiting reader p50", "Waiting reader p95",
    "CLI feed process p50", "uvx cold start p50", "npx cold start p50",
    "MCP stdio feed call p50", "MCP HTTPS feed call p50",
    "LAN TCP echo p50", "LAN TCP echo p95", "LAN HTTPS delivery round trip p50", "LAN HTTPS delivery round trip p95",
    "LAN UDP delivery round trip p95", "LAN HTTPS catch-up p50",
    "Quiet CLI reader, 16 waiting", "small JSON in a 1 MiB pool", "agent handoff in a 1 MiB pool",
    "Physical ARM board ingest, delivery and idle",
)
SUFFIX = ".exe" if sys.platform == "win32" else ""
LIBRARY = {"win32": "plasmite.dll", "darwin": "libplasmite.dylib"}.get(
    sys.platform, "libplasmite.so",
)


@dataclass(frozen=True)
class Build:
    label: str
    revision: str
    root: Path
    version: str

    @classmethod
    def read(cls, label, revision, root):
        root = Path(root).resolve()
        version = subprocess.check_output([root / f"plasmite{SUFFIX}", "--version"], text=True).strip()
        if revision.startswith("v") and revision[1:2].isdigit() and version != f"plasmite {revision[1:]}":
            raise ValueError(f"{label}: expected {revision}, got {version}")
        return cls(label, revision, root, version)

    @property
    def format(self):
        return "binary" if self.version.split()[-1].startswith("1.") else "plaintext"

    @property
    def paths(self):
        return (self.root / f"plasmite{SUFFIX}", self.root / LIBRARY,
                self.root / "python", self.root / "node", self.root / "workers")

    def runner_args(self):
        return ("--build", self.label, self.revision, self.root, self.format)

    def evidence(self):
        stamp = self.root / "revision.txt"
        commit = stamp.read_text(encoding="utf-8-sig").strip() if stamp.exists() else None
        return {"revision": self.revision, "source_commit": commit,
                "version": self.version, "cli_sha256": file_hash(self.paths[0])}


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    for label in BUILD_LABELS:
        parser.add_argument(f"--{label}", nargs=2, required=True, metavar=("REVISION", "RELEASE_DIR"))
    parser.add_argument("--host", required=True, help="hardware or VM, filesystem and resource limits")
    parser.add_argument("--output", type=Path, required=True, help="new directory for the report and samples")
    parser.add_argument("--scenario", choices=SCENARIOS, action="append")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--smoke", action="store_true", help="reduced workload for checking the runner")
    parser.add_argument("--network", default="unspecified", help="network used for cold package downloads")
    parser.add_argument("--mcp-client-id", help="public HTTPS URL of the benchmark client metadata")
    parser.add_argument("--lan-ssh", help="SSH host or alias for a second physical Mac")
    parser.add_argument("--lan-ssh-config", help="SSH config for the LAN peer")
    parser.add_argument("--lan-bind", help="server's private IPv4 address on the shared LAN")
    parser.add_argument("--lan-link", default="unspecified", help="both hosts' LAN connection")
    parser.add_argument("--unavailable", nargs=3, action="append", default=[],
                        metavar=("BUILD", "SURFACE", "REASON"),
                        help="record a verified platform limitation")
    args = parser.parse_args(argv)
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    if bool(args.lan_ssh) != bool(args.lan_bind):
        parser.error("--lan-ssh and --lan-bind must be used together")
    if args.lan_bind:
        try:
            address = ipaddress.IPv4Address(args.lan_bind)
        except ValueError:
            parser.error("--lan-bind needs a private IPv4 address")
        if not address.is_private or address.is_loopback or address.is_unspecified:
            parser.error("--lan-bind needs a private Wi-Fi or Ethernet IPv4 address")
    if any(label not in BUILD_LABELS or surface not in (*SURFACES, "uvx", "npx") or not reason.strip()
           for label, surface, reason in args.unavailable):
        parser.error("--unavailable needs baseline or candidate, a known surface, and a reason")
    return args


def invoke(output, name, script, *options):
    command = [sys.executable, "-B", HERE / script, *options, "--temp-dir", output]
    command = list(map(str, command))
    with (output / f"{name}.log").open("w", encoding="utf-8") as log:
        print(shlex.join(command), file=log, flush=True)
        subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT,
                       timeout=WORKLOAD_TIMEOUT_SECONDS)


def read_trials(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as stream:
        next(stream)  # The workload runner keeps its own evidence header.
        yield from map(json.loads, stream)


def row(metric, unit, lane, value=None, reason=None):
    return (metric, unit, lane, value, reason)


def loops(output, builds, args, name):
    raw = output / f"{name}.jsonl"
    shapes = ADDED_LOOPS.get(name, ("small", "text16k"))
    options = [value for shape in shapes for value in ("--shape", shape)]
    for option, build in zip(("--legacy", "--candidate"), builds, strict=True):
        options.extend((option, build.revision, *build.paths))
    for label, surface, reason in args.unavailable:
        if surface in SURFACES:
            options.extend(("--unavailable", "legacy" if label == "baseline" else label, surface, reason))
    if args.smoke:
        options.extend(("--count", "10"))
    for surface in ("cli", "rust", "python", "node", "async-python", "c", "go"):
        options.extend(("--surface", surface))
    invoke(output, name, "bench_plain_loop.py", *options, "--host", args.host,
           "--rounds", args.rounds, "--output", raw)
    for trial in read_trials(raw):
        if trial["status"] == "warmup":
            continue
        size = LOOP_LABELS[trial["shape"]]
        operation = "handoff" if trial["operation"] == "handoff" else "replay"
        label = "baseline" if trial["build"] == "legacy" else trial["build"]
        rate = trial["verified"] * 1e9 / trial["elapsed_ns"] if trial["status"] == "measured" else None
        yield row(f'{trial["surface"].upper()} {size} {operation}', "messages/s", label, rate,
                  trial.get("reason"))
        if size == "small JSON" and operation == "handoff" and "feed_ns" in trial:
            for stage in ("feed", "read"):
                yield row(f'{trial["surface"].upper()} {size} {stage} call', "calls/s", label,
                          trial["verified"] * 1e9 / trial[f"{stage}_ns"])


def live_workload(name, smoke):
    profile, writers, readers, rate, seconds, transport = LIVE[name]
    workload = json.loads((PROFILES / f"{profile}.json").read_text())
    if smoke:
        rate, seconds = min(rate, 40), 1
        if name == "device-hub":
            rate = 32
    workload["scenario"] = name
    workload["writers"]["counts"] = [writers]
    workload["readers"]["counts"] = [readers]
    workload["rates"] = [rate]
    workload["quiet_rate"] = min(workload["quiet_rate"], rate - 1)
    workload["seconds"] = seconds
    if name in ("latency", "agent-team", "agent-team-https"):
        # These short rounds fit in 1 MiB. Using a 64 MiB legacy pool can
        # delay writes in the following Windows round.
        workload["pools"]["bytes"] = 1 << 20
    if transport == "https":
        for role in ("writers", "readers"):
            workload[role].update(language="cli", transport="https")
    return workload


def live(output, builds, args, name):
    workload = live_workload(name, args.smoke)
    path = output / f"{name}-workload.json"
    path.write_text(json.dumps(workload, indent=2) + "\n", encoding="utf-8")

    raw = output / f"{name}.jsonl.gz"
    options = [value for build in builds for value in build.runner_args()]
    if name == "device-hub" and builds[1].format == "plaintext":
        options.extend(("--build", "candidate-batch", builds[1].revision, builds[1].root, builds[1].format))
        options.extend(("--batch-build", "candidate-batch"))
    if sys.platform == "win32" and workload["writers"]["language"] == "rust":
        options.append("--windows-rust-monotonic")
    invoke(output, name, "bench_local_load.py", *options, "--workload", path,
           "--host", args.host, "--repeat", args.rounds, "--output", raw)
    yield from live_rows(raw, name)


def live_rows(raw, name):
    for trial in read_trials(raw):
        if trial["status"] != "measured":
            yield row(name, "ms", trial["build"], reason=str(trial))
            continue
        stats = trial["pools"]["active-0"]
        if (stats["missed_committed_deliveries"] or stats["duplicates"]
                or stats["reordered"] or stats["reader_errors"]):
            raise ValueError(f"{name}: failed checked delivery: {stats}")
        metric = "Waiting reader" if name == "latency" else "Feed to last reader"
        for percentile in (50, 95):
            value = stats[f"feed_start_to_last_reader_p{percentile}_ns"]
            yield row(f"{metric} p{percentile}", "ms", trial["build"], value / 1e6)
        if name != "latency":
            p99 = stats["scheduled_to_last_reader_p99_ns"]
            yield row("Scheduled send to last reader p99", "ms", trial["build"], p99 / 1e6)
            yield row("Verified throughput at offered rate", "messages/s", trial["build"],
                      stats["fully_verified_per_second"])
        yield row("Scheduled messages dropped before commit", "messages", trial["build"],
                  stats["queue_rejected"])


def logs(output, builds, args, name):
    raw = output / f"{name}.jsonl"
    options = [value for build in builds for value in build.runner_args()]
    options.extend(("--transport", name.removeprefix("logs-")))
    if args.smoke:
        options.extend(("--seed-records", "20", "--depth", "20", "--surface", "cli",
                        "--lane", "follow-lookback"))
    else:
        options.extend(("--workload", PROFILES / "ci-log-catch-up.json"))
    invoke(output, name, "bench_retained_reads.py", *options, "--host", args.host,
           "--repeats", args.rounds, "--output", raw)
    for trial in read_trials(raw):
        if trial["status"] != "measured":
            yield row("Read and check retained logs", "s", trial["build"], reason=trial["status"])
            continue
        if trial["checked_last"] - trial["checked_first"] + 1 != trial["depth"]:
            raise ValueError("incomplete log catch-up")
        yield row("Read and check retained logs", "s", trial["build"], trial["history_ns"] / 1e9)


def pool_scenario(output, builds, args, name):
    live_builds = [LiveBuild.from_args(build.runner_args()[1:]) for build in builds]
    unavailable = {(label, surface): reason for label, surface, reason in args.unavailable}
    with (output / f"{name}.jsonl").open("x", encoding="utf-8", buffering=1) as raw:
        print(json.dumps({"builds": {build.name: build.evidence() for build in live_builds}}), file=raw)
        if name == "bulk":
            rates = defaultdict(lambda: defaultdict(list))
            for trial in bulk_trials(live_builds, args.rounds, args.smoke, output):
                print(json.dumps(trial), file=raw)
                build, method = trial["build"], trial["method"]
                rate = trial["verified"] * 1e9 / trial["elapsed_ns"] if "verified" in trial else None
                if rate is not None:
                    rates[build][method].append(rate)
                yield row(method, "messages/s", build, rate, trial.get("reason"))
            for build, methods in rates.items():
                rust = [methods[name] for name in (RUST_SINGLE, RUST_BATCH) if name in methods]
                for rate in max(rust, key=median):
                    yield row("Rust peak sustained feed and follow", "messages/s", build, rate)
        elif name == "wrap":
            for trial in wrap_trials(live_builds, args.rounds, args.smoke, output):
                print(json.dumps(trial), file=raw)
                build = trial["build"]
                label = f'Rust single, {trial["pool_bytes"] >> 20} MiB'
                yield row(label, "missed messages", build, trial["missed"])
                if "reason" in trial:
                    for unit in ("messages/s", "CPU µs/message"):
                        yield row(label, unit, build, reason=trial["reason"])
                    continue
                count = trial["verified"]
                yield row(label, "messages/s", build, count * 1e9 / trial["elapsed_ns"])
                cpu = trial["reader_cpu_ns"], trial["writer_cpu_ns"]
                cost = None if None in cpu else sum(cpu) / count / 1000
                yield row(label, "CPU µs/message", build, cost, "CPU clock unavailable")
        elif name == "capacity":
            for trial in capacity_trials(live_builds, output, args.smoke):
                print(json.dumps(trial), file=raw)
                yield row(f'{trial["label"]} in a {trial["pool_bytes"] >> 20} MiB pool',
                          "messages retained", trial["build"], trial["retained"])
        else:
            try:
                import psutil
            except ImportError as error:
                raise ValueError("idle uses psutil; run with uv run --with psutil") from error
            print(json.dumps({"cpu_sampler": f"psutil {psutil.__version__}"}), file=raw)
            for trial in idle_trials(live_builds, builds, args.rounds, args.smoke, unavailable, output):
                print(json.dumps(trial), file=raw)
                yield row(f'Quiet {trial["surface"].upper()} reader, {trial["readers"]} waiting',
                          "% of one core per reader", trial["build"], trial.get("core_percent_per_reader"),
                          trial.get("reason"))


def paced(output, builds, args, name):
    large = name == "large-text"
    with (output / f"{name}.jsonl").open("x", encoding="utf-8", buffering=1) as raw:
        print(json.dumps({"builds": {build.label: build.evidence() for build in builds}}), file=raw)
        for trial in paced_trials(builds, args, output, large):
            print(json.dumps(trial), file=raw)
            build = trial["build"]
            if "fetch_ns" in trial:
                yield row("CLI fetch last 20 matches", "ms", build, trial["fetch_ns"] / 1e6)
                continue
            label = trial["surface"].upper() + (" 256 KiB text" if large else " tag-filtered")
            for percentile in (50, 95):
                value = trial.get(f"p{percentile}_ns")
                yield row(f"{label} delivery p{percentile}", "ms", build,
                          None if value is None else value / 1e6, trial.get("reason"))
            if "cpu_ns" in trial:
                yield row(f"{label} wait CPU", "% of one core per reader", build,
                          trial["cpu_ns"] * 100 / trial["elapsed_ns"])
    if large:
        live_builds = [LiveBuild.from_args(build.runner_args()[1:]) for build in builds]
        with (output / "large-text-capacity.jsonl").open("x", encoding="utf-8", buffering=1) as raw:
            for trial in capacity_trials(live_builds, output, args.smoke, large_text=FIXTURES["text256k"][0]):
                print(json.dumps(trial), file=raw)
                yield row("256 KiB text in an 8 MiB pool", "messages retained",
                          trial["build"], trial["retained"])


def calls(output, builds, args, name):
    with (output / f"{name}.jsonl").open("x", encoding="utf-8", buffering=1) as raw:
        trials = lan_trials(builds, args, output) if name == "lan" else call_trials(builds, args, name, output)
        for trial in trials:
            print(json.dumps(trial), file=raw)
            for percentile in (50, 95):
                sample = trial.get(f"p{percentile}_ns")
                yield row(f'{trial["metric"]} p{percentile}', "ms", trial["build"],
                          sample / 1e6 if sample is not None else None, trial.get("reason"))
            if "missing" in trial:
                for field in ("missing", "duplicates", "reordered"):
                    yield row(f'{trial["metric"]}: {field}', "messages", trial["build"], trial[field])


def watchers(output, builds, args):
    with (output / "serve-readers.jsonl").open("x", encoding="utf-8", buffering=1) as raw:
        print(json.dumps({"builds": {build.label: build.evidence() for build in builds}}), file=raw)
        for trial in watcher_trials(builds, args, output):
            print(json.dumps(trial), file=raw)
            label = f'{trial["readers"]:,} HTTPS readers at {trial["rate"]} writes/s'
            build = trial["build"]
            if "error" in trial:
                yield row(f"{label}, delivery p95", "ms", build, reason=trial["error"])
                continue
            yield row(f"{label}, open streams", "streams", build, trial["opened"])
            if not trial["committed"]:
                reason = "; ".join(dict.fromkeys(trial["reader_errors"]))
                yield row(f"{label}, delivery p95", "ms", build, reason=reason)
                continue
            for metric, unit, key in (
                ("delivery p95", "ms", "p95_ms"), ("missed deliveries", "deliveries", "missing"),
                ("late deliveries", "deliveries", "late"), ("writes committed", "messages/s", "committed_per_second"),
                ("server CPU", "% of one core", "server_core_percent"),
                ("load generator and verifier CPU", "% of one core", "client_core_percent"),
                ("server peak sampled memory", "MiB RSS", "server_rss_mib"),
            ):
                yield row(f"{label}, {metric}", unit, build, trial[key], "No message reached every reader")


def summarize(rows):
    groups = {}
    for name, unit, build, value, reason in rows:
        lanes = groups.setdefault((name, unit), defaultdict(list))
        lanes[build].append(value if value is not None else reason)
    return [
        {"metric": name, "unit": unit, "builds": {
            label: {"median": median(values), "min": min(values), "max": max(values), "n": len(values)}
            if all(isinstance(value, (int, float)) for value in values)
            else {"reason": "; ".join(dict.fromkeys(map(str, values)))}
            for label, values in lanes.items()
        }}
        for (name, unit), lanes in groups.items()
    ]


def multiple(value):
    return f"{value:,.0f}" if value >= 10 else f"{value:.2g}"


TIMED_UNITS = ("ns", "ms", "s", "messages/s", "calls/s")


def wide(sample):
    return sample["max"] > 1.5 * sample["min"]


def nearest_edges(before, after):
    """Return the closest baseline and candidate samples when the ranges don't overlap."""
    if after["min"] > before["max"]:
        return before["max"], after["min"]
    if after["max"] < before["min"]:
        return before["min"], after["max"]
    return None


def unsettled(item):
    """Flag a comparison whose observed noise could change its conclusion."""
    if item["unit"] not in TIMED_UNITS:
        return False
    before, after = (item["builds"].get(label, {}) for label in BUILD_LABELS)
    if any(sample.get("n", 0) < 3 for sample in (before, after)):
        return False
    edges = nearest_edges(before, after)
    if edges is None:
        medians = sorted((before["median"], after["median"]))
        return wide(before) or wide(after) or medians[1] > 1.1 * medians[0]
    if not (wide(before) or wide(after)):
        return False
    return max(edges) <= 1.1 * min(edges)


def comparison(item):
    """Describe the change, using the closest rounds when a wide range makes medians unreliable."""
    if unsettled(item):
        return "Unsettled"
    builds = item["builds"]
    before, after = (builds.get(label) for label in BUILD_LABELS)
    if (item["unit"] in TIMED_UNITS and before and after and before.get("n", 0) >= 3
            and after.get("n", 0) >= 3 and (wide(before) or wide(after))):
        low, high = nearest_edges(before, after)
        return "At least " + change({"median": low}, {"median": high}, item["unit"])
    return change(before, after, item["unit"])


def change(baseline, candidate, unit):
    if not baseline or not candidate or "median" not in baseline or "median" not in candidate:
        return "—"
    before, after = baseline["median"], candidate["median"]
    if unit == "% of one core per reader" and before and not after:
        return "Too low to measure"
    if unit == "% of one core per reader" and not before:
        return "—"
    if before == after:
        return "Same"
    if not before:
        return "Rose from zero"
    ratio = after / before
    percent = abs(1 - ratio) * 100
    if percent < 0.05:
        return "Under 0.1% change"
    proportion = f"{percent:.0f}%" if percent >= 10 else f"{percent:.1f}%"
    if unit in ("ns", "ms", "s"):
        if 0 < ratio <= 0.5:
            return f"{multiple(1 / ratio)}× faster"
        return f"{proportion} {'less time' if ratio < 1 else 'longer'}"
    if unit in ("calls/s", "messages/s"):
        if ratio >= 2:
            return f"{multiple(ratio)}× faster"
        return f"{proportion} {'slower' if ratio < 1 else 'faster'}"
    if unit == "messages retained" and ratio >= 1:
        return f"{amount(ratio)}× as many"
    if unit in ("% of one core per reader", "CPU µs/message"):
        return f"{proportion} {'less' if ratio < 1 else 'more'} CPU"
    return f"{proportion} {'fewer' if ratio < 1 else 'more'}"


def amount(value):
    if abs(value) >= 1_000:
        return f"{value:,.0f}"
    return format(Decimal(f"{value:.3g}"), "f")


def display(sample):
    if not sample:
        return "—"
    if "reason" in sample:
        return sample["reason"].replace("|", "\\|").replace("\n", " ")
    middle, low, high = (amount(sample[key]) for key in ("median", "min", "max"))
    return f'{middle} [{low}–{high}], n={sample["n"]}'


def metric_name(metric):
    return re.sub(r"\b(?:ASYNC-PYTHON|PYTHON|RUST|NODE|GO)\b",
                  lambda match: SURFACE_NAMES[match[0]], metric)


def table(rows, versions=None):
    present = list(dict.fromkeys(label for row in rows for label in row["builds"]))
    labels = present if present == ["network"] else list(dict.fromkeys((*BUILD_LABELS, *present)))
    versions = versions or {"baseline": "Baseline", "candidate": "Candidate"}
    headings = ("Measure", *(versions.get(label, label) for label in labels), "Change")
    if present == ["network"]:
        headings = ("Measure", "Network only")
    lines = ["| " + " | ".join(headings) + " |", "| " + " | ".join(["---"] * len(headings)) + " |"]
    for item in rows:
        builds = item["builds"]
        delta = comparison(item)
        cells = [f'{metric_name(item["metric"])} ({item["unit"]})',
                 *(display(builds.get(label)) for label in labels)]
        if present != ["network"]:
            cells.append(delta)
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines)


def versions_for(result):
    versions = {label: details["version"].removeprefix("plasmite ")
                for label, details in result["builds"].items()}
    if versions["baseline"] == versions["candidate"]:
        versions = {label: f"{version} ({label})" for label, version in versions.items()}
    return {**versions, "network": "Network only", "candidate-batch": f'{versions["candidate"]} (batch)'}


TABLE_NOTE = (
    "Each cell gives the median, observed range and number of rounds. For idle CPU, "
    "zero means the operating system recorded no CPU time in at least half the windows. "
    "An unsettled row has enough spread that more rounds could change its conclusion. "
    "\"At least\" compares the closest rounds of the two builds when a range is too wide for its median."
)

# Match the workloads named in scorecard.md. Use the comparison's exact metric names
# so archived summaries and new runs produce the same claims section.
CLAIMS = {
    "bulk": (CLI_PIPE, "Rust peak sustained feed and follow"),
    "loops": tuple(f"{surface} small JSON {operation}" for surface, operations in (
        ("RUST", ("replay", "handoff")), ("C", ("replay", "handoff")),
        ("PYTHON", ("handoff",)), ("GO", ("handoff",)), ("NODE", ("handoff",)),
    ) for operation in operations),
    "agent-team": ("Feed to last reader p50",),
    "idle": ("Quiet CLI reader, 16 waiting",),
    "capacity": ("small JSON in a 1 MiB pool", "192 KiB PNG in a 64 MiB pool"),
    "tag-wait": ("CLI tag-filtered delivery p50", "PYTHON tag-filtered delivery p50"),
    "large-text": ("CLI 256 KiB text delivery p50",),
}


def claims_table(result):
    rows = [
        item for scenario, names in CLAIMS.items()
        for item in result["scenarios"].get(scenario, [])
        if item["metric"] in names
        and all("median" in item["builds"].get(label, {}) for label in BUILD_LABELS)
    ]
    if not rows:
        return ""
    versions = versions_for(result)
    lines = [f'| Measure | {versions["baseline"]} → {versions["candidate"]} |', "| --- | --- |"]
    for item in rows:
        before, after = (item["builds"][label] for label in BUILD_LABELS)
        unit = item["unit"]
        delta = comparison(item)
        if delta.startswith(("Unsettled", "At least", "Too low")):
            delta = delta[0].lower() + delta[1:]
        values = " → ".join(amount(sample["median"]) for sample in (before, after))
        note = f" ({delta})" if delta != "—" else ""
        lines.append(f'| {metric_name(item["metric"])} ({unit}) | {values}{note} |')
    return "\n".join(lines)


def markdown(result):
    groups = result["scenarios"]
    headline = {row["metric"]: row for name, rows in groups.items() if name != "small-device"
                for row in rows if row["metric"] in HEADLINES and
                any("median" in sample for sample in row["builds"].values())}
    versions = versions_for(result)
    title = " and ".join(versions[label] for label in BUILD_LABELS)
    lines = [f"# Release scorecard for {title}", "", result["host"], "", TABLE_NOTE, ""]
    for build, details in result["builds"].items():
        identity = details["source_commit"] or details["revision"]
        lines.append(f'- **{build.capitalize()}** `{details["version"]}` (`{identity}`).')
    if result["smoke"]:
        lines.extend(("", "This short run checks the harness."))
    if headline:
        lines.extend(("", "## Headline numbers", "",
                      "Peak sustained rate counts small JSON messages a producer sends and a live reader checks as fast as they can. Rust uses the faster method measured for each build. The CLI reads JSON lines through a pipe.",
                      "Waiting latency starts at the feed call and ends when the reader checks the message. One writer sends five messages a second.",
                      "LAN delivery runs from the sender's feed to the acknowledgement after the other Mac checks the message. Bare TCP echo uses the same pace and measures the link once per round. Catch-up times one fetch of a full 1 MiB pool.",
                      "Single-call rows measure warm CLI process time, a package runner with an empty cache, or one MCP tool round trip on an established connection.",
                      "Idle cost is user and system CPU per waiting process; capacity counts checked small messages in 1 MiB.",
                      "Lower is better for time, waiting CPU and dropped messages.",
                      ""))
        measured = [headline[name] for name in HEADLINES if name in headline]
        lines.append(table([item for item in measured if set(item["builds"]) != {"network"}], versions))
        network = [item for item in measured if set(item["builds"]) == {"network"}]
        if network:
            lines.extend(("", "### Bare network round trip", "", table(network, versions)))
    for name, rows in groups.items():
        if name == "small-device":
            continue
        detail = [item for item in rows if item["metric"] not in headline]
        if detail:
            lines.extend(("", f"## {SCENARIO_TITLES.get(name, name)}", "", table(detail, versions)))
    for name, error in result["errors"].items():
        lines.extend(("", f"- **{name} failed.** {error}"))
    if "small-device" in groups:
        lines.extend(("", "Physical ARM board measurements are separate from this run."))
    if claims := claims_table(result):
        lines.extend(("", "## Release claims", "", claims))
    return "\n".join(lines) + "\n"


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv and argv[0] == "--render":
        parser = argparse.ArgumentParser(description="Render a saved scorecard summary.")
        parser.add_argument("--render", type=Path, required=True, metavar="SUMMARY_JSON")
        saved = parser.parse_args(argv).render
        print(markdown(json.loads(saved.read_text(encoding="utf-8"))), end="")
        return False
    args = parse_args(argv)
    builds = [Build.read(label, *getattr(args, label)) for label in BUILD_LABELS]
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    result = {"schema": 1, "host": args.host, "os": platform.platform(), "machine": platform.machine(),
              "python": platform.python_version(), "rounds": args.rounds, "smoke": args.smoke,
              "package_download_network": args.network,
              "runner_sha256": file_hash(Path(__file__)), "builds": {b.label: b.evidence() for b in builds},
              "scenarios": {}, "errors": {}}
    for name in dict.fromkeys(args.scenario or SCENARIOS):
        print(f"Running {name}", flush=True)
        try:
            if name == "loops" or name in ADDED_LOOPS:
                samples = loops(output, builds, args, name)
            elif name in ("tag-wait", "large-text"):
                samples = paced(output, builds, args, name)
            elif name in LIVE:
                samples = live(output, builds, args, name)
            elif name == "serve-readers":
                samples = watchers(output, builds, args)
            elif name.startswith("logs-"):
                samples = logs(output, builds, args, name)
            elif name in (*CALLS, "lan"):
                samples = calls(output, builds, args, name)
            elif name == "small-device":
                samples = [row("Physical ARM board ingest, delivery and idle", "board", b.label,
                               reason="Physical board measurements are tracked separately") for b in builds]
            else:
                samples = pool_scenario(output, builds, args, name)
            result["scenarios"][name] = summarize(samples)
        except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
            result["errors"][name] = (
                f"Workload exceeded {error.timeout:g} seconds; see the saved samples and log."
                if isinstance(error, subprocess.TimeoutExpired) else str(error)
            )
            print(result["errors"][name], file=sys.stderr)
        (output / "summary.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        (output / "summary.md").write_text(markdown(result), encoding="utf-8")
    return bool(result["errors"])


if __name__ == "__main__":
    sys.exit(main())
