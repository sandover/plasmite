# Plasmite 2.0 contract

This contract covers the 2.0 CLI, libraries, HTTP, UDP and MCP. The corresponding 1.x specifications continue to describe 1.x. Every 2.0 pool uses the [plaintext file format](../plaintext/v1/SPEC.md). Opening a 1.x pool reports its format and tells the caller to read it with Plasmite 1.3 or delete it. The file remains untouched.

## Common operations

- A client selects one local directory or remote server. The default local directory is `.plasmite/pools` in the user's home directory. A bare name resolves within that directory. The CLI and bindings that accept string references recognize a native path separator as a file reference. An HTTPS pool reference selects a server. Plasmite's native HTTP clients can use a saved connection. A UDP reference selects the datagram transport and the subset described under [UDP](#udp).
- Opening a pool by reference returns a handle or `NotFound`. Opening with the create option makes a missing pool at the default size of 1 MiB (1,048,576 bytes) and leaves an existing pool's size unchanged. `create_pool(ref, size)` returns a pool handle and reports `AlreadyExists` for an existing pool. Both work for local and HTTPS references.
- `pool.info()` and `list_pools()` describe the reference, file size, and first and last retained sequences. Pools can have `about` text and an `example` JSON object that describe their intended use. Each can use up to 1,024 UTF-8 bytes. Plasmite stores both with the pool and treats the example as guidance. Empty pools have no bounds. A list includes each 1.x file with a warning and no bounds, alongside pools that 2.0 can open. Each result describes what the inspection saw and can go stale after it returns. Diagnostic fields, such as message counts and utilization, may accompany the shared fields. `delete_pool` waits for an active feed to finish, needs permission to open the pool for locking, and reports `Busy` when it can't remove the pool safely. Releasing a handle leaves the pool on disk.
- `feed(value, tags, durability)` accepts an object, explicitly identified JSON bytes, or a `Message`. JSON bytes hold an application object. A `Message` forwards data and tags, and the destination assigns sequence and time. Supplying tags with a forwarded message produces `Usage`.
- A feed assigns a new sequence and samples system wall time. A successful local or HTTPS feed returns a receipt with only the committed sequence and time. `fast` is the default durability. `flush` waits for storage to flush before a successful return. Writes never retry automatically. An I/O failure can arrive after the message is already in the pool.
- A bare JSON integer in message data must fit in signed 64 bits, from −9,223,372,036,854,775,808 to 9,223,372,036,854,775,807. A rejected feed reports `Usage` with the exact token and its JSON Pointer, such as `/data/id`. Send larger integers as strings. A fraction or exponent explicitly selects a finite binary64 number. Device listeners discard and count rejected messages.
- A local or HTTPS batch with an invalid entry publishes nothing. A successful batch publishes as a unit and returns one receipt per entry in input order. A batch uses one durability setting. A batch reader waits for its first message, then returns available messages up to its limit. UDP submits one datagram at a time.
- A new write can carry a self-declared `meta.source` of 1 to 64 UTF-8 bytes without control characters. A pool can supply a default for new messages. The CLI takes `--source`. A stdio MCP server defaults to the name in the client’s initialization when the CLI supplies no source. Forwarding preserves `source`, including its absence, while the destination supplies any verified `sender`.
- The envelope has `seq`, `time`, `meta` and `data`. A JSON message carries native bytes as Base64 strings in `data`, with each path from `/data` marked `bytes/base64` in `meta.types`. An unmarked string remains a string. `meta` contains `tags` and, for writes authenticated with a server access key, `sender`. The server sets `sender` to the key name. A caller cannot supply or preserve `sender` when writing. Direct file, local listener and UDP writes leave `sender` absent. Sequence starts at 1 and defines identity and order within a pool. A message has one timestamp at Unix nanosecond precision. C and Python expose integer nanoseconds, JavaScript exposes bigint nanoseconds, Rust uses `SystemTime`, and Go uses `time.Time`. Text uses UTC RFC 3339 with exactly nine fractional digits. Time can repeat or go backward. A forwarded message gets the destination's sequence and time.

## Limits

| What | Limit and behavior |
| --- | --- |
| Pool file | A plaintext pool requires at least 32,768 bytes. A 32-bit build rejects files above 2,147,483,647 bytes before creating or mapping them. A 64-bit build can address the full [plaintext format range](../plaintext/v1/SPEC.md#layout) through 35,734,127,903,040 bytes, which uses all 4,294,967,295 checkpoint slots. The file system and available address space can lower the usable size. |
| Message and tags | A plaintext message line can use up to 268,435,456 bytes, including the complete envelope and Base64 representation of byte fields. Base64 uses four bytes for each group of up to three input bytes, before JSON punctuation and byte-field metadata. The record must fit in the pool's ring. Tags have no separate count or length limit. A message above the limit fails with `Usage`. Tool and network limits also apply. |
| JSON nesting | A message accepts up to 31 nested containers, counting the `data` object. A deeper value produces `Usage` before the feed publishes it. |
| Pool names | Local names must fit the file system's filename limit, including the `.plasmite` suffix. Use an explicit file path for a pool outside the client's directory. Network references use one pool name. |
| Pool descriptions | `about` and the encoded `example` each accept 1,024 UTF-8 bytes. An over-limit description produces `Usage`. |
| Names in message metadata | A declared source accepts 1–64 UTF-8 bytes. A server access-key name accepts 1–128 UTF-8 bytes. Both reject control characters. |
| Sequence and time | A sequence is a positive unsigned 64-bit integer. A feed after sequence 18,446,744,073,709,551,615 produces `Usage`. Message time uses unsigned 64-bit Unix nanoseconds, from `1970-01-01T00:00:00.000000000Z` through `2554-07-21T23:34:33.709551615Z`. |
| Local resources | Open pool files use operating-system handles and mapped address space. Local readers from the same pool handle share a read mapping. The local API relies on the host's resource limits, which can apply before a file format limit. |
| HTTP input | The maximum request body defaults to 1 MiB. Set `serve --max-body-bytes` to change it. HTTP 413 reports `Usage`, the limit, and the declared size when available. For a body without a declared size, the server stops reading once it exceeds the limit and reports a lower bound. |
| HTTP capacity | Each HTTP listener allows up to 1,536 live reads, 64 fetches, 64 short storage operations, and 64 ordinary MCP requests. When a request hits one of those limits, its `Busy` response names the limit. TLS allows up to 2,048 connections, including pending handshakes, and closes excess connections before the handshake. On Unix the server reserves half of its available file descriptors for other work. The operating system also bounds how many pool files the server can open. |
| UDP | A datagram can carry at most 65,507 bytes, including Plasmite's transport fields. A DATA message including its LF can use 65,483 bytes. Control packets can use up to 4,096 bytes including the header. Operating systems can set lower send limits. The listener allows up to 64 read subscriptions and reports that limit in a `Busy` reply. |
| Serial | An inbound payload can carry up to 65,507 bytes before its checksum. Outbound frames default to 512 bytes, including the delimiter. Change this with `bridge --max-frame`. The bridge counts and skips malformed input and oversized outbound frames. |
| Model Context Protocol reads | Ask for 1–200 matching messages and a `timeout_ms` from 0 to 60,000. A call examines at most 1,000 records and returns a continuation position when more work remains. |

## Errors

Plasmite operations use these error kinds across interfaces: `Usage`, `NotFound`, `AlreadyExists`, `Busy`, `Permission`, `Corrupt`, `Io`, `RetentionGap` and `Internal`. Bindings can reject arguments before calling Plasmite. For example, Python raises `ValueError` for a pool name containing a null byte and `TypeError` for invalid `feed` input. Callers bound waits through cancellation or the binding's wait options. A `RetentionGap` carries `missing` and `next_seq` as described under [Reads](#reads).

## Reads

`follow` and `fetch` return a reader. Opening selects the reader's position before returning to the caller, including in asynchronous APIs. If a caller writes a message after opening a follow and before pulling its first item, the follow delivers that message when it meets the selection.

| Selection | Meaning |
| --- | --- |
| Omitted | `follow` starts at the next unwritten sequence. `fetch` starts at the first retained sequence. |
| `since=oldest` | Start at the first retained sequence, or at the next unwritten sequence if the pool is empty. |
| `since=SEQ` | Start at sequence SEQ, inclusive. SEQ is a positive integer. A value above the next unwritten sequence produces `Usage`. A value below the first retained sequence raises `RetentionGap` before the reader yields anything. |
| `after=SEQ` | Resume after SEQ. The next sequence is SEQ plus one. Zero starts at sequence one. If the next sequence has expired, the read raises `RetentionGap`. If SEQ has no representable successor, the read raises `Usage`. |
| `since=TIME` | Start at the first retained record, in sequence order, whose stored time is at or after TIME. Later records follow in sequence order, including records with earlier times after a clock step. If no retained record qualifies, start after the last sequence present at opening. |
| `last=N` | Start N records back from the last record present at opening. Zero starts at the next unwritten sequence. |

A read accepts at most one of `since`, `after`, and `last`. More than one produces `Usage`. A duration resolves once, relative to the opening time. `last` counts records before the tag filter.

Every stored message contains a `meta.tags` array, even when it is empty. Plasmite preserves the writer's order and stores duplicate tags as written. A record passes a filter when it carries every requested tag exactly, regardless of order or duplicates. Every write path rejects the empty string as a tag with `Usage`. For UDP datagrams and serial frames, the receiver discards and counts the rejected input.

A time start searches the retained range present at opening. A shorter retained history still works because the pool can only search records it has. If retention overtakes the scan, the read reports a `RetentionGap` at the first sequence the scan still needed. After the scan finds a start, the usual loss detection applies.

`fetch` stops at the last sequence present at opening, even while writers continue. A fetch whose start is the next unwritten sequence returns an empty reader.

A local or HTTP reader checks sequence continuity before it applies the tag filter, so a filter can't hide loss. When the reader finds that the pool dropped part of its range, it raises `RetentionGap` before yielding any later record. `missing` is the first missed sequence and `next_seq` is the first sequence still retained when the reader detected the loss. A caller that accepts incomplete history reopens at `next_seq`. CLI `fetch` reports the error and exits nonzero; CLI `follow` reports it on stderr and resumes at `next_seq`.

### Stopping a read

The caller stops a read by closing or dropping the reader, or by cancelling through a supported signal. Use the binding's cleanup mechanism when you leave the loop early. Cancellation keeps messages already returned. Library read options leave counts, idle timeouts and gap policy to the caller. The CLI offers `follow --one` to wait for a single matching message and `follow --timeout DURATION` to bound the read. A timeout exits successfully with the complete messages already written. C, Python and JavaScript readers offer a per-call wait for the next record, which can expire while the reader stays open. Python names its wait in seconds `timeout`. JavaScript names its wait in milliseconds `timeoutMs`. C takes milliseconds. Go passes a context to each read.

### Checkpoints

A checkpoint belongs to one pool. After completing sequence N, resume by opening at N+1. Discard checkpoints when a pool is replaced. Pool information serves inspection; don't advance a checkpoint from it.

## Binding names and representations

| Operation | Python | JavaScript | Rust | Go | C |
| --- | --- | --- | --- | --- | --- |
| Create | `create_pool` | `createPool` | `create_pool` | `CreatePool` | `pls_pool_create` |
| Open | `open` | `openPool` | `Pool::open` | `Open` | `pls_pool_open` |
| Info | `pool.info` | `pool.info` | `pool.info` | `pool.Info` | `pls_pool_info` |
| List | `list_pools` | `listPools` | `list_pools` | `ListPools` | `pls_pool_list` |
| Delete | `delete_pool` | `deletePool` | `delete_pool` | `DeletePool` | `pls_pool_delete` |
| Store | `feed` | `feed` | `feed` | `Feed` | `pls_pool_feed_json` |
| Live read | `follow` | `follow` | `follow` | `Follow` | `pls_pool_follow` |
| Finite read | `fetch` | `fetch` | `fetch` | `Fetch` | `pls_pool_fetch` |

Python and JavaScript provide default-directory module functions and explicit clients. Python opens reads synchronously. JavaScript resolves a Promise after the read opens. Python exposes `RetentionGapError.missing` and `next_seq` and cancels through an event or by closing the reader. JavaScript uses `missing` and `nextSeq` and cancels through an `AbortSignal` or the async iterator's `return`. Both use `plasmite.at(t)` to mark a numeric nanosecond instant, because a bare number means a sequence. Rust uses `pool.reader()` and `pool.writer()` option builders, `SystemTime` for an exact instant, and `recv_timeout(Duration)` for bounded reads. Dropping a Rust reader closes it. Go uses option functions including `Since`, `SinceTime`, `Last` and `Tags`, and contexts for deadlines and cancellation. Rust and Go expose the gap fields with their native casing. C uses size-tagged option structs for open, read and feed, a named reader status, separate gap fields on the error, reader cancel and explicit free. Its typed pool info and list results report zero bounds for an empty pool and own the bytes for the path and any description.

Python applications can also use `plasmite.aio` for local, HTTPS, and UDP pools. Await `pool.follow()` or `pool.fetch()` to open the reader and fix its position. Use `anext(reader)` or `reader.get(timeout=seconds)` to wait for a message. A timeout or task cancellation leaves the reader open. A second concurrent read raises `BusyError` and leaves the first pending. Exit the reader's context or call `aclose()` to close it.

When a batch read times out before its first message, Python `get_many` returns `None` and JavaScript `readMany` returns `null`. A completed reader returns an empty list or array.

Every successful local or HTTPS feed returns a receipt with the committed sequence and time. The CLI prints those fields in the selected output format, and defaults to one JSON line per receipt when piped. A read returns a message. The message owns an immutable snapshot of the stored message and survives both reader and pool closure. Access to sequence, time, tags, sender, and source uses that snapshot without decoding `data`. The first full `data` access decodes and caches the application object. C borrows data as a value reference and can write JSON on demand. Local reads copy a retained record into an owned snapshot. UDP sends return once the socket accepts the datagram because they have no stored result. The synchronous UDP reader also exposes transport events.

| Interface | Explicit encoded input | Export |
| --- | --- | --- |
| Python | `format="json"` | `message.json` returns the JSON envelope |
| JavaScript | `format: "json"` | `message.json` returns the JSON envelope |
| Rust | `pool.feed_json(bytes)` | `message.json()` returns the JSON envelope |
| Go | `pool.FeedJSON(ctx, bytes)` | `message.JSON()` returns the JSON envelope |
| C | `pls_pool_feed_json` takes UTF-8 JSON and returns a receipt | Use `pls_message_to_json` to export the stored message as JSON |

Use `field` in Python or JavaScript to read a single field without decoding the rest. Go offers `Select` for individual paths. Rust decodes a message into the requested type with `message.data::<T>()`. Rust uses `pool.forward(&message)` to forward a message. Pass the message itself to `feed` in Python or JavaScript, or `Feed` in Go. If you only need the sequence or the stored bytes, leave data undecoded. The [upgrade guide](../../docs/record/upgrading-2.0.md) maps former operation variants to these calls. The [language-interface performance record](../../docs/performance/language-interfaces.md) covers the local Rust read, forward and append workloads and links to the per-binding measurements.

## Native library

The 2.0 C library carries its major version in its file name, so a program built for 1.x can't load it by accident:

| Platform | 1.x | 2.0 |
| --- | --- | --- |
| Linux | `libplasmite.so` (soname `libplasmite.so`) | `libplasmite.so.2` (soname `libplasmite.so.2`) |
| macOS | `libplasmite.dylib` (install name `@rpath/libplasmite.dylib`) | `libplasmite.2.dylib` (install name `@rpath/libplasmite.2.dylib`) |
| Windows | `plasmite.dll` | `plasmite2.dll`, with import library `plasmite2.lib` |

The header defines `PLS_ABI_MAJOR 2`, and the library exports `uint32_t pls_abi_major(void)`, which returns 2. Python and Go load the versioned file. The npm package places that same versioned library next to the Node add-on, which links dynamically against its versioned name. All three check `pls_abi_major()` at load before using other Plasmite calls. A mismatch fails with a clear error. The versioned filenames allow 1.x and 2.0 libraries to coexist.

## CLI

- `feed POOL [OBJECT]`, `follow POOL` and `fetch POOL [SEQ]` use the shared operations. `--create` asks `feed`, `follow` or `duplex` to create a missing pool at the default size, for local and HTTPS pools. `pool create --size SIZE` sets a custom size. `pool create --about TEXT --example JSON` sets the optional description and example. `pool describe NAME` replaces both, with omitted fields cleared. `pool info` and `pool list` show descriptions.
- `plasmite` with no command lists the pools in the pool directory, like `pool list`, and adds a hint line in a terminal.
- `--since` accepts a decimal sequence, `oldest`, RFC 3339 or a relative duration. `follow` and `fetch` also accept `--after SEQ`, `--last N` or `-n N`, and a repeatable `--tag TAG`.
- `follow --one` exits successfully after writing the first matching message on every platform. With the default start, it waits for a new message. On Linux and macOS, local follow also exits successfully when its downstream command closes the pipe, even while the pool is quiet. Use `--one` for scripts that must work across shells, including PowerShell pipelines that keep the pipe open after taking one message.
- `fetch POOL SEQ` requests exactly one sequence. It prints that record, reports `RetentionGap` if retention removed the record, reports `NotFound` if SEQ is the next unwritten sequence, and reports `Usage` if SEQ is zero or beyond the next unwritten sequence. With local and HTTP library reads, take the first item of `fetch(since=SEQ)`. An empty reader means SEQ isn't written yet. For UDP, the requested datagram may go missing in transit, and the CLI reports `NotFound` if the subscription completes without receiving it.
- `feed` accepts a positional object or stdin. Text with exactly `seq`, `time`, `meta` and `data` counts as a forwarded message if `meta` is an object containing `tags`. Plasmite keeps `data`, `tags`, and `source` when forwarding. Other objects are application data. The source `seq` must be positive and the source `time` may use any valid RFC 3339 form. A malformed reserved envelope fails with `Usage`, and `--tag` with a forwarded message produces `Usage`. By default `feed` recognizes JSON objects and marked YAML documents from their syntax. Set `--input-format` to `json`, `yaml` or `lines` to choose explicitly.
- `--input-format lines` stores one `{"line":"..."}` object per input line. A line ends at `\n`; a trailing `\r` is removed. A final line without a newline is stored. Input that isn't valid UTF-8 fails with `Usage` at the offending line, after the earlier lines are stored.
- `follow`, `fetch`, and `duplex` default to `compact` in a terminal. Each line shows the local time, sequence, author label if present, tags, and compact JSON data, trimmed to fit the terminal. The author label uses `meta.source` or `meta.sender` when only one is present. When both are present, it prints `source via sender`. To see the complete message in a terminal, select `--format pretty` or `-o pretty`. Output to a pipe or file defaults to one complete JSON message per line. Diagnostics go to stderr. The exit status reports how the read ended.
- `duplex` opens its receiver before sending and uses the shared feed and follow options where they apply.
- `serve --ready-file PATH` writes the bound HTTPS socket address as plain text after all listeners start. The address includes the port and encloses IPv6 hosts in brackets. If publication fails, the server shuts down and reports `Io`.

## HTTP

The pool collection is `/pools`, and `/pools/{pool}` names a pool. Every HTTP response carries `Plasmite-Version: 2`.

A pool list includes 1.x files so a reader can find them alongside the 2.0 pools. A 1.x entry has a `warning` with the upgrade instructions and empty bounds. Its ring fields are zero.

- POST on the collection takes `{"pool":"events","size_bytes":1048576}` and returns `{"pool":…}`. The size defaults to 1 MiB, and the request can include `about` and `example`. `PUT /pools/{pool}/description` replaces both and returns `{"pool":…}`. GET on the collection returns `{"pools":[…]}`. GET on a pool returns `{"pool":…}` with an `incarnation` that identifies the current pool file. DELETE returns `{"ok":true}`. Use GET to open an existing pool. PUT on a pool takes no body, creates it with defaults if missing, and returns the same pool details as GET. PUT leaves an existing pool's contents, size and description intact.
- GET `/pools` with `Accept: text/event-stream` streams `pools` events with a snapshot on connection and whenever the pool list or pool state changes. Each snapshot contains the `pools` array with ring layouts and an `available` flag. The browser uses the layouts to draw messages in the pool map.
- POST `/pools/{pool}/feed` takes an object-valued `data` with optional `tags`, `source`, `durability`, and `meta`. Inside `meta`, the server accepts only `types` and `source`. It rejects `sender`, `tags` and every unknown key. Give `source` either at the top level or in `meta`. The server returns `{"seq":…,"time":…}` with an RFC 3339 timestamp.
- POST `/pools/{pool}/feed-many` takes `{"messages":[…],"durability":"fast"}`. Each entry accepts the same JSON data and metadata as one feed. Durability applies to the request as a whole, and the server rejects per-entry durability. The response is `{"receipts":[…]}`. The request shares the server's HTTP body limit and the batch must fit in the pool's ring.
- GET `/pools/{pool}/follow` and `/pools/{pool}/fetch` read with `since`, `after`, `last` and repeated `tag` query parameters. Both resolve the opening position before the successful response reaches the caller.
- The [1.x authentication rules](../remote/v0/SPEC.md#authentication--access) still apply, with the browser session at `/browser/session` and its cookie at `Path=/`. Access keys default to full access. A read-only key can list and read the served directory. Writes, pool creation, description changes, deletion and opening with `create=true` require a full-access key. The server caps request bodies at 1 MiB by default (`--max-body-bytes`). The server limits short storage operations, finite fetches, ordinary MCP requests, and live reads separately. HTTP follows, MCP follow calls, and MCP event streams share the live-read limit on each listener. The server uses a 30-second deadline for opening a read, delivering a fetch response, or waiting for a stalled follow to make progress.

Upgrade the server and clients together. A 2.0 server answers the old versioned pool routes with HTTP 426 and an error naming the required protocol version. A 2.0 client treats a 404 from a pool route without `Plasmite-Version: 2` as a server version mismatch.

### Stream endings

An HTTP follow keeps the same pool open, including while it waits for new messages. If the output queue stays full for the server's timeout, the server stops reading the pool and frees the stream slot. It sends an `Io` error after the queued messages if the connection can still deliver the error.

When the server ends a read and the connection can deliver the ending, it sends exactly one control record.

| Type | Meaning | Client library behavior |
| --- | --- | --- |
| `complete` | A fetch reached its upper bound. | Ends the reader normally. |
| `error` | The read failed. Carries the standard structured error, such as `RetentionGap` with `missing` and `next_seq`. | Raises the error. |
| `cutoff` | A fetch reached the server's time limit. Carries `next_seq`, the next unexamined sequence, and `until`, the original upper bound. | Sends a new fetch request with `since=next_seq` and the same `until`. |

The server sends every matching record before it advances past it, so a cutoff never skips one. The next request uses the cutoff's `next_seq` even when the response carried no matching records. A continued fetch keeps its original upper bound. The HTTP protocol uses `until` only to continue a fetch. A cutoff never hides a retention gap or turns incomplete history into a successful completion. A response that ends without a control record raises `Io`, unless the caller cancelled or closed the reader.

Each successful read response carries `Plasmite-Incarnation`, the opaque identity of the opened pool. A client sends that identity as the `incarnation` query parameter when it continues a fetch. The server checks it before validating the resumed range, and the client checks the response identity before accepting records. A different identity ends the read with `NotFound`. A continuation with a missing identity raises `Io`.

Fetching one record over HTTP opens a fetch and closes it after the first record. Closing a response early stops the server's work for that read promptly.

### JSON stream

A JSON stream uses `Content-Type: application/jsonl` and carries one object per line. Message records are envelopes. Control records have a top-level `type` of `complete`, `error` or `cutoff`. For `error`, the structured details appear in an `error` field.

## UDP

`feed` submits a datagram and returns no stored receipt. `follow` and `fetch` accept every selection in [Reads](#reads). A UDP `fetch` is a finite subscription that ends when the client receives terminal progress or an error. UDP doesn't offer pool lifecycle or inspection. Reads deliver received messages in arrival order, including duplicates and late messages, alongside the server's skip and progress events. A server-announced retention gap rejects or ends the subscription with `RetentionGap`, `missing` and `next_seq`. A completed UDP fetch can miss datagrams without an error. The [UDP transport spec](../udp/v2/SPEC.md) defines wire limits, skip reasons, leases and the receive policy.

## MCP

Local stdio and direct HTTPS register the same tool schemas and use the same storage operations. `plasmite_feed`, `plasmite_fetch` and `plasmite_follow` cover messages, alongside `plasmite_pool_create`, `plasmite_pool_info`, `plasmite_pool_list` and `plasmite_pool_delete`. Pool resources use `plasmite:///pools/{name}` and include the pool description when one exists. `plasmite_pool_create` accepts `about` and `example`. Pool info and lists return both fields when present. On HTTPS, both protocol versions omit write tools from read-only grants and return `Permission` for any direct write call with such a grant.

Plasmite supports [MCP `2026-07-28`](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning) and [MCP `2025-11-25`](https://modelcontextprotocol.io/specification/2025-11-25) on both transports. With `2026-07-28`, clients can call `server/discover` or send a tool or resource request directly. Each request carries the protocol version and client capabilities in `params._meta`. Successful results include `resultType: "complete"` and server identity. Clients using `2025-11-25` start with `initialize` and `notifications/initialized`.

With `2026-07-28`, [Streamable HTTP](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http) requests mirror the version and method as `MCP-Protocol-Version` and `Mcp-Method`. Tool calls and resource reads also mirror the tool name or resource URI as `Mcp-Name`. The server rejects missing or mismatched headers. With `2025-11-25`, HTTP requests carry `MCP-Protocol-Version: 2025-11-25` after initialization, and the initialization notification returns HTTP 202. Both revisions use the same HTTPS access grants and require Client ID Metadata Documents for new sign-ins.

For both revisions, `plasmite_feed` accepts optional `meta.types` for native byte fields and ignores a caller-supplied `sender` argument. Signed-in HTTPS writes record the access key name in `meta.sender`. Local MCP writes omit the field.

`plasmite_fetch` and `plasmite_follow` accept inclusive `since`, `last` and `tags`. Each call returns one batch. `count` defaults to 20 and accepts 1 through 200. `plasmite_follow` accepts `timeout_ms` from 0 through 60,000 (default 10,000). Each call examines at most 1,000 records, including records the tag filter rejects. Messages in results leave out `time` unless the call sets `include_time: true`; agents rarely need it and it costs about half the tokens of each envelope. Each successful result returns `next_seq`, the next unexamined sequence, and `ended`. A fetch that reaches its opening upper bound returns `complete`. Hitting a count, scan or wait limit returns `limit`. Continue by passing `next_seq` as `since` if it contains a sequence.

Retention loss returns a structured `RetentionGap` error with `missing` and `next_seq`. If the reader finds an error after collecting messages, it first returns the collected prefix with `ended: "limit"` and points `next_seq` at the first unread sequence. Resume there to check that sequence. Reading a pool resource returns the same result shape as a fetch of the last 20 messages with `include_time: true`. A successful `plasmite_feed` returns only the stored message's `seq` and `time`, because the caller already holds its data and tags.

The server offers three prompts through `prompts/list` and `prompts/get`. `coordinate` takes a required `pool` and an optional `name` and asks the agent to work with others through that pool. `catch_up` takes a required `pool` and an optional `since` and asks the agent to read the pool and summarize it. `setup` takes no arguments and directs an agent with an active MCP connection through project setup and reporting progress. An unknown prompt or a missing required argument returns invalid params.

### Progress messages

The browser pool page reads this convention from ordinary messages. Store one job per progress pool and size it to keep the plan and updates for that job.

| Tag | Data |
| --- | --- |
| `plan` | `{"title":"Deploy to staging","steps":[{"id":"deploy","title":"Deploy"}]}`. Step IDs must be unique and nonempty. |
| `step` | `{"step":"deploy","status":"in_progress","note":"Preparing the staging build"}`. Status can be `in_progress`, `done`, `failed` or `skipped`. Optional `pool` names a result pool to show live. Optional `commands` lists commands to show with copy buttons. |
| `question` | `{"ask":"Which region?","choices":["East","West"]}`. Omit `choices` for free text. |
| `answer:<question seq>` | `{"answer":"West"}`. The tag carries the question's decimal sequence exactly. |

The page reads these messages in sequence order. The newest plan defines the title and step order. Steps with an ID still in the plan keep their latest update. A step with no update shows as pending. A question sits under the active step when it arrives, or under the checklist if no step is active. The first answer to a question closes it. The job finishes when each step is done or skipped. [Example](../../docs/agents.md#report-progress)

### Events

On Streamable HTTP with `2026-07-28`, Plasmite advertises the beta [MCP Events extension](https://modelcontextprotocol.io/extensions/events/overview). `events/list` exposes `pool.message` with push delivery. Call `events/stream` with `Mcp-Name: pool.message`, one pool name in `arguments.pool`, and optional exact-match `arguments.tags`. A message must have every requested tag.

An event's `data` contains `pool` and `seq`, a decimal sequence string. Use `seq` as `since` with `plasmite_fetch` to read the message. An absent or null cursor starts at the live tail. A saved cursor replays retained messages and carries the pool incarnation so a recreated pool cannot reuse the old position. Active and heartbeat notifications carry the next position the server has checked. The stream signals skipped messages or a replaced pool on reconnect with `truncated: true`. Closing the response ends the subscription. Losing access ends the stream. Event streams share the live-read limit with other pool readers.
