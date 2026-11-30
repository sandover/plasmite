"""Compare UDP JSON, selected fields and native data with verified delivery.

The peer sends one DATA at a time using a test-only queue. This measures the
receive/conversion boundary, not saturation throughput or packet-loss behavior.
Run each lane in a fresh process with the same fixed release library.
"""
import argparse
import hashlib
import json
import queue
import socket
import threading
import time
from pathlib import Path

import plasmite
from plasmite._views import VIEW_BACKEND


def run(lane, fixture, count):
    data = {"metrics": {"power": 42}, "samples": [1, 2, 3, 4]}
    if fixture == "wide":
        data.update({f"field{i}": "x" * 64 for i in range(128)})
    elif fixture == "text32k":
        data["text"] = "x" * 32768
    elif fixture == "array":
        data["samples"] = list(range(1000))
    payload = json.dumps(data, separators=(",", ":"))

    def data_line(seq):
        return (
            f'{{"seq":{seq},"time":"1970-01-01T00:00:00.123456789Z",'
            f'"meta":{{"tags":["source"]}},"data":{payload}}}\n'
        ).encode("utf-8")

    assert len(data_line(count + 1)) + 24 <= 65507
    permit = queue.Queue(maxsize=1)
    errors = []
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
        # Match production socket capacity, including macOS's small send default.
        peer.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 128 * 1024)
        peer.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 128 * 1024)
        peer.bind(("127.0.0.1", 0))
        peer.settimeout(10)

        def serve():
            try:
                request, address = peer.recvfrom(4096)
                subscription = request[8:24]

                def send(op, body):
                    peer.sendto(b"\0PUDP\x02" + bytes([op, 0]) + subscription + body, address)

                send(3, b'{"cookie":{"expires_ms":10000,"mac":"bench"}}')
                peer.recvfrom(4096)
                for seq in range(1, count + 2):
                    if seq > 1:
                        permit.get(timeout=10)
                    send(7, data_line(seq))
            except BaseException as error:
                errors.append(error)

        worker = threading.Thread(target=serve)
        worker.start()
        try:
            with plasmite.UdpClient(f"udp://127.0.0.1:{peer.getsockname()[1]}") as client:
                with client.open("source") as pool:
                    with pool.follow(since=1) as stream:
                        warm = stream.next_event(wait=1)
                        assert isinstance(warm, plasmite.Message)
                        assert warm.seq == 1
                        cpu, thread_cpu, start = time.process_time_ns(), time.thread_time_ns(), time.perf_counter_ns()
                        checksum = 0
                        for seq in range(2, count + 2):
                            permit.put(True)
                            event = stream.next_event(wait=1)
                            assert isinstance(event, plasmite.Message)
                            assert event.seq == seq and event.time == 123456789
                            if lane == "json":
                                checksum += len(event.json)
                            elif lane == "selected":
                                checksum += event.field("metrics")["power"]
                            else:
                                checksum += event.data["metrics"]["power"]
                        elapsed = time.perf_counter_ns() - start
                        used_cpu = time.process_time_ns() - cpu
                        used_thread_cpu = time.thread_time_ns() - thread_cpu
            # Verify the entire final value after closing native handles.
            assert event.data == data
            assert event.tags == ["source"]
            if lane == "json":
                assert event.json.encode("utf-8") + b"\n" == data_line(count + 1)

        finally:
            worker.join(timeout=11)
            assert not worker.is_alive()
        if errors:
            raise errors[0]
    expected = sum(len(data_line(seq)) - 1 for seq in range(2, count + 2)) if lane == "json" else count * 42
    assert checksum == expected
    encoded = payload.encode("utf-8")
    return {"lane": lane, "fixture": fixture, "count": count, "json_data_bytes": len(encoded),
            "ns_per_message": elapsed / count, "process_cpu_ns_per_message": used_cpu / count,
            "reader_cpu_ns_per_message": used_thread_cpu / count, "checksum": checksum,
            "json_data_sha256": hashlib.sha256(encoded).hexdigest(), "backend": VIEW_BACKEND,
            "limits": ["one DATA in flight; test queue pacing included", "process CPU includes the peer thread",
                       "JSON lane requests the complete envelope; native lane decodes the complete application object"]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lane", choices=["json", "selected", "native"])
    parser.add_argument("fixture", choices=["small", "wide", "text32k", "array"])
    parser.add_argument("--count", type=int, default=1000)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.count <= 0:
        parser.error("count must be positive")
    result = json.dumps(run(args.lane, args.fixture, args.count), indent=2) + "\n"
    if args.output:
        args.output.write_text(result)
    else:
        print(result, end="")
