#!/usr/bin/env python3
"""Run the representative live workloads through the shared benchmark runner."""

import argparse
from copy import deepcopy
import gzip
import json
from pathlib import Path
import subprocess
import sys

from bench_local_load import DRIVER_DIRECTORY


SCENARIOS = ("fan-in", "agent-team", "small-binary", "image-handoff")
BINDINGS = ("c", "go", "node", "python")


def binding_pairs():
    yield "rust", "rust"
    for language in BINDINGS:
        yield language, "rust"
        yield "rust", language
    yield "python", "node"


def workload_set(suite, scenario):
    default = json.loads((DRIVER_DIRECTORY / f"{scenario}.json").read_text(encoding="utf-8"))

    def workload(writer, reader, writer_transport, reader_transport):
        spec = deepcopy(default)
        spec["writers"].update(language=writer, transport=writer_transport)
        spec["readers"].update(language=reader, transport=reader_transport)
        return spec

    if suite == "cli":
        for writer_transport, reader_transport in (
            ("local", "local"), ("https", "https"), ("udp", "local"), ("udp", "udp"),
        ):
            yield workload("cli", "cli", writer_transport, reader_transport)
    else:
        for writer, reader in binding_pairs():
            spec = workload(writer, reader, "local", "local")
            # Fan-in and sixteen-reader load only need one consistent driver pair.
            if (writer, reader) != ("rust", "rust"):
                spec["writers"]["counts"] = [1]
                spec["readers"]["counts"] = [1]
            yield spec
            if scenario in ("small-binary", "image-handoff"):
                native = "small-native-bytes" if scenario == "small-binary" else "image-native-bytes"
                yield {**spec, "fixture": native}


def verify_smoke(path):
    with gzip.open(path, "rt", encoding="utf-8") as source:
        workload = json.loads(next(source))["workload"]
        udp = any(workload[role]["transport"] == "udp" for role in ("writers", "readers"))
        for line in source:
            trial = json.loads(line)
            if trial["status"] == "unsupported":
                continue
            if trial["status"] != "measured":
                raise ValueError(f"{trial['build']}: {trial['status']}")
            for pool in trial["pools"].values():
                if pool["reader_errors"] or pool["queue_rejected"]:
                    raise ValueError(f"{trial['build']}: driver errors")
                if not udp and (pool["all_readers_verified"] != pool["scheduled"] or
                                pool["duplicates"] or pool["reordered"]):
                    raise ValueError(f"{trial['build']}: incomplete reliable delivery")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=("bindings", "cli"))
    parser.add_argument("output", type=Path, help="new results directory")
    parser.add_argument("--scenario", choices=SCENARIOS, action="append")
    parser.add_argument("--smoke", action="store_true", help="run short trials and check reliable delivery")
    arguments = sys.argv[1:]
    separator = arguments.index("--") if "--" in arguments else len(arguments)
    args = parser.parse_args(arguments[:separator])
    options = arguments[separator + 1:]
    if not options:
        parser.error("supply runner arguments after --")

    args.output.mkdir(parents=True)
    runner = Path(__file__).with_name("bench_local_load.py")
    (args.output / "run.json").write_text(json.dumps(sys.argv[1:], indent=2) + "\n", encoding="utf-8")
    failed = []
    for scenario in dict.fromkeys(args.scenario or SCENARIOS):
        for spec in workload_set(args.suite, scenario):
            writer, reader = spec["writers"], spec["readers"]
            if args.smoke:
                spec["seconds"] = 1
                writer["counts"] = reader["counts"] = [1]
                spec["rates"] = [min(spec["rates"][0], 50)]
            name = "-".join((scenario, spec["fixture"], writer["language"], writer["transport"],
                             reader["language"], reader["transport"]))
            path = args.output / f"{name}.json"
            path.write_text(json.dumps(spec, indent=2) + "\n", encoding="utf-8")
            trace = path.with_suffix(".jsonl.gz")
            with path.with_suffix(".log").open("w", encoding="utf-8") as log:
                completed = subprocess.run([sys.executable, "-B", runner, "--workload", path,
                                            "--output", trace, *options],
                                           stdout=log, stderr=subprocess.STDOUT)
            if completed.returncode:
                failed.append(name)
                print(f"{name} failed ({completed.returncode}): {log.name}", file=sys.stderr, flush=True)
                continue
            if args.smoke:
                try:
                    verify_smoke(trace)
                except (OSError, ValueError) as error:
                    failed.append(name)
                    print(f"{name}: {error}", file=sys.stderr, flush=True)
                    continue
            print(name, flush=True)
    if failed:
        sys.exit(f"{len(failed)} workload files failed. See their logs in {args.output}.")


if __name__ == "__main__":
    main()
