"""Exercise the bundled CLI through an isolated uvx or npx cache."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import sysconfig
import tempfile
import time
import urllib.error
import urllib.request


def run_runner(kind, package, version):
    with tempfile.TemporaryDirectory(prefix="plasmite-runner-") as scratch:
        root = Path(scratch)
        env = os.environ.copy()
        if kind == "uvx":
            interpreter = sys.executable if sysconfig.get_platform() == "win-arm64" else "3.11"
            runner = ["uvx", "--python", interpreter, "--from", package, "plasmite"]
            env["UV_CACHE_DIR"] = str(root / "uv-cache")
            offline = {"UV_OFFLINE": "true"}
        else:
            runner = ["npx.cmd" if os.name == "nt" else "npx", "-y", "--package", package, "plasmite"]
            env["npm_config_cache"] = str(root / "npm-cache")
            offline = {"npm_config_offline": "true"}
        # An empty working directory keeps npx from selecting a project dependency.
        options = dict(cwd=root, env=env, text=True)
        cli = runner + ["--dir", str(root / "pools"), "--format", "json"]

        def check(args, *, input=None):
            return subprocess.check_output(args, input=input, stderr=subprocess.PIPE, timeout=60, **options)

        start = time.monotonic()
        expected = "plasmite " + version
        assert check(runner + ["--version"]).strip() == expected
        print(f"{kind} first run: {time.monotonic() - start:.2f}s", flush=True)
        env.update(offline)
        start = time.monotonic()
        assert check(runner + ["--version"]).strip() == expected
        print(f"{kind} cached run: {time.monotonic() - start:.2f}s", flush=True)

        check(cli + ["pool", "create", "progress", "--about", "Runner smoke check"])
        question = json.loads(check(cli + ["feed", "progress", "--tag", "question"], input='{"ask":"Which region?"}\n'))
        tag = "answer:" + str(question["seq"])
        read = cli + ["follow", "progress", "--since", str(question["seq"]), "--tag", tag, "--one", "--timeout", "60ms"]
        assert not check(read).strip(), "a quiet follow should end without a message"
        with running_server(cli, options, root) as address:
            request = urllib.request.Request(
                address + "/pools/progress/feed",
                data=json.dumps({"data": {"answer": "West"}, "tags": [tag]}).encode(),
                headers={"Content-Type": "application/json", "Origin": address},
            )
            with urllib.request.urlopen(request, timeout=2) as response:
                answer = json.load(response)["message"]
        read[-1] = "2s"
        received = json.loads(check(read))
        assert received["seq"] == answer["seq"]
        assert received["data"] == {"answer": "West"}
        assert json.loads(check(cli + ["fetch", "progress", "--last", "1"]))["meta"]["tags"] == [tag]

        requests = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "runner-smoke", "version": "1"},
            }},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "prompts/list"},
        ]
        lines = check(cli + ["mcp"], input="".join(json.dumps(row) + "\n" for row in requests)).splitlines()
        replies = {row["id"]: row for line in lines if "id" in (row := json.loads(line))}
        assert replies[1]["result"]["serverInfo"]["name"] == "plasmite"
        assert "setup" in {prompt["name"] for prompt in replies[2]["result"]["prompts"]}

        print(f"{kind} pool, feed, follow, fetch, MCP and browser answer checks passed", flush=True)


@contextmanager
def running_server(cli, options, root):
    log = root / "server.log"
    windows = os.name == "nt"
    group = dict(creationflags=subprocess.CREATE_NEW_PROCESS_GROUP) if windows else dict(start_new_session=True)
    with log.open("w") as output:
        process = subprocess.Popen(
            cli + ["serve", "--bind", "127.0.0.1:0", "--remote-bind", "127.0.0.1:0"],
            stdout=output, stderr=subprocess.STDOUT, **options, **group,
        )
    address = None

    def signal_group(sig):
        if windows:
            if process.poll() is None:
                process.send_signal(sig)
            return
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            pass

    try:
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and process.poll() is None:
            match = re.search(r"Local: (http://127\.0\.0\.1:\d+)/ui", log.read_text(errors="replace"))
            if match:
                address = match[1]
                try:
                    with urllib.request.urlopen(address + "/ui/pools/progress", timeout=1) as response:
                        assert b'id="progress"' in response.read()
                    break
                except (urllib.error.URLError, TimeoutError):
                    pass
            time.sleep(0.1)
        else:
            raise RuntimeError("server did not serve the progress page")
        yield address
        signal_group(signal.CTRL_BREAK_EVENT if windows else signal.SIGINT)
        process.wait(timeout=15)
        try:
            with urllib.request.urlopen(address + "/ui", timeout=2):
                raise RuntimeError("server still accepts requests after its runner stopped")
        except urllib.error.URLError:
            pass
    except BaseException:
        print(log.read_text(errors="replace"), flush=True)
        raise
    finally:
        if windows:
            if process.poll() is None:
                subprocess.run(["taskkill", "/pid", str(process.pid), "/t", "/f"], check=False, capture_output=True)
        else:
            signal_group(signal.SIGKILL)
        process.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runner", choices=("uvx", "npx"))
    parser.add_argument("package", help="registry package spec or absolute path to a local wheel or npm archive")
    parser.add_argument("version", help="expected Plasmite version")
    args = parser.parse_args()
    try:
        run_runner(args.runner, args.package, args.version)
    except subprocess.CalledProcessError as error:
        raise SystemExit(f"{error}\n{error.stderr}") from error


if __name__ == "__main__":
    main()
