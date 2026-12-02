#!/usr/bin/env python3
"""Check an installed CLI's exit codes, secure startup, and shutdown.

Requires only Python 3.10+ and its standard library.
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager
import ctypes
import http.client
import json
import os
from pathlib import Path
import re
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import time

WINDOWS = os.name == "nt"
CONSOLE_INTERRUPTED = 0xC000013A


def prepare_console():
    if WINDOWS:
        kernel = ctypes.windll.kernel32
        if kernel.GetConsoleCP() and not kernel.FreeConsole():
            raise ctypes.WinError()
        if not kernel.AllocConsole():
            raise ctypes.WinError()
        if not kernel.SetConsoleCtrlHandler(None, False):
            raise ctypes.WinError()


def checked_command(command, options, args, code=0, kind=None, *, input=None):
    invocation = [*command, *args]
    result = subprocess.run(invocation, **options, text=True, capture_output=True,
                            input=input, timeout=60)
    if result.returncode != code:
        raise RuntimeError(f"{invocation} exited {result.returncode}, expected {code}: {result.stderr}")
    if kind is None:
        if result.stderr:
            raise RuntimeError(f"{invocation} wrote unexpected stderr: {result.stderr}")
    else:
        try:
            reported = json.loads(result.stderr)["error"]["kind"]
        except (ValueError, KeyError, TypeError) as error:
            raise RuntimeError(f"{invocation} did not report {kind}: {result.stderr}") from error
        if reported != kind:
            raise RuntimeError(f"{invocation} reported {reported}, expected {kind}: {result.stderr}")
    return result.stdout


def check_exit_codes(command, options, root):
    pool_dir = root / "exit-codes"
    cli = [*command, "--dir", str(pool_dir), "--format", "json"]
    checked_command(cli, options, ["pool", "create", "check", "--size", "128K"])
    checked_command(cli, options, ["--wrong-option"], 2, "Usage")
    checked_command(cli, options, ["feed", "check", "{invalid"], 2, "Usage")
    checked_command(cli, options, ["fetch", "missing"], 3, "NotFound")
    checked_command(cli, options, ["pool", "create", "check"], 4, "AlreadyExists")
    (pool_dir / "broken.plasmite").write_bytes(b"broken pool")
    checked_command(cli, options, ["fetch", "broken"], 7, "Corrupt")
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        addr = f"127.0.0.1:{listener.getsockname()[1]}"
        checked_command(cli, options, ["serve", "--bind", addr, "--remote-bind", "127.0.0.1:0"], 8, "Io")
    checked_command(cli, options, ["follow", "check", "--timeout", "20ms"])
    checked_command(cli, options, ["mcp"], input="")
    message = json.dumps({"message": "x" * 4096}) + "\n"
    checked_command(cli, options, ["feed", "check"], input=message * 50)
    checked_command(cli, options, ["fetch", "check", "1"], 9, "RetentionGap")
    if not WINDOWS and os.geteuid() != 0:
        mode = pool_dir.stat().st_mode & 0o777
        pool_dir.chmod(0o500)
        try:
            result = json.loads(checked_command(cli, options, ["pool", "delete", "check"], 6))
            if result["failed"][0]["error"]["kind"] != "Permission":
                raise RuntimeError(f"pool delete did not report Permission: {result}")
        finally:
            pool_dir.chmod(mode)


def start_process(command, options, stdout, stderr):
    group = {} if WINDOWS else {"start_new_session": True}
    return subprocess.Popen(command, **options, **group, stdin=subprocess.DEVNULL,
                            stdout=stdout, stderr=stderr)


def interrupt_and_wait(process):
    if not WINDOWS:
        os.killpg(process.pid, signal.SIGINT)
        return process.wait(timeout=15)
    # Ctrl-C goes to the private console. Ignore it in this test process after
    # starting the child, so the child doesn't inherit that setting.
    kernel = ctypes.windll.kernel32
    if not kernel.SetConsoleCtrlHandler(None, True):
        raise ctypes.WinError()
    try:
        if not kernel.GenerateConsoleCtrlEvent(0, 0):
            raise ctypes.WinError()
        return process.wait(timeout=15)
    finally:
        kernel.SetConsoleCtrlHandler(None, False)


def cleanup_process(process):
    if WINDOWS:
        if process.poll() is None:
            subprocess.run(["taskkill", "/pid", str(process.pid), "/t", "/f"], capture_output=True)
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait(timeout=5)


def check_stream_interrupts(command, options, root):
    cli = [*command, "--dir", str(root / "exit-codes"), "--format", "json"]
    checked_command(cli, options, ["feed", "check", '{"lifecycle":"ready"}'])
    expected = (CONSOLE_INTERRUPTED,) if WINDOWS else (-signal.SIGINT, 128 + signal.SIGINT)
    for subcommand in ("follow", "duplex"):
        stdout = root / "stream-stdout"
        stderr = root / "stream-stderr"
        with stdout.open("wb") as out, stderr.open("wb") as err:
            process = start_process([*cli, subcommand, "check", "--last", "1"], options, out, err)
        try:
            deadline = time.monotonic() + 15
            while b'"lifecycle":"ready"' not in stdout.read_bytes():
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"{subcommand} did not start: {stderr.read_text()}")
                time.sleep(0.05)
            code = interrupt_and_wait(process)
            if code not in expected or stderr.stat().st_size:
                raise RuntimeError(f"{subcommand} exit {code}, expected {expected} and quiet stderr: {stderr.read_text()}")
        finally:
            cleanup_process(process)


def check_mcp_disconnect(command, options, root):
    cli = [*command, "--dir", str(root / "exit-codes"), "mcp"]
    request = {
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                   "clientInfo": {"name": "lifecycle-smoke", "version": "1"}},
    }
    with subprocess.Popen(cli, **options, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
        try:
            process.stdout.close()
            process.stdin.write(json.dumps(request) + "\n")
            process.stdin.flush()
            # Keep stdin open until the server has handled the broken reply pipe.
            code = process.wait(timeout=10)
            stderr = process.stderr.read()
            if code != 0 or stderr:
                raise RuntimeError(f"MCP disconnect exit {code}, expected 0 and quiet stderr: {stderr}")
        finally:
            if process.poll() is None:
                process.kill()


@contextmanager
def foreground_server(command, options, root, server_dir, *, interrupt, exit_codes=(0,)):
    ready_file = root / "ready"
    ready_file.unlink(missing_ok=True)
    stderr = root / "server-stderr"
    stdout = root / "server-stdout"
    with stdout.open("wb") as out, stderr.open("wb") as err:
        process = start_process(
            [
                *command,
                "--dir",
                str(server_dir),
                "serve",
                "--ready-file",
                str(ready_file),
                "--bind",
                "127.0.0.1:0",
                "--remote-bind",
                "127.0.0.1:0",
            ],
            options, out, err,
        )

    try:
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if process.poll() is not None:
                break
            if ready_file.is_file():
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("server did not publish its HTTPS listener address")
        if not ready_file.is_file():
            raise RuntimeError("server exited before it published readiness")
        check_health(server_dir, ready_file)
        startup = stderr.read_text(encoding="utf-8")
        local = re.search(r"^Local: (http://127\.0\.0\.1:(\d+)/ui)$", startup, re.MULTILINE)
        if local is None:
            raise RuntimeError("server did not print its local listener address")
        yield local[1]
        if WINDOWS or interrupt:
            code = interrupt_and_wait(process)
        else:
            # Supervisors can signal only the launcher PID.
            process.terminate()
            code = process.wait(timeout=15)
        if code not in exit_codes:
            raise RuntimeError(f"server exited {code}, expected one of {exit_codes}")
        summaries = ("Serving ", "Local: ", "Remote listener: ", "Remote HTTPS: ", "Create access: ")
        lines = startup.splitlines()
        if len(lines) != len(summaries) or not all(line.startswith(prefix) for line, prefix in zip(lines, summaries)):
            raise RuntimeError("server printed unexpected startup diagnostics")
        for port in (int(local[2]), int(ready_file.read_text().strip().rsplit(":", 1)[1])):
            deadline = time.monotonic() + 2
            while True:
                with socket.socket() as connection:
                    connection.settimeout(0.25)
                    if connection.connect_ex(("127.0.0.1", port)) != 0:
                        break
                if time.monotonic() >= deadline:
                    raise RuntimeError(f"listener on {port} still accepts connections after shutdown")
                time.sleep(0.05)
        if stderr.read_text(encoding="utf-8") != startup or stdout.stat().st_size:
            raise RuntimeError("server printed unexpected output during its lifecycle")
    except (Exception, KeyboardInterrupt) as error:
        raise RuntimeError(f"{error}\n{stderr.read_text(encoding='utf-8', errors='replace')}") from error
    finally:
        cleanup_process(process)


def check_health(server_dir: Path, ready_file: Path) -> None:
    address = ready_file.read_text(encoding="utf-8").strip()
    port = int(address.rsplit(":", 1)[1])
    state_dir = server_dir / ".plasmite-serve"
    identity = json.loads((state_dir / "identity.json").read_text(encoding="utf-8"))
    certificate = state_dir / identity["cert_file"]
    context = ssl.create_default_context(cafile=str(certificate))
    deadline = time.monotonic() + 5
    while True:
        connection = http.client.HTTPSConnection("localhost", port, context=context, timeout=2)
        try:
            connection.request("GET", "/healthz")
            response = connection.getresponse()
            body = json.loads(response.read())
            if response.status != 200 or body != {"ok": True}:
                raise RuntimeError("HTTPS health check returned an unexpected response")
            return
        except ConnectionError:
            if time.monotonic() >= deadline:
                raise RuntimeError("HTTPS health check did not respond")
            time.sleep(0.05)
        finally:
            connection.close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--armv7-sysroot", type=Path, help="run the CLI through qemu-arm")
    launch = parser.add_mutually_exclusive_group(required=True)
    launch.add_argument("--cli", type=Path, help="path to the native executable")
    launch.add_argument("--node-shim", type=Path, help="path to the JavaScript package bin")
    launch.add_argument("--python-module", action="store_true", help="launch the installed Python package module")
    args = parser.parse_args()
    if sys.version_info < (3, 10):
        parser.error("Python 3.10 or newer is required")
    scratch = args.scratch.resolve()
    scratch.mkdir(parents=True, exist_ok=True)
    if args.python_module:
        command = [sys.executable, "-m", "plasmite._cli"]
    else:
        cli = (args.cli or args.node_shim).resolve()
        if not cli.is_file():
            parser.error(f"installed CLI not found: {cli}")
        command = [str(cli)]
        if args.armv7_sysroot:
            command = ["qemu-arm", "-L", str(args.armv7_sysroot), *command]
        if args.node_shim:
            command.insert(0, "node")

    try:
        prepare_console()
        with tempfile.TemporaryDirectory(prefix="packaged-serve-", dir=scratch) as temporary:
            root = Path(temporary)
            server_dir = root / "server"
            server_dir.mkdir()
            options = {"cwd": root, "env": os.environ.copy()}
            check_exit_codes(command, options, root)
            check_mcp_disconnect(command, options, root)
            check_stream_interrupts(command, options, root)
            for interrupt in (False, True):
                with foreground_server(command, options, root, server_dir, interrupt=interrupt):
                    pass
        print("[smoke] packaged CLI exit codes, secure startup, shutdown and restart passed")
    except (
        OSError,
        ValueError,
        KeyError,
        json.JSONDecodeError,
        http.client.HTTPException,
        RuntimeError,
    ) as error:
        print(f"[smoke] packaged secure server failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
