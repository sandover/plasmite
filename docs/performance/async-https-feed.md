# Python async publishing over HTTPS

Python's async client reuses one idle connection for consecutive feeds.
Each write still presents its current access key. The client reconnects
before sending if the previous connection has closed or its certificate
has expired. If the connection fails after sending, the caller gets an
error and can check the pool before retrying.

Five alternating pairs on Apple silicon used CPython 3.14.10 with the
native extension and the same server binary on loopback. Each trial
warmed the connection, then sent 250 messages through an open pool. A
separate reader checked every sequence, sender and payload. The figures
show median throughput and the median of each trial's p95 receipt latency.

| Workload | Baseline messages/s | Reuse messages/s | Baseline p95 | Reuse p95 |
| --- | ---: | ---: | ---: | ---: |
| JSON heartbeat | 1,718 | 4,699 | 0.750 ms | 0.256 ms |
| 16 KiB of Python bytes | 1,634 | 4,112 | 0.771 ms | 0.301 ms |

A separate run counted TCP connections. After warmup, the baseline opened
50 connections for 50 writes on each workload. The candidate opened zero
additional connections. The timed runs connected directly to the server.

The archive (evidence archive `python-async-https-feed-2026-11-22.tar.gz`) contains the
samples, the comparison runner, the connection-counting probe, the source
patch against `8c636a4`, and the artifact hashes. Restore it with
`python3 scripts/benchmark_catalog.py restore python-async-https-feed mac OUTPUT`.
Stage the release CLI as `plasmite` and the matching client libraries in
`baseline/` and `candidate/` beside the scripts. Set `PYTHONPATH` to the
source bindings with the native extension built and run `python3 compare.py`.
Pass `--count-connections` for the separate socket check.
