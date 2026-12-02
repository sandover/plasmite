# Upgrade to Plasmite 2.0

Plasmite 2.0 changes the pool file format, the HTTP protocol, MCP tool arguments, and the C and Go library names. This guide covers upgrades from 1.0 through 1.3. Work through the parts that apply to you:

- **Pools.** 2.0 refuses to open 1.x pool files, so [copy their history into new pools](#open-a-new-pool-for-20).
- **Scripts.** Update [commands](#commands) and [duplex](#duplex-sends-and-receives-ordinary-messages) use.
- **Programs.** Update [library calls](#library-calls), [rebuild C callers](#rebuild-c-callers) and [change the Go import path](#upgrade-go-imports).
- **Servers.** [Upgrade HTTP clients and servers together](#upgrade-http-clients-and-servers-together), [update startup commands](#update-server-startup-commands) and [migrate MCP clients](#migrate-mcp-clients).

## Open a new pool for 2.0

Plasmite 2.0 recognizes 1.x files, leaves their bytes intact and marks them with a warning in pool listings. To move a pool, stop writes to it, then export its retained history with Plasmite 1.3. In this example, `plasmite-1.3` is a saved copy of the 1.3 executable and `plasmite` is 2.0. Use separate directories so the old pool stays available for recovery.

```sh
(
  set -e
  plasmite-1.3 --dir ./old follow events --no-follow --format json > events.jsonl
  plasmite --dir ./new pool create events --size 64M  # Choose a size for your export.
  plasmite --dir ./new feed events < events.jsonl
  plasmite --dir ./new fetch events > imported.jsonl
  test "$(wc -l < events.jsonl)" -eq "$(wc -l < imported.jsonl)" || {
    printf '%s\n' 'Import retained fewer messages than the export. Keep events.jsonl.' >&2
    exit 1
  }
)
```

Size the new pool to hold the full export with room for record framing. The import keeps data and tags and assigns new sequence numbers and write times, so start readers without their old checkpoints. Compare the imported history with the export before you switch applications to the new directory.

Keep 1.3, the stopped original pool, and the export until you finish verifying the upgrade. To roll back, stop the 2.0 writers and point the old applications at the original directory, which holds the history from before the switch. Writes that 2.0 accepted after the switch exist only in the new pool, so save them and reconcile them in your application.

If the export contains a bare JSON integer outside the signed 64-bit range or an empty-string tag, the 2.0 import stops at that message and leaves the earlier messages in the new pool. Correct the export and retry into a fresh pool to avoid copying earlier messages twice.

This procedure passed a manual check with Plasmite 1.3.0 and a Plasmite 2.0.0 development build.

## Commands

| 1.x | 2.0 |
| --- | --- |
| `follow --no-follow` | `fetch` |
| `--tail N` | `--last N` (`-n` stays). It counts records before the tag filter. |
| `--json`, `--jsonl`, `--format jsonl` | `--format json`, or omit it: pipes and files get JSON by default |
| `--yaml` | `--format yaml` |
| `--data-only` | `jq -c '.data'` |
| `feed --in jsonl`, `feed --in jq` | Omit the flag. Feed detects JSON objects from the input. |
| `feed --in lite3` | Convert the message to JSON with Plasmite 1.3, then feed the JSON in 2.0. |
| `fetch POOL SEQ --format lite3` on 1.0 or 1.1 | Use `fetch POOL SEQ --format json` to read the message envelope. |
| `feed --data OBJECT` | `feed OBJECT`; ordinary objects are application data |
| `--errors skip` | Removed; bad input stops the command and earlier messages stay stored |
| `--timeout` | Use `follow --timeout 30s` to bound a follow. For `duplex`, stop the process from your shell or process manager. |
| `--where EXPR` | `jq 'select(EXPR)'` |
| `-f/--file FILE` | `< FILE` |
| `--create-size SIZE` | `--create` at the default size, or `pool create --size SIZE` first |
| `--retry`, `--retry-delay` | The caller retries |
| `--replay SPEED` | Your own timer; see [Control playback timing](#control-playback-timing) |
| `tap POOL -- CMD` | Run `CMD 2>&1 \| plasmite feed POOL --input-format lines` to combine stdout and stderr in one stream. Add a source field yourself if your reader needs to distinguish them. See [Capture command output](../cookbook.md#capture-command-output). |
| `--quiet-drops`, `--no-notify` | Remove the flags. Reads report detected retention gaps as `RetentionGap`. |
| `serve --shared-address URL` | `serve URL` |
| `serve --token`, `serve init`, `serve check` and other token flags | Named access keys; see [Share pools across machines](serving.md) |
| `plasmite mcp SERVER_URL` | Connect the MCP client to the server's HTTPS `/mcp` address; see [Connect an AI client](serving.md#connect-an-ai-client) |

`fetch POOL SEQ` and `follow --one` work as before. To import a saved Lite3 stream, load it into a scratch pool with Plasmite 1.3, read that pool with `--format json`, and feed the output to 2.0.

## Duplex sends and receives ordinary messages

`duplex` uses the same input parser as `feed`, including at a terminal. Enter JSON objects, complete messages, or marked YAML. Remove `--me` and `--echo-self`. The receive stream includes the process's own messages, so use `meta.sender` for access-key names and put any other application identity in `data` or tags.

`plasmite duplex chat` opens its reader before it sends its first message. Input EOF closes sending, so a program can send a request, close stdin, and still read a reply. Stop the process or close stdout when it has what it needs. Use `feed` for a finite copy that exits at input EOF.

## Library calls

Every binding shares one model: `feed` writes, `follow` waits for new messages, and `fetch` reads what the pool holds and exits. Both reads start at `since` (a sequence, `oldest`, a time or a duration), `after`, or `last`, and filter by `tags`. Across bindings:

- Messages carry time at nanosecond precision. Python, JavaScript and C expose Unix nanoseconds. Rust and Go expose `SystemTime` and `time.Time`.
- A read that falls behind retention raises `RetentionGap` with `missing` and `next_seq`. 1.x skipped lost messages by default.
- Read options only choose where to start. To cap the message count, count messages and close the reader yourself. To bound time, close or cancel the reader at your deadline, or use the binding's bounded wait on each call.
- Reading one message by sequence means opening `fetch` at that sequence and taking the first message.
- Open-or-create helpers become `plasmite.open(ref, create=True)` in Python. Use `create_pool` separately if a new pool needs a particular size.

**Python**

| 1.x | 2.0 |
| --- | --- |
| `append`, `append_json`, `append_lite3` | Use `feed`, with `format="json"` for encoded JSON. |
| `get(seq)`, `get_json`, `get_lite3` | Take the first item in a `with pool.fetch(since=seq) as reader:` block. Use `message.json` for the JSON envelope. |
| `tail(...)`, `open_stream`, `open_lite3_stream` | `follow(...)` or `fetch(...)` |
| `replay(speed=...)` | `fetch()` and your own timer |
| `since_seq=N`, `max_messages`, `timeout_ms`, `error_on_gap` | Use `since=N`, count results yourself and use `reader.get(timeout=seconds)` for a bounded wait. Retention gaps always raise an error. |
| `Client.pool(ref, size)` | `Client.open(ref, create=True)` |
| `message.time` (`datetime`), `time_rfc3339` | `message.time` (nanoseconds) |
| `UdpPool.send_json`, `send_lite3` | Use `UdpPool.feed` with `format="json"` for JSON bytes or `format="raw"` to preserve the original bytes as a byte field. |
| `UdpPool.follow(UdpFollowOptions(...))` | `UdpPool.follow(since=..., last=...)` or `fetch(...)` |

**JavaScript**

| 1.x | 2.0 |
| --- | --- |
| `append`, `appendJson`, `appendLite3` | Use `feed`, with `format: "json"` for encoded JSON. |
| `get(seq)`, `getJson` | The first message of `await pool.fetch({ since: seq })` |
| `tail(options)`, `replay(options)`, `openStream` | `follow(options)` or `fetch(options)` |
| `sinceSeq`, `maxMessages`, `timeoutMs`, `errorOnGap` | Use `since`, count results yourself and pass a `signal` or call `reader.read({ timeoutMs })`. Retention gaps always raise an error. |
| `client.pool(ref, size)` | `client.openPool(ref, { create: true })` |
| `message.time` (`Date`), `timeRfc3339`, `Lite3Frame.timestampNs` | `time` (`bigint` nanoseconds) |
| `RemotePool.append`, `get`, `tail` | Open the pool URL with `openPool`, then use `feed`, `fetch` or `follow`. |
| `UdpPool.sendJson`, `follow({ start: UdpStart... })` | `UdpPool.feed`, `follow({ since, last })` or `fetch(...)` |

**Go**

| 1.x call or field | 2.0 |
| --- | --- |
| `Append`, `AppendOption` | `Feed`, `FeedOption` |
| `AppendJSON` | `FeedJSON(ctx, payload, plasmite.Tags(tags...))` |
| `AppendLite3` | Convert the payload to JSON before calling `FeedJSON(ctx, payload)`. |
| `Get(seq)`, `GetJSON`, `GetLite3` | Take the first message of `Fetch(ctx, plasmite.Since(seq))`. Use `message.JSON()` for the JSON envelope. |
| `Tail`, `TailLite3`, `Replay`, `OpenStream`, `OpenLite3Stream` | Open `Follow` or `Fetch` and read with `Next(ctx)` |
| `TailOptions{SinceSeq, MaxMessages, Timeout}` | Use `plasmite.Since`, count results yourself and pass a context deadline to `Next`. |
| `Client.Pool(ref, size)` | `Client.Open(ctx, ref, plasmite.Create)` |
| `message.Seq`, `message.Time`, `message.Data`, `message.Meta.Tags` | `message.Seq()`, `message.Time()` (`time.Time` with nanosecond precision), `message.Data()`, `message.Tags()` |
| `message.TimeRFC3339`, `message.Raw` (JSON envelope) | Use `message.JSON()` for the envelope with an RFC 3339 timestamp. |
| `udp.Pool.SendJSON`, `SendLite3` | `FeedJSON(ctx, payload, plasmite.Tags(tags...))` sends JSON over UDP. |
| `udp.Pool.Follow(udp.NewFollowOptions())` | Open `Follow(ctx, opts...)` or `Fetch(ctx, opts...)`. Each `*plasmite.UDPFrame` from `NextEvent` carries the record in `frame.Message`. |

**Rust**

| 1.x | 2.0 |
| --- | --- |
| `append_json`, `append_json_now`, `append_lite3` | `pool.feed(data)` for a Rust value or `pool.feed_json(bytes)` for JSON. Convert saved binary documents to JSON first. |
| `get_message(seq)` | The first message of `pool.reader().since(seq).fetch()?` |
| `tail(TailOptions)`, `replay(ReplayOptions)` | `pool.follow()` or `pool.fetch()`. Set the position and tags with `pool.reader()`. |
| `TailOptions::gap_policy` | Removed; reads always report `RetentionGap` |
| `create_pool` returns `PoolInfo` | `create_pool` returns a pool handle |
| `Message.time` (RFC 3339 `String`) | `message.time()` (`SystemTime` at nanosecond precision) |

Python, Go and the Node add-on check the native library's major version when they load it. The library names are `libplasmite.so.2` on Linux, `libplasmite.2.dylib` on macOS and `plasmite2.dll` on Windows.

## Control playback timing

Read history with `fetch` and use your language's timer to pace each message. This Python loop processes retained messages ten times faster than their original timing:

```python
import time

previous = None
with pool.fetch() as reader:
    for message in reader:
        if previous is not None:
            time.sleep(max(0, message.time - previous) / 10_000_000_000)
        handle(message)
        previous = message.time
```

A clock step can make the next message's timestamp smaller. This loop continues at once when that happens and keeps the pool's sequence order.

## Rebuild C callers

Rebuild C programs against the 2.0 header. The function and type prefix changes from `plsm_` to `pls_`. Constants now start with `PLS_`.

| 1.x C call | 2.0 C call |
| --- | --- |
| `plsm_pool_open` | `pls_pool_open` takes a `pls_open_options_t` pointer. Pass NULL options to open an existing pool or set `create` for a missing pool. Pass a NULL client to use the default directory. |
| `plsm_pool_append_json` | `pls_pool_feed_json` takes JSON bytes and feed options. Pass a `pls_receipt_t` pointer for the committed sequence and time, or NULL to skip it. |
| `plsm_pool_get_json`, `plsm_pool_get_lite3` | Open `pls_pool_fetch` at the sequence and take the first message. Use `pls_message_to_json` for its JSON envelope. |
| `plsm_stream_open(_ex)`, `plsm_lite3_stream_open(_ex)` | `pls_pool_follow` or `pls_pool_fetch`, with `pls_read_options_t` |
| `plsm_stream_next`, `plsm_lite3_stream_next` | `pls_reader_next`, with a timeout in milliseconds |
| `plsm_stream_options_t`, `plsm_gap_policy_t` | Removed; reads always report `PLS_ERROR_RETENTION_GAP` |
| `plsm_udp_pool_send_json`, `plsm_udp_pool_send_lite3` | Send application JSON with `pls_udp_pool_feed_json`. Convert a Lite3 document to JSON before handing it to Plasmite. |
| `plsm_udp_pool_follow`, `plsm_udp_follow_next` | `pls_udp_pool_follow` or `pls_udp_pool_fetch`. Read messages and control events with `pls_udp_follow_next_view`. |

## Upgrade Go imports

Replace the old local and UDP imports with `github.com/sandover/plasmite/bindings/go/v2`. Install the 2.x native SDK and run `go get github.com/sandover/plasmite/bindings/go/v2@v2.0.0` from your application. The new path lets projects pin the breaking API by version.

## Name local paths explicitly

C, Node and Python tell names from paths by native path separators. Use `./work.plasmite` (or `.\work.plasmite` on Windows) for a file in the working directory; `work.plasmite` names a pool in the client's pool directory. Absolute Windows drive paths, UNC paths and backslash-relative paths reach the local file API; drive-relative forms such as `C:work.plasmite` don't. Go accepts the same name and path forms through `plasmite.Open`.

## Node error fields distinguish sequences and byte offsets

`PlasmiteError` exposes sequence fields as safe integer numbers and byte `offset` as a `bigint`. Convert a byte offset to a string to include it in a JSON report.

```javascript
if (error.offset !== undefined) {
  console.error(`Read failed at byte ${error.offset.toString()}`);
}
```

## JSON reads preserve stored floating-point values

Rust parses JSON floats with correct rounding, and C JSON reads format stored values directly. 1.x could round a value a second time during a read, turning stored `2.027716612057172e155` into `2.0277166120571721e155`. If a test fixture captured that extra rounding, regenerate it from the stored value.

## Default pools stay in the user's home directory

The default stays `~/.plasmite/pools` (`%USERPROFILE%\.plasmite\pools` on Windows), and every client now finds it the same way. Unix clients use an absolute, nonempty `HOME`, then the current account's home. Windows clients use an absolute `USERPROFILE`, then the platform's profile directory. An empty or relative value never selects a relative directory. If no home resolves, pass `--dir PATH` or an explicit client directory. Installed services keep their configured directories.

When home resolution failed, 1.x fell back to other places, so an old pool may live there: Rust clients with no `HOME` used `.plasmite/pools` under the working directory, Go clients could pick a temporary `plasmite/pools` directory, and Windows Rust clients followed `HOME` instead of `USERPROFILE`.

Rust's `Pool::open` can return an error when it can't resolve the home directory. Go's `plasmite.DefaultPoolDir()` returns `(string, error)`; handle the missing-home error. Node's `DEFAULT_POOL_DIR` and Python's default are `undefined` or `None` when home resolution fails, and explicit clients still work.

## Remove environment overrides

- Remove `PLASMITE_ACCESS_HOME` and run `plasmite access connect` for each server under the account that uses it. Plasmite stores connections in its platform directory. Follow the repair command in the error if that directory has unsafe permissions. [Saved connections](serving.md#protect-server-and-client-state)
- Remove `PLASMITE_LIB_DIR` from Python application environments. Install the matching Python wheel with its bundled library or make the versioned library available through the system linker for a source installation. [Python and native libraries](distribution.md#native-library-versions)

## Upgrade HTTP clients and servers together

A 2.0 server answers old versioned pool routes with an error that names the required protocol version. New client requests go directly to `/pools` and the server includes `Plasmite-Version: 2` in its responses. A feed returns a JSON receipt with the new sequence and time. Reads return JSON lines.

Use `POST /pools/{p}/feed-many` to commit a batch together. The server validates every entry before writing and returns one receipt per message in input order. The batch must fit within the server's request size limit and the pool's ring. See the [HTTP contract](../../spec/v2/SPEC.md#http).

| 1.x route | 2.0 route |
| --- | --- |
| `GET /v0/pools`, `POST /v0/pools` | `GET /pools`, `POST /pools` |
| `GET /v0/pools/{p}/info` | `GET /pools/{p}` |
| `DELETE /v0/pools/{p}` | `DELETE /pools/{p}` |
| `POST /v0/pools/open` | `GET /pools/{p}` to open an existing pool, or `PUT /pools/{p}` to create it if missing |
| `POST /v0/pools/{p}/append` | `POST /pools/{p}/feed` |
| `POST /v0/pools/{p}/append_lite3` | Convert the payload to JSON, then send it to `POST /pools/{p}/feed`. Use a byte field if the application needs to retain the original bytes. |
| `GET /v0/pools/{p}/messages/{seq}` | First record of `GET /pools/{p}/fetch?since={seq}` |
| `GET /v0/pools/{p}/messages/{seq}/lite3` | First JSON record of `GET /pools/{p}/fetch?since={seq}` |
| `GET /v0/pools/{p}/tail` | `GET /pools/{p}/follow`, or `/fetch` for a finite read |
| `GET /v0/pools/{p}/tail_lite3` | `GET /pools/{p}/follow` for JSON lines |
| `since_seq`, `max`, `timeout_ms`, `gap_policy` query parameters | `since`, `after`, `last`, and repeated `tag`. The client closes the response to stop. |

Sign in again in the browser after upgrading. The browser uses `/browser/session` and gets a cookie that reaches the new pool routes.

An open read that reaches a server ending carries one control record when the connection can deliver it. `complete` ends a fetch normally. `error` carries the failure, such as `RetentionGap` with `missing` and `next_seq`. `cutoff` means the server reached its time limit. Send a new fetch with `since` set to its `next_seq`, the same `until`, and `incarnation` set to the `Plasmite-Incarnation` header from the first response. A response that ends on its own without a control record failed. See the [HTTP contract](../../spec/v2/SPEC.md#http).

## Update server startup commands

Remove `--max-tail-concurrency` and `--max-tail-timeout-ms` from commands that start a foreground server. The 2.0 server sets those limits itself. Keep `--max-body-bytes` if you need a custom request size.

For an installed server, run the new executable's `plasmite --dir DIR serve install` for its existing pool directory. The update reads the saved settings and rewrites the startup command without the retired flags.

## Migrate MCP clients

Plasmite 2.0 accepts MCP `2025-11-25` and `2026-07-28` over stdio and HTTPS. For HTTPS, use a client that supports Client ID Metadata Documents and follow the [agent setup guide](../agents.md#connect-an-agent).

If you previously signed in through Dynamic Client Registration, sign in again with your existing Plasmite access key. Your old OAuth token keeps its original expiration. Renewal requires a new sign-in with a client that supports client metadata documents.

| 1.x tool or field | 2.0 |
| --- | --- |
| `plasmite_fetch {pool, seq: N}` | `plasmite_fetch {pool, since: N, count: 1}` |
| `plasmite_read` | `plasmite_fetch` |
| `plasmite_wait` | `plasmite_follow` |
| `after_seq: N` | `since: N + 1` |
| `next_after_seq` | `next_seq`; pass it unchanged as the next `since` |
| `fell_behind` | A `RetentionGap` error carrying `missing` and `next_seq` |

`plasmite_fetch` kept its name and changed its arguments, so a 1.x prompt or script that sends `{seq: N}` fails with an unknown-argument error. With no start or tags, 1.x `plasmite_read` returned the latest 20 messages. Pass `last: 20` to read that window in 2.0. With tags, `last` still counts all records before filtering. Increase the window if you need to search further back. Each fetch result carries `ended`: `complete` when it reaches the opening end, or `limit` when it reaches a batch limit. A reader that accepts incomplete history can resume at the `next_seq` in a `RetentionGap` error.

## New in 2.0

- **Receipts from writes and messages from reads.** Local and HTTPS feeds return the committed sequence and time. `follow` and `fetch` yield messages that keep their stored bytes. Access sequence, time, tags, and sender without decoding data.
- **Resume by saved sequence.** Save the last sequence you handled and pass it as `after` in the CLI, library or HTTPS read.
- **Read-only keys and sender names.** Use `access invite --read-only` for a reader. On a keyed write, the server stores the key name with the message.
- **Pool descriptions.** Use `pool create --about` and `--example` to explain what a pool carries.
- **Compact terminal messages.** `follow`, `fetch`, and `duplex` use one line per message in a terminal. Choose `--format pretty` for complete indented JSON.
