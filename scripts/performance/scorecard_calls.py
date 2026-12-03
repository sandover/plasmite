"""Measure checked CLI and MCP calls, with setup outside the timed interval."""

from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
from statistics import median, quantiles
import subprocess
import sys
import tempfile
from time import perf_counter_ns

from bench_local_load import start_network
from bench_retained_reads import child, emit, object_line
from bench_transport_comparison import HttpsMcp


MCP_VERSION = "2025-11-25"


def timed(call):
    start = perf_counter_ns()
    result = call()
    return result, perf_counter_ns() - start


def cli_call(command, environment=None):
    return subprocess.check_output(command, env=environment, timeout=90, encoding="utf-8").strip()


def cli_samples(build, directory, count):
    pool = directory / "calls.plasmite"
    cli_call([build.paths[0], "pool", "create", pool])
    if build.format == "binary":
        history = ["follow", pool, "--no-follow", "--tail", "1"]
    else:
        history = ["fetch", pool, "--last", "1"]
    results = {"CLI feed process": [], "CLI read process": []}
    for index in range(count + 1):
        payload = {"id": index, "text": "event"}
        write = [build.paths[0], "feed", pool, "--format", "json", json.dumps(payload)]
        read = [build.paths[0], *history, "--format", "json"]
        receipt_text, feed_ns = timed(lambda: cli_call(write))
        message_text, read_ns = timed(lambda: cli_call(read))
        receipt, message = json.loads(receipt_text), json.loads(message_text)
        if (receipt["seq"] != index + 1 or message["seq"] != receipt["seq"]
                or message["time"] != receipt["time"] or message["data"] != payload):
            raise ValueError("CLI process returned the wrong record")
        if index:
            results["CLI feed process"].append(feed_ns)
            results["CLI read process"].append(read_ns)
    return results


def runner_samples(build, directory, network, unavailable):
    results = []
    for runner in ("uvx", "npx"):
        version = build.version.split()[-1]
        executable = shutil.which(runner + (".cmd" if runner == "npx" and os.name == "nt" else ""))
        reason = unavailable.get((build.label, runner))
        if not executable:
            reason = reason or f"{runner} is not installed on the host"
        if reason:
            results.extend({"metric": f"{runner} {state} start", "cache": state, "reason": reason}
                           for state in ("cold", "warm"))
            continue
        runner_version = cli_call([executable, "--version"])
        environment = {**os.environ,
                       "UV_CACHE_DIR": str(directory / "uv-cache"),
                       "UV_TOOL_DIR": str(directory / "uv-tools"),
                       "UV_TOOL_BIN_DIR": str(directory / "uv-bin"),
                       "npm_config_cache": str(directory / "npm-cache"),
                       "npm_config_prefix": str(directory / "npm-prefix")}
        target = f"plasmite@{version}"
        options = ["--no-build", "--python", sys.executable] if runner == "uvx" else ["-y"]
        command = [executable, *options, target, "--version"]
        for state in ("cold", "warm"):
            output, elapsed = timed(lambda: cli_call(command, environment))
            if output != build.version:
                raise ValueError(f"{runner} selected {output!r}, expected {build.version!r}")
            results.append({"metric": f"{runner} {state} start", "samples_ns": [elapsed],
                            "runtime": runner_version, "cache": state, "network": network})
    return results


@contextmanager
def stdio(build, directory):
    cli_call([build.paths[0], "--dir", directory, "pool", "create", "mcp-calls"])
    with child([build.paths[0], "--dir", directory, "mcp"], stdin=subprocess.PIPE) as process:
        next_id = 0

        def send(method, params):
            nonlocal next_id
            next_id += 1
            emit(process.stdin, {"jsonrpc": "2.0", "id": next_id, "method": method, "params": params})
            reply = object_line(process)
            if reply.get("id") != next_id or "error" in reply:
                raise ValueError(f"MCP {method} returned an unexpected response")
            return reply["result"]

        hello = send("initialize", {"protocolVersion": MCP_VERSION, "capabilities": {},
                                    "clientInfo": {"name": "plasmite-scorecard", "version": "1"}})
        if hello.get("protocolVersion") != MCP_VERSION:
            raise ValueError("stdio MCP negotiated a different protocol")
        emit(process.stdin, {"jsonrpc": "2.0", "method": "notifications/initialized"})
        def tool(name, arguments):
            result = send("tools/call", {"name": name, "arguments": arguments})
            if result.get("isError"):
                raise ValueError(f"MCP tool {name} returned an error")
            return result["structuredContent"]
        yield tool
        process.stdin.close()
        if process.wait(timeout=5):
            raise ValueError("stdio MCP did not shut down cleanly")


@contextmanager
def https(build, directory, client_id):
    with ExitStack() as stack:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        origins, access, pools, _ = start_network(
            stack, build.paths[0], directory, https=True, udp=False, udp_follow=False, shared_port=port,
        )
        command = [build.paths[0], "--dir", pools]
        cli_call([*command, "pool", "create", "mcp-calls"])
        key = json.loads(cli_call([*command, "access", "invite", "scorecard-mcp", "--format", "json"],
                                  {**os.environ, **access}))["access_key"]
        identity = pools / ".plasmite-serve" / "identity.json"
        with identity.open(encoding="utf-8") as source:
            cert = identity.parent / json.load(source)["cert_file"]
        client = HttpsMcp(origins["https"] + "/mcp", key, client_id, str(cert), MCP_VERSION)
        stack.callback(client.close)
        yield client.tool


def mcp_samples(build, tool, count, transport):
    results = {f"MCP {transport} feed call": [], f"MCP {transport} fetch call": []}
    for index in range(count + 1):
        payload = {"id": index, "text": "event"}
        receipt, feed_ns = timed(lambda: tool("plasmite_feed", {"pool": "mcp-calls", "data": payload}))
        if build.format == "binary":
            receipt = receipt["message"]
            selection = {"seq": receipt["seq"]}
        else:
            selection = {"since": receipt["seq"], "count": 1}
        reply, read_ns = timed(lambda: tool("plasmite_fetch", {"pool": "mcp-calls", **selection}))
        message = reply["message"] if build.format == "binary" else reply["messages"][0]
        if receipt["seq"] != index + 1 or message["seq"] != receipt["seq"] or message["data"] != payload:
            raise ValueError("MCP returned the wrong message")
        if index:
            results[f"MCP {transport} feed call"].append(feed_ns)
            results[f"MCP {transport} fetch call"].append(read_ns)
    return results


def call_trials(builds, args, name, output):
    count = 3 if args.smoke else 50
    unavailable = {(label, surface): reason for label, surface, reason in args.unavailable}
    for index in range(args.rounds):
        for build in builds if index % 2 == 0 else reversed(builds):
            with tempfile.TemporaryDirectory(prefix="plasmite-call-", dir=output) as scratch:
                directory = Path(scratch)
                if name == "runner-start":
                    results = runner_samples(build, directory, args.network, unavailable)
                elif name == "cli-call":
                    results = [{"metric": key, "samples_ns": values}
                               for key, values in cli_samples(build, directory, count).items()]
                else:
                    direct = name == "mcp-https"
                    if direct and build.format != "binary" and not args.mcp_client_id:
                        results = [{"metric": f"MCP HTTPS {tool} call",
                                    "reason": "No benchmark Client ID Metadata Document supplied"}
                                   for tool in ("feed", "fetch")]
                    else:
                        session = (https(build, directory, args.mcp_client_id if build.format != "binary" else None)
                                   if direct else stdio(build, directory))
                        with session as tool:
                            results = [{"metric": key, "samples_ns": values, "protocol": MCP_VERSION}
                                       for key, values in mcp_samples(
                                           build, tool, count, "HTTPS" if direct else "stdio",
                                       ).items()]
                for result in results:
                    if samples := result.get("samples_ns"):
                        result["p50_ns"] = median(samples)
                        result["p95_ns"] = (quantiles(samples, n=20, method="inclusive")[-1]
                                              if len(samples) > 1 else samples[0])
                    yield {"build": build.label, "round": index, **result}
