"""Measure checked delivery to many HTTPS followers on one host."""

import asyncio
from contextlib import ExitStack
from dataclasses import dataclass
import json
import os
from pathlib import Path
import ssl
import tempfile
from time import perf_counter, process_time

from bench_local_load import Build as LiveBuild, create, quantile, start_network
from performance.scorecard_calls import cli_call


@dataclass
class Delivery:
    payload: dict
    started: float
    received: int = 0
    late: int = 0
    last_ms: float = 0


async def measure(httpx, client, process, path, legacy, readers, rate, count):
    deliveries = {}
    reader_errors = []
    read_path = f"{path}/tail" if legacy else f"{path}/follow"
    write_path = f"{path}/append" if legacy else f"{path}/feed"
    ready = [asyncio.Event() for _ in range(readers)]
    period = 1 / rate
    opened = 0

    async def watch(index):
        nonlocal opened
        try:
            async with client.stream("GET", read_path, params={"since": 1}) as response:
                response.raise_for_status()
                opened += 1
                ready[index].set()
                expected = 1
                async for line in response.aiter_lines():
                    message = json.loads(line)
                    delivery = deliveries.get(expected)
                    data = message.get("data")
                    if (type(message.get("seq")) is not int or message["seq"] != expected
                            or delivery is None or data != delivery.payload or type(data["id"]) is not int
                            or message.get("meta", {}).get("tags") != []):
                        raise ValueError(f"expected record {expected} with matching payload and tags")
                    elapsed = perf_counter() - delivery.started
                    delivery.received += 1
                    delivery.late += elapsed > period
                    delivery.last_ms = max(delivery.last_ms, elapsed * 1_000)
                    if expected == count:
                        return
                    expected += 1
                raise ValueError(f"stream ended before record {expected}")
        except httpx.HTTPStatusError as error:
            reader_errors.append(f"HTTP {error.response.status_code} {error.response.reason_phrase}")
        except (httpx.HTTPError, ValueError) as error:
            reader_errors.append(str(error) or type(error).__name__)
        finally:
            ready[index].set()

    def cpu_seconds():
        cpu = process.cpu_times()
        return cpu.user + cpu.system

    tasks = [asyncio.create_task(watch(index)) for index in range(readers)]
    try:
        try:
            await asyncio.wait_for(asyncio.gather(*(event.wait() for event in ready)), timeout=20)
        except TimeoutError:
            reader_errors.append("readers did not open within 20 seconds")
        if reader_errors:
            return {"opened": opened, "reader_errors": reader_errors, "committed": 0}
        start_cpu = cpu_seconds()
        start_client_cpu = process_time()
        start = perf_counter()
        peak_rss = 0
        for seq in range(1, count + 1):
            await asyncio.sleep(max(0, start + (seq - 1) * period - perf_counter()))
            if (seq - 1) % rate == 0:
                peak_rss = max(peak_rss, process.memory_info().rss)
            payload = {"id": seq, "text": "watcher" * 8}
            deliveries[seq] = Delivery(payload, perf_counter())
            response = await client.post(write_path, json={"data": payload, "tags": []}, timeout=15)
            response.raise_for_status()
            receipt = response.json()
            if legacy:
                receipt = receipt["message"]
            if receipt["seq"] != seq:
                raise ValueError("writer receipt sequence differed from the scheduled sequence")
        write_duration = max(perf_counter() - start, count * period)
        _, pending = await asyncio.wait(tasks, timeout=3)
        if pending:
            reader_errors.append(f"{len(pending)} readers still waiting after the drain window")
        duration = perf_counter() - start
        complete = [item.last_ms for item in deliveries.values() if item.received == readers]
        return {
            "opened": opened, "committed": count, "reader_errors": reader_errors,
            "missing": readers * count - sum(item.received for item in deliveries.values()),
            "late": sum(item.late for item in deliveries.values()),
            "committed_per_second": count / write_duration,
            "p95_ms": quantile(complete, .95), "server_rss_mib": peak_rss / (1 << 20),
            "server_core_percent": (cpu_seconds() - start_cpu) * 100 / duration,
            "client_core_percent": (process_time() - start_client_cpu) * 100 / duration,
            "deliveries": [[seq, item.received, item.late, item.last_ms] for seq, item in deliveries.items()],
        }
    finally:
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)


def trials(builds, args, output):
    try:
        import httpx
        import psutil
    except ImportError as error:
        raise ValueError("serve-readers uses httpx and psutil; run with uv run --with psutil --with httpx") from error
    live_builds = [LiveBuild.from_args(build.runner_args()[1:]) for build in builds]
    counts, rates, seconds = ([2], [5], 1) if args.smoke else ([64, 256, 1024], [20, 100], 5)
    for repeat in range(args.rounds):
        for readers in counts:
            for rate in rates:
                for build in live_builds if repeat % 2 == 0 else reversed(live_builds):
                    with tempfile.TemporaryDirectory(dir=output, prefix="watchers-") as directory, ExitStack() as stack:
                        origins, access, pools, server = start_network(
                            stack, build.cli, Path(directory), https=True, udp=False,
                            udp_follow=False, enroll_local=False, dns_loopback=False,
                        )
                        create(build, pools / "watchers.plasmite", 1 << 20)
                        invite = cli_call([build.cli, "--dir", pools, "access", "invite",
                                           "watcher-benchmark", "--format", "json"], {**os.environ, **access})
                        token = json.loads(invite)["access_key"].rsplit(".", 1)[1]
                        state = pools / ".plasmite-serve"
                        identity = json.loads((state / "identity.json").read_text(encoding="utf-8"))
                        context = ssl.create_default_context(cafile=str(state / identity["cert_file"]))
                        legacy = build.pool_format == "binary"

                        async def exercise():
                            async with httpx.AsyncClient(
                                base_url=origins["https"], verify=context, trust_env=False,
                                headers={"Authorization": f"Bearer {token}"},
                                timeout=httpx.Timeout(15, read=None),
                                limits=httpx.Limits(max_connections=readers + 1, max_keepalive_connections=1),
                            ) as client:
                                path = "/v0/pools/watchers" if legacy else "/pools/watchers"
                                return await asyncio.wait_for(measure(
                                    httpx, client, psutil.Process(server.pid), path, legacy,
                                    readers, rate, rate * seconds,
                                ), timeout=45)

                        try:
                            result = asyncio.run(exercise())
                        except TimeoutError:
                            result = {"error": "Reader trial exceeded 45 seconds"}
                        except httpx.HTTPError as error:
                            detail = str(error) or type(error).__name__
                            result = {"error": f"HTTPS writer failed ({detail})"}
                    yield {"build": build.name, "round": repeat, "readers": readers, "rate": rate,
                           "seconds": seconds, **result}
