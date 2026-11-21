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
A caller that wants to forward should pass the message itself. Keep the
existing binary CLI, HTTP and UDP contracts during the trial. The old
`raw` name is still present in this code, so the experiment does not decide
which compatibility exports ship.

On read, verify exact numbers and the distinction between native byte values
and strings. The latter use explicit JSON pointer markers in the text body.
The trial keeps the original text only after checking it. A forward to
another text-backed pool can reuse it when the destination need not remove a
sender. The destination still assigns its own sequence and time. This saves
re-encoding and costs one additional retained body per acquired Rust message.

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

The measurements rule out eager conversion as the default read path for a
2.0 candidate. In the next integrated experiment, let the owned text message
provide metadata, field reads, JSON export and unchanged forwarding directly.
Build Lite3 only when a consumer asks for it. Repeat the comparison on a real
self-describing file, recheck live delivery and measure memory, and test the packaged
bindings and transports before proposing release. In particular, verify that a
fresh `follow` starts with new messages, as 2.0 specifies.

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
