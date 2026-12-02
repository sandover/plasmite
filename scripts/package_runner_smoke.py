"""Exercise the bundled CLI through an isolated uvx or npx cache."""

import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import sysconfig
import tempfile
import time
import urllib.request

from packaged_serve_smoke import (
    check_exit_codes, check_stream_interrupts, checked_command, foreground_server, prepare_console,
)


def run_runner(kind, package, version):
    with tempfile.TemporaryDirectory(prefix="plasmite-runner-") as scratch:
        root = Path(scratch)
        env = os.environ.copy()
        if kind == "uvx":
            interpreter = sys.executable if sysconfig.get_platform() == "win-arm64" else "3.11"
            runner = ["uvx", "--python", interpreter, "--from", package, "plasmite"]
            env["UV_CACHE_DIR"] = str(root / "uv-cache")
            env["UV_TOOL_DIR"] = str(root / "uv-tools")
            offline = {"UV_OFFLINE": "true"}
        else:
            runner = ["npx.cmd" if os.name == "nt" else "npx", "-y", "--package", package, "plasmite"]
            env["npm_config_cache"] = str(root / "npm-cache")
            env["npm_config_update_notifier"] = "false"
            offline = {"npm_config_offline": "true"}
        # An empty working directory keeps npx from selecting a project dependency.
        options = dict(cwd=root, env=env)
        cli = runner + ["--dir", str(root / "pools"), "--format", "json"]

        def check(args, *, input=None):
            return checked_command(args, options, [], input=input)

        start = time.monotonic()
        expected = "plasmite " + version
        cold = subprocess.run(runner + ["--version"], **options, text=True, capture_output=True, timeout=60)
        cold.check_returncode()
        if cold.stdout.strip() != expected:
            raise RuntimeError(f"expected {expected}, got {cold.stdout.strip()}")
        # uv may report its first download and install. Once cached, the same
        # command must run without any diagnostics from the runner or launcher.
        progress_prefixes = ("Downloading ", "Downloaded ", "Installed ")
        unexpected = [line for line in cold.stderr.splitlines()
                      if kind == "npx" or not line.lstrip().startswith(progress_prefixes)]
        if unexpected:
            raise RuntimeError(f"{kind} printed unexpected startup diagnostics: {unexpected}")
        print(f"{kind} first run: {time.monotonic() - start:.2f}s", flush=True)
        env.update(offline)
        start = time.monotonic()
        assert check(runner + ["--version"]).strip() == expected
        print(f"{kind} cached run: {time.monotonic() - start:.2f}s", flush=True)

        check_exit_codes(runner, options, root)
        check(cli + ["pool", "create", "progress", "--about", "Runner smoke check"])
        prompt_list, prompt, plan = call_mcp(
            check, cli,
            ("prompts/list", {}),
            ("prompts/get", {"name": "setup"}),
            ("tools/call", {
                "name": "plasmite_feed",
                "arguments": {
                    "pool": "progress", "tags": ["plan"],
                    "data": {"title": "Setup", "steps": [{"id": "choose", "title": "Choose a region"}]},
                },
            }),
        )
        assert "setup" in {item["name"] for item in prompt_list["prompts"]}
        prompt_text = prompt["messages"][0]["content"]["text"]
        assert "docs/setup-with-an-agent.md" in prompt_text
        assert "plasmite_follow" in prompt_text
        assert plan["structuredContent"]["seq"] == 1

        active = {"step": "choose", "status": "in_progress"}
        check(cli + ["feed", "progress", "--tag", "step"], input=json.dumps(active))
        question = json.loads(check(cli + ["feed", "progress", "--tag", "question"], input='{"ask":"Which region?"}\n'))
        tag = "answer:" + str(question["seq"])
        read = cli + ["follow", "progress", "--since", str(question["seq"]), "--tag", tag, "--one", "--timeout", "60ms"]
        assert not check(read).strip(), "a quiet follow should end without a message"
        server_runner = runner
        exit_codes = (0,)
        if os.name == "nt" and kind == "npx":
            # Look up the cached package before starting the server so no batch
            # shell is running when the user presses Ctrl-C.
            locations = checked_command(runner[:-1], options, ["--", "where.exe", "plasmite.cmd"]).splitlines()
            if not locations:
                raise RuntimeError("npm did not print a plasmite.cmd path")
            shim = Path(locations[0]).parent.parent / "plasmite" / "bin" / "plasmite.js"
            if not shim.is_file():
                raise RuntimeError(f"could not find the npm cache launcher: {shim}")
            server_runner = ["node", str(shim)]
        elif kind == "npx":
            # npm may report SIGINT from its own command shell.
            exit_codes = (0, -signal.SIGINT, 128 + signal.SIGINT)
        reader_runner = server_runner
        if os.name != "nt" and kind == "uvx":
            # The documented Unix reader path uses uvx to locate the cache
            # entry before starting an interruptible native reader.
            lookup = ('from importlib.metadata import distribution; '
                      'print(distribution("plasmite").locate_file("plasmite/_native/plasmite"))')
            native = checked_command(runner[:-1], options, ["python", "-c", lookup]).strip()
            reader_runner = [native]
        check_stream_interrupts(reader_runner, options, root)
        with foreground_server(server_runner, options, root, root / "pools", interrupt=True,
                               exit_codes=exit_codes) as page:
            address = page.removesuffix("/ui")
            request = urllib.request.Request(
                address + "/pools/progress/feed",
                data=json.dumps({"data": {"answer": "West"}, "tags": [tag]}).encode(),
                headers={"Content-Type": "application/json", "Origin": address},
            )
            with urllib.request.urlopen(request, timeout=2) as response:
                receipt = json.load(response)
            assert set(receipt) == {"seq", "time"}, receipt

            read[-1] = "2s"
            received = json.loads(check(read))
            assert received["seq"] == receipt["seq"]
            assert received["time"] == receipt["time"]
            assert received["data"] == {"answer": "West"}

            done = {"step": "choose", "status": "done", "note": "Chose West"}
            follow, update = call_mcp(
                check, cli,
                ("tools/call", {
                    "name": "plasmite_follow",
                    "arguments": {
                        "pool": "progress", "since": question["seq"], "tags": [tag],
                        "count": 1, "timeout_ms": 2000,
                    },
                }),
                ("tools/call", {
                    "name": "plasmite_feed",
                    "arguments": {"pool": "progress", "tags": ["step"], "data": done},
                }),
            )
            messages = follow["structuredContent"]["messages"]
            assert len(messages) == 1
            assert messages[0]["seq"] == receipt["seq"]
            assert messages[0]["data"] == {"answer": "West"}
            last = json.loads(check(cli + ["fetch", "progress", "--last", "1"]))
            assert last["seq"] == update["structuredContent"]["seq"]
            assert last["data"] == done
            assert last["meta"]["tags"] == ["step"]

        if os.name != "nt":
            # npm can exit on SIGTERM before its shell's child stops. Require
            # both listeners to close even if npm reports its own signal status.
            shutdown_codes = (0,) if kind == "uvx" else (0, -signal.SIGTERM, 128 + signal.SIGTERM)
            with foreground_server(runner, options, root, root / "pools", interrupt=False,
                                   exit_codes=shutdown_codes):
                pass

        print(f"{kind} pool, feed, follow, fetch, MCP setup and browser answer checks passed", flush=True)


def call_mcp(check, cli, *calls):
    requests = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "runner-smoke", "version": "1"},
        }},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]
    requests.extend(
        {"jsonrpc": "2.0", "id": index, "method": method, "params": params}
        for index, (method, params) in enumerate(calls, start=2)
    )
    lines = check(cli + ["mcp"], input="".join(json.dumps(row) + "\n" for row in requests)).splitlines()
    replies = {row["id"]: row for line in lines if "id" in (row := json.loads(line))}
    assert replies[1]["result"]["serverInfo"]["name"] == "plasmite"
    results = []
    for index in range(2, 2 + len(calls)):
        reply = replies[index]
        assert "result" in reply and not reply["result"].get("isError"), reply
        results.append(reply["result"])
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runner", choices=("uvx", "npx"))
    parser.add_argument("package", help="registry package spec or absolute path to a local wheel or npm archive")
    parser.add_argument("version", help="expected Plasmite version")
    args = parser.parse_args()
    try:
        prepare_console()
        run_runner(args.runner, args.package, args.version)
    except subprocess.CalledProcessError as error:
        parser.exit(1, f"{error}\n{error.stderr}")
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
