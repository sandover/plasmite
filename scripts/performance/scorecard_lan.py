"""Compare physical LAN delivery using one clock on the receiving-ack peer."""

from contextlib import ExitStack, contextmanager
import json
from pathlib import Path
import platform
import shlex
import socket
from statistics import median, quantiles
import subprocess
import tempfile
from threading import Thread

from bench_local_load import Build as LiveBuild, create, start_network
from bench_retained_reads import child, object_line
from performance.scorecard_calls import cli_call
from performance.scorecard_lan_peer import message


PEER = Path(__file__).with_name("scorecard_lan_peer.py")
METRICS = ("LAN TCP echo", "LAN HTTPS delivery round trip", "LAN UDP delivery round trip",
           "LAN HTTPS catch-up")


@contextmanager
def staged_peer(args, builds):
    ssh = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5"]
    if args.lan_ssh_config:
        ssh.extend(("-F", args.lan_ssh_config))
    ssh.extend(("--", args.lan_ssh))
    if cli_call([*ssh, "uname -m"]) != platform.machine():
        raise ValueError("the LAN peer must use the same CLI architecture as the server")
    system = cli_call([*ssh, "sw_vers -productVersion; sysctl -n hw.model"]).splitlines()
    if len(system) != 2:
        raise ValueError("expected a Mac LAN peer")
    target = cli_call([*ssh, "mktemp -d -t plasmite-scorecard-lan"])
    quoted = shlex.quote(target)
    if not Path(target).name.startswith("plasmite-scorecard-lan."):
        raise ValueError("unexpected LAN peer scratch path")
    try:
        paths = {}
        for build in builds:
            binary = target + "/" + build.label
            path = shlex.quote(binary)
            with build.paths[0].open("rb") as contents:
                subprocess.run([*ssh, f"cat > {path} && chmod 700 {path}"],
                               stdin=contents, check=True, timeout=30)
            if cli_call([*ssh, f"{path} --version"]) != build.version:
                raise ValueError("the staged CLI returned the wrong version")
            paths[build.label] = binary
        yield ssh, paths, {"os": f"macOS {system[0]}", "model": system[1],
                          "architecture": platform.machine(), "link": args.lan_link}
    finally:
        subprocess.run([*ssh, f"rm -rf -- {quoted}"], check=True, timeout=20)


def listener_for(address):
    listener = socket.socket()
    listener.bind((address, 0))
    listener.listen(1)
    listener.settimeout(20)
    return listener


def call_peer(ssh, request, listener, follow=None):
    command = "python3 -u -c " + shlex.quote(PEER.read_text(encoding="utf-8"))
    observed = []
    send_errors = []

    def acknowledge():
        try:
            link, _ = listener.accept()
            with link:
                if follow is None:
                    for data in iter(lambda: link.recv(4096), b""):
                        link.sendall(data)
                else:
                    while True:
                        row = object_line(follow)
                        if row["data"] == {"end": True}:
                            break
                        identifier = row["data"].get("id")
                        if (type(identifier) is not int or row["data"] != message(identifier)
                                or row["meta"]["tags"]):
                            raise ValueError("LAN follower received a different payload")
                        observed.append((identifier, row["seq"]))
                        try:
                            link.sendall(f"{identifier}\n".encode())
                        except (BrokenPipeError, ConnectionResetError):
                            # The peer has finished its observation interval.
                            pass
        except (OSError, ValueError, RuntimeError) as error:
            send_errors.append(str(error))

    thread = Thread(target=acknowledge, daemon=True)
    thread.start()
    result = subprocess.run([*ssh, command], input=json.dumps(request) + "\n",
                            capture_output=True, encoding="utf-8", timeout=60)
    if result.returncode:
        raise ValueError(f"LAN peer failed ({send_errors}): {result.stderr.strip()}")
    return [json.loads(line) for line in result.stdout.splitlines()], observed, thread, send_errors


def trial(args, build, ssh, peer_cli, directory):
    address = args.lan_bind
    count = 5 if args.smoke else 30
    bind = LiveBuild.from_args(build.runner_args()[1:])
    with tempfile.TemporaryDirectory(prefix="plasmite-lan-", dir=directory) as scratch, ExitStack() as stack:
        with socket.socket() as reserved:
            reserved.bind((address, 0))
            https_port = reserved.getsockname()[1]
        origins, _, pools, _ = start_network(
            stack, bind.cli, Path(scratch), https=True, udp=True, udp_follow=False,
            shared_port=https_port, network_host=address, enroll_local=False,
        )
        command = [bind.cli, "--dir", pools]
        key = json.loads(cli_call([*command, "access", "invite", "wifi-scorecard",
                                  "--format", "json"]))["access_key"]
        pool = pools / "live.plasmite"
        config = {"cli": peer_cli, "host": address, "count": count}
        for transport, metric in zip(("https", "udp"), METRICS[1:3], strict=True):
            create(bind, pool, 1 << 20)
            cli_call([bind.cli, "feed", pool, '{"warmup":true}'])
            lookback = "--tail" if bind.legacy else "--last"
            with child([bind.cli, "follow", pool, lookback, "1", "--format", "json"]) as follow:
                if object_line(follow)["data"] != {"warmup": True}:
                    raise ValueError("LAN follower did not open on the warm-up message")
                with listener_for(address) as listener:
                    request = {**config, "transport": transport, "origin": origins[transport],
                               "port": listener.getsockname()[1]}
                    if transport == "https":
                        request["access_key"] = key
                    replies, received, thread, errors = call_peer(ssh, {transport: request}, listener, follow)
                    cli_call([bind.cli, "feed", pool, '{"end":true}'])
                    thread.join(timeout=5)
                if errors or thread.is_alive():
                    raise ValueError(f"LAN follower failed: {errors}")
            pool.unlink()
            identifiers = [identifier for identifier, _ in received]
            if any(not 0 <= identifier < count for identifier in identifiers):
                raise ValueError("LAN follower received an unexpected identifier")
            seen = set()
            last = -1
            reordered = 0
            for identifier in identifiers:
                if identifier not in seen:
                    reordered += identifier < last
                    last = max(last, identifier)
                    seen.add(identifier)
            if transport == "https" and identifiers != list(range(count)):
                raise ValueError("HTTPS follower did not check every message in order")
            yield {**replies[0], "metric": metric, "checked": len(identifiers),
                   "missing": count - len(seen), "duplicates": len(identifiers) - len(seen),
                   "reordered": reordered, "received": identifiers}
        history = pools / "history.plasmite"
        create(bind, history, 1 << 20)
        count = 1_000 if args.smoke else 9_000
        documents = "".join(json.dumps(message(n)) + "\n" for n in range(1, count + 1))
        subprocess.run([bind.cli, "feed", history, "--format", "json"], input=documents,
                       text=True, stdout=subprocess.DEVNULL, check=True, timeout=30)
        bounds = json.loads(cli_call([bind.cli, "pool", "info", history, "--format", "json"]))["bounds"]
        if not args.smoke and bounds["oldest"] <= 1:
            raise ValueError("LAN history fixture did not fill the pool")
        url = origins["https"] + "/history"
        fetch = ["follow", url, "--no-follow"] if bind.legacy else ["fetch", url]
        peer_code = PEER.read_text(encoding="utf-8")
        connection = {"cli": peer_cli, "origin": origins["https"], "access_key": key,
                      "args": [*fetch, "--format", "json"], "first": bounds["oldest"],
                      "last": bounds["newest"]}
        outcome = subprocess.run(
            [*ssh, "python3 -u -c " + shlex.quote(peer_code)],
            input=json.dumps({"history": connection}) + "\n", check=True,
            stdout=subprocess.PIPE, encoding="utf-8", timeout=60,
        )
        yield {**json.loads(outcome.stdout), "metric": METRICS[3]}


def echo_trial(args, ssh):
    with listener_for(args.lan_bind) as listener:
        config = {"host": args.lan_bind, "port": listener.getsockname()[1],
                  "count": 5 if args.smoke else 30}
        replies, _, thread, errors = call_peer(ssh, {"echo": config}, listener)
        thread.join(timeout=3)
        if errors or thread.is_alive():
            raise ValueError(f"TCP echo peer failed: {errors}")
    return {**replies[0], "metric": METRICS[0]}


def percentiles(sample):
    values = sample["samples_ns"]
    if not values:
        return {"reason": "No message acknowledgement reached the sender"}
    return {"p50_ns": median(values),
            "p95_ns": quantiles(values, n=20, method="inclusive")[-1] if len(values) > 1 else values[0]}


def lan_trials(builds, args, output):
    if not args.lan_ssh:
        yield {"build": "network", "metric": METRICS[0], "reason": "No second LAN host supplied"}
        for build in builds:
            for metric in METRICS[1:]:
                yield {"build": build.label, "metric": metric, "reason": "No second LAN host supplied"}
        return
    with staged_peer(args, builds) as (ssh, paths, peer):
        for index in range(args.rounds):
            echo = echo_trial(args, ssh)
            yield {"build": "network", "round": index, "peer": peer, **echo, **percentiles(echo)}
            for build in builds if index % 2 == 0 else reversed(builds):
                for sample in trial(args, build, ssh, paths[build.label], output):
                    yield {"build": build.label, "round": index, "peer": peer, **sample,
                           **percentiles(sample)}
