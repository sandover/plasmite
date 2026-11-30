#!/usr/bin/env python3
"""Find, verify, and reuse the benchmark evidence kept by Plasmite."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile

ROOT = Path(__file__).resolve().parents[1]


def main_checkout():
    """The main checkout's folder, the same from every linked worktree."""
    try:
        common = subprocess.run(
            ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
            cwd=ROOT, check=True, capture_output=True, text=True,
        ).stdout.strip()
        return Path(common).parent
    except (OSError, subprocess.CalledProcessError):
        return ROOT


# Raw archives live outside the repository so clones stay small and cleanup
# can't delete them; every worktree finds the store beside the main checkout.
STORE = main_checkout().parent / "plasmite-evidence" / "archives"


def catalog():
    value = json.loads((ROOT / "docs/performance/catalog.json").read_text())
    if value["version"] != 1:
        raise ValueError("unsupported benchmark catalog version")
    entries = value["collections"]
    indexed = {entry["id"]: entry for entry in entries}
    if len(indexed) != len(entries):
        raise ValueError("duplicate benchmark collection")
    return indexed


def evidence(entry):
    for pattern in entry["evidence"]:
        paths = sorted(path for path in ROOT.glob(pattern) if path.is_file())
        if not paths:
            raise ValueError(f"{entry['id']}: no evidence matches {pattern}")
        yield from paths


def checked_archive(dataset):
    name = dataset["archive"]
    if PurePosixPath(name).name != name:
        raise ValueError(f"archive {name} must be a file name in the evidence store")
    path = STORE / name
    if not path.is_file():
        raise ValueError(f"archive {name} is not in {STORE}")
    with path.open("rb") as archive:
        if hashlib.file_digest(archive, "sha256").hexdigest() != dataset["sha256"]:
            raise ValueError(f"checksum mismatch for {path}")
    return path


def members(archive, prefix):
    prefix = PurePosixPath(prefix)
    names = set()
    for item in archive:
        path = PurePosixPath(item.name)
        if not item.isfile() or not path.is_relative_to(prefix):
            continue
        name = path.relative_to(prefix)
        if name.is_absolute() or ".." in name.parts or name in names:
            raise ValueError(f"unsafe or duplicate archive member {item.name}")
        names.add(name)
        yield item, name
    if not names:
        raise ValueError(f"empty archived dataset at {prefix}")


def verify(entries):
    covered = set()
    datasets = 0
    check_archives = STORE.is_dir()
    for entry in entries.values():
        report = ROOT / entry["report"]
        if not report.is_file():
            raise ValueError(f"missing report {entry['report']}")
        covered.update(evidence(entry))
        ids = set()
        for dataset in entry.get("datasets", []):
            if dataset["id"] in ids:
                raise ValueError(f"{entry['id']}: duplicate dataset {dataset['id']}")
            ids.add(dataset["id"])
            datasets += 1
            if not check_archives:
                continue
            with tarfile.open(checked_archive(dataset), "r:gz") as archive:
                for _ in members(archive, dataset["prefix"]):
                    pass
    files = ROOT / "docs/performance"
    results = {
        path for path in files.rglob("*")
        if path.is_file() and path.suffix in {".json", ".csv", ".tsv", ".gz"}
        and path != files / "catalog.json"
    }
    archives = sorted(path for path in results if path.suffix == ".gz")
    if archives:
        raise ValueError("archives belong in the evidence store, not the repository: "
                         + ", ".join(str(p.relative_to(ROOT)) for p in archives))
    missing = sorted(results - covered)
    if missing:
        raise ValueError("uncataloged raw results: " + ", ".join(str(p.relative_to(ROOT)) for p in missing))
    state = f"checked in {STORE}" if check_archives else f"not checked: no evidence store at {STORE}"
    print(f"{len(entries)} collections, {len(results)} raw result files; {datasets} archived datasets {state}")


def restore(entry, name, output):
    dataset = next((item for item in entry.get("datasets", []) if item["id"] == name), None)
    if dataset is None:
        raise ValueError(f"{entry['id']}: unknown archived dataset {name!r}")
    output = output.resolve()
    with tarfile.open(checked_archive(dataset), "r:gz") as archive:
        for item, relative in members(archive, dataset["prefix"]):
            path = output / relative
            if not path.resolve().is_relative_to(output):
                raise ValueError(f"restore path leaves {output}: {relative}")
            path.parent.mkdir(parents=True, exist_ok=True)
            with archive.extractfile(item) as source:
                if path.exists():
                    if path.read_bytes() != source.read():
                        raise ValueError(f"refusing to replace different evidence at {path}")
                    continue
                with path.open("xb") as target:
                    shutil.copyfileobj(source, target)
    print(f"Restored {entry['id']}/{name} to {output}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subcommands = parser.add_subparsers(dest="command", required=True)
    search = subcommands.add_parser("find", help="search report titles, labels, and descriptions")
    search.add_argument("terms", nargs="*")
    show = subcommands.add_parser("show", help="show the report and raw evidence for a collection")
    show.add_argument("collection")
    subcommands.add_parser("verify", help="check the catalog and archive checksums")
    unpack = subcommands.add_parser("restore", help="restore a recorded dataset to a results directory")
    unpack.add_argument("collection")
    unpack.add_argument("dataset")
    unpack.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        entries = catalog()
        if args.command == "find":
            for entry in entries.values():
                query = " ".join([entry["id"], entry["description"], *entry["labels"]]).casefold()
                if all(term.casefold() in query for term in args.terms):
                    print(f"{entry['id']}  {entry['report']}")
        elif args.command == "verify":
            verify(entries)
        else:
            entry = entries[args.collection]
            if args.command == "show":
                print(json.dumps(entry, indent=2))
            else:
                restore(entry, args.dataset, args.output)
    except (KeyError, OSError, ValueError, tarfile.TarError) as error:
        parser.exit(2, f"{parser.prog}: {error}\n")


if __name__ == "__main__":
    main()
