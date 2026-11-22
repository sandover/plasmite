# Plasmite with an optional plaintext pool

Use a plaintext pool when you want people and tools to read the retained
messages from the file. Binary pools remain the default. The CLI and the Rust,
C, Python, JavaScript, and Go bindings open both kinds of pool through the
existing message operations.

For a concrete example, create a pool that describes what a weather sensor
writes:

```sh
plasmite pool create --text --size 1M \
  --about 'Roof weather station. temp_c is air temperature in Celsius.' \
  --example '{"temp_c":21.5}' weather
plasmite feed weather '{"temp_c":21.5}'
plasmite pool info weather
```

Both `pool info` and the file carry the description and example. A built-in
guide explains how to find retained messages and what their envelope fields
mean. If Plasmite is unavailable, stop writers and use any standard JSON
parser with the rules in the guide, or use the repository's
[Python extractor](../../../scripts/read_plaintext_pool.py):

```sh
python3 scripts/read_plaintext_pool.py ~/.plasmite/pools/weather.plasmite > weather.jsonl
```

A normal reader follows future messages by default. Use `follow --last 10`
to include recent messages or `fetch` for a finite read. Both pool formats
assign sequence and time on feed. Reading leaves a message available to other
readers until the pool runs out of space and reuses it.

A plaintext message keeps its checked JSON backing and a binary message keeps
its Lite3 backing. A caller can use the same field and native-value operations
in either case. Go's `Decode` checks the fields a struct needs. C uses
the existing view operations. Request the existing Lite3 export when a
consumer needs that encoding. `to_json` and ordinary CLI JSON output retain
the shared message conventions. The on-disk representation can preserve
native bytes even though their ordinary JSON projection is a string.

Read the [current format and recovery rules](technical-design.md), the [matched measurements](performance.md), and the
[implementation plan](implementation-plan.md). The [previous experiments](preflight-results.md),
[storage-boundary trial](storage-boundary-trial.md), and
[worked layout example](worked-example.md) record how the design evolved.
Their trial formats and numbers describe the stated experiments.
