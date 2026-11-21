# Text storage through the 2.0 message API

The trial writes the proposed UTF-8 JSON message body into the current ring. It
keeps the current file locks, indexes, wake-ups and shared message API. This
isolates the cost of converting between disk and callers. The authoritative
headers and index in this trial still use the current binary layout. The
self-describing file, portable recovery and shipped clients remain to be tested.

## API direction

Keep one owned message. A caller can read its metadata or data, select a field,
or feed the message to another pool. Neither the reader nor the writer chooses
a disk encoding on individual calls.

Give byte output a name that tells the caller what they get. Use `to_json()`
(or the binding's equivalent) for the complete JSON message. Use
`to_lite3()` for an explicit compatibility export of the Lite3 attachment.
A caller that wants to forward should pass the message itself. The existing
binary CLI, HTTP and UDP formats continue to carry Lite3.

CLI input and explicit local JSON feeds can go directly to text storage.
An owned message from a text pool reads fields from a checked JSON snapshot.
It keeps the original body for forwarding to another text pool. Both pool
formats export the same message fields. A request for Lite3 encodes a text
snapshot once, and the snapshot retains the result for later requests.
Native byte values use JSON pointer markers in the text body and keep their
type in field reads and Lite3 exports.

The older results below used eager Lite3 conversion.

## Owned JSON snapshots

The same Mac ran the original eager trial at `24680f5` and the lazy trial.
Both builds used release libraries, the native CPython 3.12 binding, and
16 KiB messages. The writer fed explicit JSON bytes. Every reader checked
every sequence and read the temperature field. Paced latency runs sent 600
messages at 250 per second. Unpaced runs sent 4,000 and timed through the
reader's last field read. These are medians of four runs per lane.

| Live Python workload | Eager text | Lazy text | Lazy trial with Lite3 storage |
| --- | ---: | ---: | ---: |
| One live reader at 250 msg/s, p95 | 0.161 ms | 0.155 ms | 0.137 ms |
| Four live readers at 250 msg/s, p95 to the last reader | 0.238 ms | 0.223 ms | 0.208 ms |
| Unpaced writer and one reader | 44,152 msg/s | 49,704 msg/s | 48,002 msg/s |

Every reader received every message. In the unpaced runs, the median p95
publish-to-field latency was 0.054 ms for eager text and 0.046 ms for lazy
text. The unpaced runs measure each end-to-end path at its own rate.

For already-retained messages, the matched Rust one-field workload rose from
189,569 to 243,799 messages/s. Same-format forwarding rose from 103,981 to
121,038 messages/s. The Lite3 controls stayed near 984,000 and 196,000
messages/s respectively. The Rust figures are medians of seven timed runs
per lane. The benchmark verifies values and sequence order.

The [live Python harness](../../../experiments/text-preflight/measure_live_json.py)
uses the `create-pool` mode of the `bench_text_payloads` example. Set
`PLASMITE_LIB_DIR` to the release library directory, select the matching
Python binding, and pass the path to the release example and the source
revision. The native bindings' object builders can still use Lite3 when
converting native language objects on input. The explicit JSON input lanes
measure the direct path.

## Matched Rust results

Seven alternating pairs per workload ran on one Apple M5 Pro Mac in release
mode. Both lanes ran from commit `d1a05834d7570d577a84dbd9f2a0b3e5805f50d4`,
which includes `main` at `ea9dbd4`. The Lite3 lane uses the ordinary pool
format. Each run used a fresh disposable file, checked every sequence, and
checked the requested result. The first three rows match the shapes and
counts of the release comparison. They use new fixtures and do not replace
the five-language figures in the changelog.

| Workload | Messages per run | Lite3 msg/s | Text msg/s | Text share |
| --- | ---: | ---: | ---: | ---: |
| Publish heartbeats and receive messages | 25,000 | 391,237 | 354,395 | 91% |
| Write and read telemetry with 16 readings | 12,000 | 120,207 | 91,178 | 76% |
| Decode retained messages with 16 KiB of text | 4,000 | 605,350 | 157,091 | 26% |
| Read one field from the same retained messages | 4,000 | 998,886 | 187,525 | 19% |
| Forward those messages into another pool | 4,000 | 198,475 | 104,471 | 53% |

The first implementation built a checked Lite3 view, copied its bytes and then
checked them again on ordinary Rust reads. Reusing the first checked view
raised text full replay from about 124,000 to 133,000 messages/s and selected
reads from 137,000 to 155,000. Retaining and reusing checked text raised text
forwarding from about 63,000 to 93,000 messages/s across the next two series.
Reading the short metadata first let the data parser take the payload without
an earlier envelope scan. That brought full replay to about 157,000, a selected
field to 188,000, and forwarding to 104,000 messages/s.
The raw runs for the final series are in the
[benchmark results](../../../experiments/text-preflight/results/pool-codecs.json).

These runs capture the cost of eager conversion. The owned-snapshot results
above measure the direct read path. The remaining storage work is to check
the self-describing file and measure the memory cost of retaining both the
text body and its parsed fields.

To repeat from the repository root:

```sh
cargo build --locked --release --example bench_text_payloads
python3 experiments/text-preflight/measure_pool_codecs.py \
  target/release/examples/bench_text_payloads \
  --revision "$(git rev-parse HEAD)" --output /tmp/plasmite-pool-codecs.json
```

## Live delivery at 250 messages per second

Five alternating pairs ran the same release executable with one or four readers,
each using its own pool handle in a separate thread on the same Mac. The
publisher sent 500 messages per run with a 1 KiB string payload and a monotonic
timestamp. Each reader checked every sequence and full payload. Latency ends
when the last reader receives its owned message, before payload verification.

| Readers | Lite3 p95 | Text p95 | Delivered per codec across five runs |
| ---: | ---: | ---: | ---: |
| 1 | 0.067 ms | 0.070 ms | 2,500 / 2,500 |
| 4 | 0.093 ms | 0.104 ms | 10,000 / 10,000 |

The columns show medians of each run's p95. This same-process test measures
the two codecs in the current ring. The earlier release benchmark used
independent processes and more messages per run. Use the matched comparisons
within each report. The [live samples](../../../experiments/text-preflight/results/pool-codecs-live.json)
record the measured source revision and all runs. Repeat with the same
command above plus `--live`.

## Fetch a range as a stream of JSON

The CLI snapshots available records in groups of up to 32 messages or 1 MiB of
stored payload. It releases the shared pool lock before checking and rendering
the JSON, then writes all complete lines from the group as one block. A record
larger than the batch budget still goes through on its own. JSON lookback in
`follow` uses the same path while retained messages are available and keeps
its reader position when it starts waiting for new messages. `follow --one`
keeps its single-record path.

New text records store canonical JSON data. For ordinary text records the
formatter checks the data in place and copies those bytes into the public
envelope. Earlier trial records use the canonical formatter. Records with
native byte markers use the checked decoder so an invalid marker still
produces an error.

The same Apple M5 Pro ran seven alternating pairs per row. Each run fetched
4,000 retained messages with a 16 KiB string. CLI runs include process startup
and writing to a temporary file. The harness warms each codec once and checks
every returned message after timing. The formatter-only runs exclude stdout.

| Output path | Lite3 msg/s | Text msg/s |
| --- | ---: | ---: |
| Format JSON one record at a time through the compatibility reader | 441,597 | 131,865 |
| Snapshot and format JSON 32 records at a time | 545,064 | 225,411 |
| Complete CLI fetch, both codecs using the same batch output | 203,022 | 132,274 |

The text reader produces 71% more messages per second in the formatter test
once it can copy checked JSON data directly and acquire several records per
lock. In an intermediate CLI run, buffering each batch into one output block
raised text throughput from about 85,000 to 132,000 messages/s and Lite3 from
about 110,000 to 203,000. The matched figures above give Lite3 the same
improved output path.

The trial writes one output block per batch but still snapshots individual
payloads from the binary ring. A contiguous on-disk snapshot or a validator
that works on text spans without making a parsed tree could remove more of the
remaining read cost. The `Message` API's native-object reads still use the
compatibility path. The real self-describing layout remains to be measured.

Run the [measurement harness](../../../experiments/text-preflight/measure_pool_codecs.py)
with `--json-range` for the first two rows or `--cli target/release/plasmite`
for the full CLI. The [formatter runs](../../../experiments/text-preflight/results/pool-json-range.json)
and [CLI runs](../../../experiments/text-preflight/results/pool-json-cli.json)
record the source revision, platform and individual samples.
