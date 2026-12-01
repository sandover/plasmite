# HTTP owned views

## Checked JSON forwarding in 2.0

Five alternating Mac ARM64 rounds compared optimized 1.3.0, `b1fc1b2`
before the change, and `fbdd976b` after it. Each round forwarded and
verified 2,048 small messages or 512 messages with 16 KiB of text. The
reader checked every destination sequence, payload and tag. The 2.0 runs
also checked carried source and the HTTPS destination's verified sender.

| Workflow | 1.3.0 | Before | After |
| --- | ---: | ---: | ---: |
| Small JSON, local CLI | 48,751 | 222,915 | 214,604 |
| Small JSON, HTTPS CLI | 5,731 | 78,229 | 73,301 |
| Small JSON, local Python | 42,133 | 119,186 | 119,793 |
| Small JSON, HTTPS Python | Unavailable | 5,580 | 5,591 |
| 16 KiB text, local CLI | 6,702 | 21,223 | 21,153 |
| 16 KiB text, HTTPS CLI | 2,014 | 7,184 | 7,953 |
| 16 KiB text, local Python | 6,957 | 52,975 | 52,367 |
| 16 KiB text, HTTPS Python | Unavailable | 4,062 | 4,213 |

Rates are median verified messages per second. HTTPS 16 KiB forwarding
improved by 12% in the CLI and 5% in Python at the median of paired
changes. The small local CLI result decreased by 4% with overlapping
ranges. The 1.3 Python local lane forwards the decoded object and tags.
The 2.0 lane forwards the message view, and the 2.0 HTTPS CLI groups
feeds into requests. The figures cover the complete forwarding paths.

Restore the driver, hashes, and sample ranges with
`python3 scripts/benchmark_catalog.py restore http-views checked-forwarding-mac PATH`.

## Historical append study

This historical HTTP append study measured retaining the Lite3 owner. The previous client exported
that encoding, freed its owner, then copied and validated the same bytes after
receiving the server's identity. Keeping the owner removes that second acquisition.
Whole-message forwarding also shares the caller's owner. The transport body stays
an independent buffer; failed requests free only newly built, unpublished owners.

Five alternating process pairs use one fixed server, 300 calls per lane and three
repeats per process. Both clients use the same portable Wasm artifact. Tests and
builds stopped during timing. The fixtures contain JSON-safe values, so both
paths request the same application data. Each append returns committed identity
and permits reading the selected field. Setup and complete verification sit
outside timing. See [build fingerprints](environment.json), [raw runs](#archived-evidence "runs.json")
and client/server sources (outside Git).

## Removing repeated acquisition

These medians include encoding, HTTP, storage, receipt handling and selected-field
access. Combined CPU sums the client and server counters for each measured lane.

| Input | Append before/after µs | Combined CPU before/after µs | Forward before/after µs |
| --- | ---: | ---: | ---: |
| Small | 141.62 / 141.32 | 201.02 / 194.15 | 134.33 / 127.67 |
| Wide | 266.57 / 262.67 | 383.21 / 347.39 | 181.83 / 174.82 |
| 64 KiB string | 212.20 / 208.56 | 321.39 / 321.45 | 197.12 / 187.06 |
| 4,096 objects | 1,922.27 / 1,698.38 | 3,432.57 / 3,232.38 | 882.91 / 692.91 |

The object-array append improves in every pair: 10–15% less elapsed time and
1–12% less combined CPU. Forwarding that array takes 17–23% less elapsed time.
Small and wide append changes overlap run variation; their per-pair CPU changes
also cross zero. Unchanged get lanes show CPU variation despite stable elapsed
time. Treat narrow CPU differences with that limit.

## Comparing complete application paths

The retained client appends and reads one field in 1,698 µs for the object array,
versus 2,763 µs through the JSON API: 39% less elapsed time. Its combined CPU still
costs 3,232 versus 3,066 µs, about 5% more. The Lite3 array occupies 589,952 bytes;
JSON represents these small objects more compactly. Sending fewer transformations
does not guarantee fewer wire bytes or lower CPU.

Wide append takes 263 versus 435 µs through JSON. A 64 KiB string takes 209 versus
318 µs. Small append takes about 141–143 µs through either API. Full native reads
still incur materialization: the array costs 2,364 versus 2,127 µs of combined
CPU through JSON, and the string costs 387 versus 339 µs. Views suit selected reads and
unchanged forwarding; applications that need complete native objects should
measure that requested result.

The measured server saved the cost of formatting an echoed message by sending
HTTP 204 with sequence and nanosecond headers to clients that requested
`application/x-plasmite-identity`. Those protocol controls apply to the historical
builds for this study.

## Reproduce

Use the historical runner from `a6f115cb` with the builds in the
[environment record](environment.json).

```sh
git show a6f115cb:bindings/node/scripts/bench_http_views.js >/tmp/plasmite-http-views.js
PLASMITE_BENCH_BINDING=/path/to/historical/node-package \
  node /tmp/plasmite-http-views.js URL OUTPUT 300 3
```

The current runner at `bindings/node/scripts/bench_http_views.js` exercises
receipt feeds from objects and JSON bytes, message forwarding, selected
reads, and complete native reads. It checks each append path by fetching the
committed payload before timing. Use it against a disposable server directory.

For server CPU on either runner, compile `scripts/process_cpu_macos.c` with
`cc -O2 -Wall -Wextra -Werror` and set `PLASMITE_BENCH_SERVER_PID` and
`PLASMITE_SERVER_CPU_PROBE`.

The CPU helper samples the server outside the client's timed region. Client CPU
includes runtime background and garbage-collection work and can exceed elapsed
time when threads run together. These sequential loopback measurements do not
establish network throughput or multi-client capacity.

Historical source snapshots and full build logs stay outside Git. This report
keeps the scripts, summaries and readable results.

## Archived evidence

Restore the saved raw samples into an empty directory. The archive
preserves the original paths under `docs/performance`.

```sh
python3 scripts/benchmark_catalog.py restore http-views historical-samples /tmp/plasmite-http-views
```

See the [evidence store guide](../../README.md) for archive checks and setup.
