#!/usr/bin/env python3
"""Keep the repository free of archives and oversized files.

Raw benchmark archives belong in the evidence store (see
docs/performance/README.md). Large files belong in the repository only when
they are part of the product or its docs; list each one below with a reason.
"""
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 256 * 1024
ARCHIVES = (".tar.gz", ".tgz", ".tar", ".zip", ".7z", ".xz", ".zst")

# Each entry needs a reason. Shrink this list; don't grow it casually.
ALLOWED_LARGE = {
    "docs/images/ui/pool-map.gif": "README demo recording",
    ".ergo/backlog.jsonl": "the project backlog",
    ".ergo/journal.jsonl": "the project backlog journal",
    "vendor/lite3/lib/yyjson/yyjson.c": "vendored until N3KKQ3 removes Lite3",
    "vendor/lite3/lib/yyjson/yyjson.h": "vendored until N3KKQ3 removes Lite3",
    # Raw 1.0-era results; TAPEZV moves them to the evidence store.
    "docs/performance/windows-access-1.0-session1.raw.json": "raw results, moving out",
    "docs/performance/windows-access-1.0-session2.raw.json": "raw results, moving out",
    "docs/performance/windows-access-1.0-network.raw.json": "raw results, moving out",
    "docs/performance/windows-access-1.0-keys-session1.raw.json": "raw results, moving out",
    "docs/performance/windows-access-1.0-keys-session2.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/owned-views/five-runtime.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/owned-views/go/dispatch-exact.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/owned-views/key-buffers.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/owned-views/go/dispatch.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/http-views/runs.json": "raw results, moving out",
    "docs/performance/language-boundary-results/node-views/raw-vs-json-copy.raw.json": "raw results, moving out",
    "docs/performance/language-boundary-results/node-views/input-scope-batching-ab.raw.json": "raw results, moving out",
}


def main():
    names = subprocess.run(
        ["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True
    ).stdout.decode().split("\0")
    problems = []
    for name in filter(None, names):
        path = ROOT / name
        if not path.is_file():
            continue
        if name.endswith(ARCHIVES):
            problems.append(f"{name}: archives belong in the evidence store")
        elif path.stat().st_size > LIMIT and name not in ALLOWED_LARGE:
            problems.append(f"{name}: {path.stat().st_size // 1024} KiB exceeds {LIMIT // 1024} KiB")
    if problems:
        sys.exit("Repository file check failed:\n  " + "\n  ".join(problems))
    print(f"Repository files checked: no archives, nothing over {LIMIT // 1024} KiB outside the allowlist")


if __name__ == "__main__":
    main()
