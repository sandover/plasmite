"""Run the open, resume and wait examples directly from the API vocabulary page."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[1]


def main():
    build = Path(sys.argv[1]).resolve()
    document = (ROOT / "docs/record/vocabulary.md").read_text(encoding="utf-8")
    examples = document.split("## Open, resume and wait\n", 1)[1].split("\n## ", 1)[0]
    blocks = re.findall(r"^```(\w+)\n(.*?)^```$", examples, re.M | re.S)
    assert [language for language, _ in blocks] == ["sh", "rust", "python", "python", "js", "go", "c"]
    shell, rust, python, async_python, node, go, _ = [code for _, code in blocks]

    with TemporaryDirectory(prefix="plasmite-api-examples-") as directory:
        work = Path(directory)
        environment = {
            **os.environ,
            "PATH": str(build) + os.pathsep + os.environ["PATH"],
            "PLASMITE_LIB_DIR": str(build),
            "LD_LIBRARY_PATH": str(build),
            "DYLD_LIBRARY_PATH": str(build),
            "PYTHONPATH": str(ROOT / "bindings/python"),
            "PYTHONDONTWRITEBYTECODE": "1",
            "CGO_CFLAGS": f"-I{ROOT / 'include'}",
            "CGO_LDFLAGS": f"-L{build}",
            "PKG_CONFIG": "/usr/bin/true",
        }

        def write(filename, code):
            path = work / filename
            path.write_text(code, encoding="utf-8")
            return path

        def check(name, command):
            output = subprocess.check_output(command, cwd=work, env=environment, text=True, timeout=10)
            messages = [json.loads(line) for line in output.splitlines()]
            got = [(message["seq"], message["data"]) for message in messages]
            expected = [(1, {"hello": "world"}), (2, {"step": "resumed"}), (4, {"step": "reply"})]
            if got != expected:
                raise RuntimeError(f"{name} printed unexpected messages: {got!r}")
            print(f"{name} example passed")

        check("CLI", ["sh", "-eu", write("hello.sh", shell)])
        subprocess.run(
            ["rustc", "--edition=2024", "-L", f"dependency={build / 'deps'}",
             "--extern", f"plasmite={build / 'libplasmite.rlib'}", "-o", work / "rust-hello",
             write("hello.rs", rust)],
            check=True, timeout=90,
        )
        check("Rust", [work / "rust-hello"])
        check("Python", [sys.executable, write("hello.py", python)])
        check("Async Python", [sys.executable, write("hello-async.py", async_python)])

        (work / "node_modules").mkdir()
        (work / "node_modules/plasmite").symlink_to(ROOT / "bindings/node", target_is_directory=True)
        check("Node", ["node", write("hello.mjs", node)])

        subprocess.run(
            ["go", "build", "-o", work / "go-hello", write("hello.go", go)],
            cwd=ROOT / "bindings/go", env=environment, check=True, timeout=90,
        )
        check("Go", [work / "go-hello"])
        # scripts/abi_smoke.sh extracts and links the C example from the same section.


if __name__ == "__main__":
    main()
