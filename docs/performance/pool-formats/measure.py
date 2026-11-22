"""Run interleaved samples and save each result as a standalone JSON file."""
import argparse
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
from tempfile import TemporaryDirectory

LANES = ("1.3", "binary", "text")
JOBS = ("reading", "json-1k", "bytes-64", "bytes-16k", "lite3-64", "lite3-16k")
MIB = 1024 * 1024


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("builds", type=Path, help="directory with one source/build tree per lane")
    parser.add_argument("output", type=Path)
    parser.add_argument("--label", required=True, help="host and constraint label")
    parser.add_argument("--library-arch", required=True, help="record native or emulated architecture")
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--live-count", type=int, default=250)
    parser.add_argument("--throughput-count", type=int, help="override the count for feed and handoff")
    parser.add_argument("--jobs", choices=JOBS, nargs="+", default=JOBS)
    parser.add_argument("--modes", choices=["feed", "handoff", "live", "retention"],
                        nargs="+", default=["feed", "handoff", "live", "retention"])
    parser.add_argument("--durability", choices=["fast", "flush"], default="fast")
    parser.add_argument("--lanes", choices=(*LANES, "compact"), nargs="+", default=LANES)
    args = parser.parse_args()
    root = args.builds.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    runner = Path(__file__).with_name("bench.py")
    fixtures = args.output.resolve() / "fixtures"
    runtime = {
        "machine": args.label, "os": platform.platform(), "arch": platform.machine(),
        "python": platform.python_version(), "library_arch": args.library_arch,
        "durability": args.durability,
    }
    commands = {}
    envs = {}
    provenance = {}
    for lane in set(args.lanes) | {"binary"}:
        source = root / lane
        lib = source / "target" / "release"
        cli = lib / ("plasmite.exe" if os.name == "nt" else "plasmite")
        shared = {"win32": "plasmite.dll", "darwin": "libplasmite.dylib"}.get(sys.platform, "libplasmite.so")
        commands[lane] = [sys.executable, "-B", runner, "--lane", lane, "--cli", cli,
                          "--fixtures", fixtures, "--durability", args.durability]
        envs[lane] = dict(os.environ, PYTHONPATH=str(source / "bindings" / "python"),
                          PLASMITE_LIB_DIR=str(lib), PLASMITE_PYTHON_VIEWS="1")
        if lane != "1.3":
            subprocess.run([sys.executable, "-c", "from plasmite._views import backend; "
                            "assert backend.__name__ == 'plasmite._views_native', backend"],
                           check=True, env=envs[lane])
        provenance[lane] = {
            "revision": (source / "revision").read_text().strip(),
            "library_sha256": hashlib.sha256((lib / shared).read_bytes()).hexdigest(),
        }
    with TemporaryDirectory() as temporary:
        seeded = Path(temporary) / "fixtures"
        command = commands["binary"].copy()
        command[command.index("--fixtures") + 1] = seeded
        subprocess.run(command + ["--mode", "seed"], env=envs["binary"], check=True)
        fixtures.mkdir(exist_ok=True)
        for source in seeded.glob("*.lite3"):
            target = fixtures / source.name
            contents = source.read_bytes()
            if target.exists():
                if contents != target.read_bytes():
                    raise ValueError(f"{target} has different fixture bytes. Use a fresh results directory.")
            else:
                target.write_bytes(contents)
    reused = measured = 0
    for repeat in range(args.samples):
        lanes = args.lanes if repeat % 2 == 0 else args.lanes[::-1]
        for job, mode in itertools.product(args.jobs, args.modes):
            if mode == "live":
                variations = [(1, 8 * MIB, args.live_count), (4, 8 * MIB, args.live_count)]
            elif mode == "retention":
                if repeat != 0:
                    continue
                variations = [(1, size * MIB, 0) for size in (1, 8)]
            else:
                variations = [(1, 8 * MIB, args.throughput_count or (2000 if "16k" in job else 8000))]
            for readers, size, count in variations:
                for lane in lanes:
                    name = f"{lane}-{job}-{mode}-{readers}r-{size // MIB}m-{repeat}.json"
                    path = args.output / name
                    record = dict(runtime, **provenance[lane], lane=lane, job=job, mode=mode,
                                  readers=readers, pool_bytes=size, count=count, sample=repeat)
                    if path.exists():
                        previous = json.loads(path.read_text())
                        if any(previous.get(key) != value for key, value in record.items()):
                            raise ValueError(f"{path} has different run settings. Use a fresh results directory.")
                        reused += 1
                        continue
                    result = subprocess.run(
                        commands[lane] + ["--mode", mode, "--job", job, "--readers", str(readers),
                                          "--size", str(size), "--count", str(count)],
                        env=envs[lane], text=True, capture_output=True, timeout=180,
                    )
                    if result.returncode:
                        raise RuntimeError(f"{name}: {result.stderr}")
                    record.update(json.loads(result.stdout))
                    path.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
                    measured += 1
                    if repeat == 0:
                        print(name, flush=True)
    print(f"{reused} samples reused, {measured} measured")


if __name__ == "__main__":
    main()
