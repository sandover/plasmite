# CLI guide

This guide explains how `plasmite` reads, writes and reports errors, so you can predict what a script will do. `plasmite COMMAND --help` lists every option, the [cookbook](cookbook.md) has complete recipes, and the [2.0 contract](../spec/v2/SPEC.md#cli) specifies the edge cases.

## The model

A pool is a file that keeps the most recent messages, up to a fixed size, and overwrites the oldest when it fills. Three commands do the work: `feed` writes, `follow` waits for new messages, and `fetch` reads what the pool holds and exits.

Every message has four fields:

```json
{"seq":42,"time":"2026-11-19T09:00:00.123456789Z","meta":{"tags":["deploy"]},"data":{"service":"api"}}
```

The pool assigns `seq`, which starts at 1, never repeats, and defines the order. `time` records the clock when the pool stored the message. Clocks can step backward, so keep a measurement's own time in `data` when it matters. `meta.tags` holds labels for filtering, and `data` is your JSON object. If you write through a server with an access key, `meta.sender` holds the key name.

## Reading

Every read starts at a position. With none, `follow` waits for the next new message and `fetch` starts at the oldest message the pool holds.

```bash
plasmite follow events                   # the next new message onward
plasmite fetch events                    # everything the pool holds, then exit
plasmite follow events --since oldest    # everything, then keep waiting
plasmite fetch events --since 42         # sequence 42 onward
plasmite fetch events --since 5m         # the last five minutes
plasmite fetch events --since 2026-11-19T09:00:00Z
plasmite follow events --last 20         # the 20 newest, then keep waiting
```

`--since` takes a sequence, `oldest`, a duration such as `5m` or `2h`, or an RFC 3339 time. `--last N` (or `-n N`) starts N messages back. `--after SEQ` resumes after the last sequence you handled. A read takes at most one of `--since`, `--after`, and `--last`.

`--tag` filters after the position is set. `--last 100 --tag error` looks at the 100 newest messages and keeps those tagged `error`, so it can print fewer than 100. Repeat `--tag` to require several tags. To filter on fields inside `data`, pipe to `jq`:

```bash
plasmite follow events --tag deploy | jq -c 'select(.data.service == "api")'
```

`fetch` stops at the newest message present when it started, even while writers keep going. Use these options to end a `follow` in a script.

- `follow --one` exits after the first matching message: `plasmite follow builds --tag ci --one && ./deploy.sh`.
- `follow --timeout 30s` ends the read after 30 seconds. It exits successfully and keeps any messages it printed before the timeout. Combine it with `--one` to wait for one message within a time limit.
- On Linux and macOS, `follow` exits when the command it pipes into closes, as in `plasmite follow events | head -1`. PowerShell can leave the pipe open, so use `--one` in scripts that must run there too.

To read one message by sequence, pass it after the pool name:

| `plasmite fetch events 42`, when 42 is | Result | Exit code |
| --- | --- | --- |
| still in the pool | prints the message | 0 |
| already overwritten | `RetentionGap` | 9 |
| the next sequence, not yet written | `NotFound` | 3 |
| further ahead, or zero | `Usage` | 2 |

### When a reader falls behind

A reader can ask for messages the pool has already overwritten: a `--since` sequence that is too old, or a `follow` that can't keep up with fast writers. Plasmite never skips them silently. It reports `RetentionGap` with `missing`, the first sequence lost, and `next_seq`, the oldest one still held:

```json
{"error":{"hint":"Reopen at the next available sequence or rebuild from an authoritative source.","kind":"RetentionGap","message":"messages 1-187 are no longer retained; the next available message is 188","missing":1,"next_seq":188,"seq":1}}
```

`fetch` prints the error on stderr and exits 9. `follow` prints it on stderr and carries on from `next_seq`. Plasmite checks for loss before it applies `--tag`. A time or duration start searches the history the pool holds when the read opens. If writers overwrite part of that range before the search reaches it, the reader reports a gap.

To resume after a restart, save the `seq` of the last message you handled and pass it to `--after` on the next run. The [cookbook](cookbook.md#resume-after-a-restart) shows the pattern.

## Writing

`feed` stores a JSON object, given as an argument or piped on stdin, and prints a receipt with the committed sequence and time:

```bash
plasmite feed events '{"step": "test", "status": "ok"}'
plasmite feed events --tag deploy --tag api '{"sha": "f4e5d6c"}'
jq -c '.[]' readings.json | plasmite feed sensors
```

`data` must be an object. `--create` makes a missing local or HTTPS pool at the default 1 MiB. Use `plasmite pool create sensors --size 64M` to choose a local pool size. A UDP feed sends one datagram and prints no receipt.

Piped input into a local or HTTPS pool commits up to 32 messages together. The command starts with the first message, adds any messages already queued, and commits when the queue empties or the batch reaches its size limit. Each message gets its own receipt after the batch commits. If parsing fails, the command commits the valid messages before the error, gives their receipts, and stops. If the receipt pipe closes, the last committed batch stays in the pool.

If the HTTPS server rejects a batch because it exceeds the request size limit, `plasmite feed` retries in smaller batches. A message that exceeds the limit on its own stops the feed. A direct batch call from a library validates the entire batch before any write and returns receipts after it commits. See the [batch contract](../spec/v2/SPEC.md#binding-names-and-representations).

By default `feed` returns once the message is in the pool. `--durability flush` also waits for the operating system to flush its writes. A flush or network failure can arrive after the pool stored the message, so check the pool before you send it again.

**Command output.** `--input-format lines` stores each line of text as `{"line": "..."}`:

```bash
make 2>&1 | plasmite feed builds --input-format lines
```

**Forwarding.** An object with exactly `seq`, `time`, `meta` and `data` counts as a message when `meta` is an object with `tags`. `feed` keeps its data, tags and source. The destination assigns a new sequence and time and supplies any sender name. This pipe forwards new messages as they arrive:

```bash
plasmite follow events | plasmite feed archive
```

A forwarded message brings its own tags, so adding `--tag` fails. To copy retained history, use the [sized replay recipe](cookbook.md#save-history-to-a-file-and-replay-it).

**Other inputs.** `feed` also detects marked YAML documents on stdin. `--input-format` names one format when detection isn't what you want: `json`, `yaml` or `lines`.

**Size limits.** A message can hold up to 256 MiB and must fit in the pool. A server accepts 1 MiB per request unless started with `--max-body-bytes`. UDP allows up to 65,507 bytes including Plasmite's framing, and the sending operating system can set a lower limit. Use HTTPS when a message exceeds the sender's UDP limit. See the [shared limits](../spec/v2/SPEC.md#limits) for server capacity.

**Numbers.** Bare JSON integers must fit in the signed 64-bit range. If one is too large or too small, the error names the value and its path in `data`. Send larger IDs or counters as strings. A number written with a fraction or exponent uses binary64 floating point.

Use `--source NAME` to label new messages. `meta.source` is self-declared. `meta.sender` comes from a verified access key.

## Output

In a terminal, `follow`, `fetch`, and `duplex` show one line per message with its local time, sequence, source and sender when available, tags, and JSON data. The display includes the date for messages from other days and trims the line to the terminal width. Read output to a pipe or file defaults to one complete JSON message per line. `feed` prints its receipts as indented JSON in a terminal or one JSON line per receipt to a pipe or file. Choose a format with `--format` or `-o`.

| `--format` | Output |
| --- | --- |
| `compact` | one readable line per message |
| `pretty` | readable, indented JSON |
| `json` | one compact message per line |
| `yaml` | one YAML document per message |

`--color auto` uses color in a terminal unless you set `NO_COLOR` to a nonempty value. Use `--color always` or `--color never` to choose explicitly.

`feed` reads JSON and YAML output directly. JSON preserves native byte fields through the Base64 strings in `data` and their markers in `meta.types`.

## Describe a pool

Give readers a short description and an example of the data the pool carries.

```bash
plasmite pool create builds --about "Build results" --example '{"status":"passed"}'
plasmite pool info builds
plasmite pool describe builds --about "Build and deploy results" --example '{"status":"deployed"}'
```

New pools store messages in a self-describing UTF-8 file. A standard-library
[extractor](../scripts/read_plaintext_pool.py) reads a stopped copy in
sequence order. See the [plaintext pool format](../spec/plaintext/v1/SPEC.md)
and the [upgrade guide](record/upgrading-2.0.md#open-a-new-pool-for-20).

`pool describe` replaces both fields. Leave out a field to clear it. Each field allows up to 1,024 bytes. `pool info` and structured `pool list` output show both fields. The terminal list shows the description.

## Pool references

A pool name such as `events` lives in `~/.plasmite/pools`, or in the directory you pass with `--dir`. A path such as `./data/events.plasmite` names a file directly. Global options (`--dir`, `--source`, `--format`, `--color`) go before or after the command. Run `plasmite` with no command to list your pools.

Use `--dir` to choose a platform-specific location for named pools. On Linux, pass
`"${XDG_DATA_HOME:-$HOME/.local/share}/plasmite/pools"`. On macOS, pass
`"$HOME/Library/Application Support/Plasmite/pools"`. In Windows PowerShell,
pass `"$env:LOCALAPPDATA\Plasmite\pools"`. Use the same directory when you create,
read or serve those pools.

Remote pools use a URL in the same place:

- `https://host:port/events` reaches a pool on a shared server, using the key you saved with `plasmite access connect`.
- `http://127.0.0.1:9700/events` reaches a running local server from the same machine, with no key.
- `udp://host:port/events` sends and receives datagrams that may be lost, duplicated or reordered.

| Command | Local | HTTPS | UDP |
| --- | --- | --- | --- |
| `feed`, `fetch`, `follow`, `duplex` | yes | yes | yes |
| `pool info`, `pool list`, `pool describe` | yes | yes | no |
| `pool create`, `pool delete`, `doctor` | yes | no | no |

When a script starts a foreground server, it can pass `plasmite serve --ready-file PATH`. After all listeners start, Plasmite writes the bound HTTPS address as plain `host:port` text, with brackets around IPv6 addresses. Use a new path for each run. If Plasmite cannot write the file, it shuts down and reports the error.

The [serving guide](record/serving.md) covers starting a server, access keys and [UDP](record/serving.md#send-and-read-over-udp).

## Duplex

`duplex POOL` feeds what you type and follows the pool in one session, which makes a two-way chat:

```bash
plasmite duplex chat --create --last 20
```

You see your own messages along with everyone else's. When your input ends, duplex stops sending and keeps listening until you press Ctrl+C or the downstream command closes.

## Serial bridge

On macOS and Linux, `bridge` reads a serial device into one local pool and sends new messages from a separate command pool back to the device.

```console
plasmite pool create readings commands
plasmite --source imu-port bridge serial:///dev/ttyACM0 --into readings --commands commands
```

Use the device path on your machine. The default speed is 460,800 baud. Use `--baud` to match the device, `--tag` to label its readings, and `--max-frame` to match its receive buffer. The default outbound limit is 512 bytes. The bridge prints its counts when it stops. See the [serial cookbook example](cookbook.md#connect-a-sensor-over-serial) and the [device wire protocol](../spec/udp/v2/SPEC.md#serial-frames).

## Errors and exit codes

Errors go to stderr, as readable text in a terminal and JSON in a pipe.

| Exit code | Error kind | Typical cause |
| --- | --- | --- |
| 0 | | success, including an empty `fetch` |
| 1 | `Internal` | an unexpected failure |
| 2 | `Usage` | bad arguments or invalid input |
| 3 | `NotFound` | a missing pool, or a sequence not yet written |
| 4 | `AlreadyExists` | `pool create` for a pool that exists |
| 5 | `Busy` | another process holds the pool or resource |
| 6 | `Permission` | the system or server refused access |
| 7 | `Corrupt` | a damaged pool file |
| 8 | `Io` | a disk or network failure |
| 9 | `RetentionGap` | the read needed messages the pool already overwrote |

## Copy a stopped pool

Stop writers and close readers before copying a pool file. Use an ordinary
file copy or compress the copy with a standard tool such as `zstd`. To inspect
the copy with Plasmite, decompress it to a separate path first. A plaintext
pool with repeated readings or prompts can shrink several-fold. Images
and other already-compressed data usually save less space. [Compression measurements](performance/pool-formats/README.md#compression-for-copies-and-catch-up)
