# Plasmite device wire protocol

This specification defines the bytes that devices and clients exchange with Plasmite over UDP and serial links in Plasmite 2.0. It has two audiences:

- **Device builders** who want a sensor or microcontroller to send readings, with no Plasmite code on the device. Read [Feed messages](#feed-messages), [Send over UDP](#send-over-udp) and [Serial frames](#serial-frames).
- **Client implementers** who want to read a pool over UDP. Plasmite's own CLI and libraries already do this; the [UDP reads](#udp-reads) section defines the protocol they use.

To send a first reading before writing any device code, start with the [sensor cookbook](../../../docs/cookbook.md#collect-sensor-readings-over-udp). The [serving guide](../../../docs/record/serving.md#send-and-read-over-udp) covers starting a server with UDP. Plasmite 1.3 used different contracts for [UDP input](https://github.com/sandover/plasmite/blob/v1.3.0/spec/udp/v0/SPEC.md) and [UDP reads](https://github.com/sandover/plasmite/blob/v1.3.0/spec/udp/v1/SPEC.md).

## How it fits together

A device sends a *feed body*, which holds one message. Over UDP, the device wraps the body in a datagram that names the pool. Over serial, the device wraps it in a frame, and `pls bridge`, running on the computer the device plugs into, already knows which pool to write. Either way, the server assigns the message its sequence number and time and stores it like any other.

UDP and serial trade guarantees for simplicity. A UDP send confirms only that the local operating system accepted the datagram: messages can be lost, duplicated or reordered, and nothing is encrypted, authenticated or retransmitted. Use these links on a network you control, for data where the next reading makes up for a lost one. Use HTTPS when you need a stored receipt or authentication.

## Feed messages

A feed body takes one of two forms, chosen by its first byte. A receiver decodes by the first byte alone and rejects any first byte other than `{` or zero.

**JSON body**, first byte `{`: one UTF-8 JSON object with these top-level keys, and nothing after it:

| Key | Required | Contents |
| --- | --- | --- |
| `data` | Yes | An object: the message payload |
| `tags` | No | An array of non-empty strings, stored in order with duplicates kept |
| `meta` | No | An object that may hold only `types` and `source` |

Inside `meta`, `types` marks byte fields in `data`: it maps JSON Pointers under `/data` to `bytes/base64`, as in stored messages. `source` is the device's own label, 1 to 64 UTF-8 bytes with no control characters. A receiver rejects duplicate or unknown keys at either level, including `meta.sender` and `meta.tags`, since tags belong at the top level.

```json
{"data":{"temp_c":21.4},"tags":["kitchen"],"meta":{"source":"sensor-7"}}
```

**Raw bytes body**, first byte zero: the bytes after the zero are the payload, possibly empty. The server stores them as a byte field, `data.bytes`, marked `"/data/bytes":"bytes/base64"` in `meta.types`. A raw body carries no tags.

A device that has its own clock can put timestamps in `data`. To save space and pool history, pack several samples into one message: the stored envelope alone can exceed 100 bytes, so one message per sample at 1 kHz fills a 1 MiB pool in seconds.

## Send over UDP

A feed datagram is the pool name in UTF-8, one zero byte, then the feed body:

```text
sensors\0{"data":{"temp_c":21.4}}
```

The name follows the ordinary rules for pool names. A receiver rejects an empty name, a path, a missing separator and an empty body.

A datagram can hold at most 65,507 bytes, excluding IP and UDP headers, and an operating system can set a lower limit. Plasmite doesn't split or reassemble messages. The server accepts each valid datagram it receives, so a duplicated datagram becomes two messages.

## Serial frames

A serial frame carries one feed body, without the pool name, protected by a checksum:

1. Take the payload and append its CRC-32C as four big-endian bytes. CRC-32C uses the reflected Castagnoli polynomial, an initial value of all ones and a final XOR of all ones; the check value for ASCII `123456789` is `e3069283`.
2. Encode the payload and checksum together with Consistent Overhead Byte Stuffing (COBS), which removes every zero byte.
3. Append one zero byte as the delimiter.

A receiver discards a malformed, oversized or checksum-failing frame, counts it, and resumes at the next delimiter. An empty frame carries no message.

### Device to bridge

Each frame from the device holds one feed body, which the bridge writes to its readings pool. Tags come from the JSON body or from the bridge's `--tag` option. The message's source is the body's `meta.source` when it has one, and otherwise the bridge's `--source` for the port. Inbound payloads can hold up to 65,507 bytes before the checksum.

### Bridge to device

The bridge sends the device each new message from a separate command pool, so a reading from the device never comes back as a command. It picks the form by the message's data:

- If `data` holds exactly one field, a byte field named `bytes`, the payload is a zero byte followed by those raw bytes, with no envelope.
- Otherwise, the payload is the complete stored message line, from `{` through its final LF. A Base64 string without a byte marker uses this form too.

Outbound frames are at most 512 bytes on the wire by default, including the delimiter, so a small device can budget half a KiB for one command. `bridge --max-frame` sets another limit to match the device's buffer. The bridge skips and counts any command whose frame exceeds the limit.

### Choosing a baud rate

At 1 kHz, 16-byte readings alone need 16,000 bytes per second, while a 115,200-baud UART with 8N1 framing carries 11,520. One reading in each 23-byte frame needs about 230,000 baud at 1,000 frames per second, which leaves a 230,400-baud link almost no margin. Use 460,800 baud, the bridge's default; or pack two readings into each 39-byte frame at 230,400 baud, which delays the first reading by a millisecond. USB serial or a lower sample rate also works.

## Feed test vectors

These vectors use the pool name `imu`; the serial forms carry the same bodies without the name. The binary serial reading's checksum contains a zero byte, which COBS keeps inside the frame. Hex includes the final delimiter where there is one.

| Vector | Bytes | Hex |
| --- | ---: | --- |
| Binary UDP feed | 21 | `696d75000015151515151515151515151515151515` |
| Binary serial reading | 23 | `011315151515151515151515151515151515bc7602e100` |
| JSON UDP feed | 97 | `696d75007b2264617461223a7b226279746573223a22465255564652555646525556465255564652555646513d3d227d2c226d657461223a7b227479706573223a7b222f646174612f6279746573223a2262797465732f626173653634227d7d7d` |
| JSON serial reading | 99 | `627b2264617461223a7b226279746573223a22465255564652555646525556465255564652555646513d3d227d2c226d657461223a7b227479706573223a7b222f646174612f6279746573223a2262797465732f626173653634227d7d7d5cf1281600` |
| Binary serial command for bytes `de ad` | 9 | `0107deadb2cd05f900` |
| JSON serial command | 98 | `617b22736571223a312c2274696d65223a22323032362d31312d33305431383a30303a30302e3030303030303030305a222c226d657461223a7b2274616773223a5b5d7d2c2264617461223a7b226f70223a2273616d706c65227d7d0a1766efa700` |

## UDP reads

A server started with `--udp` only accepts feeds. `--udp-follow` also lets clients read, on the same address: the saved or configured UDP address, or `127.0.0.1:9701`. An installed server keeps reads off unless you pass `--udp-follow`, and omitted options keep the saved settings; `serve install --no-udp-follow` turns reads off and `--no-udp` turns UDP off entirely.

### Addresses

`feed`, `fetch`, `follow` and `duplex` accept `udp://HOST:PORT/POOL`; other commands reject the scheme with `Usage`. The port is required, and the path is exactly one pool name, decoded and checked by the ordinary name rules. A client rejects credentials, queries, fragments, encoded or literal path separators and longer paths. It resolves the host once, preferring IPv4 when the host has both address families, to match the default listener. It refuses broadcast and multicast addresses, and uses the resolved endpoint for every packet of the read.

### Packets

Every read packet starts with a 24-byte header. Its first byte is zero, which can't begin a pool name, so a server never mistakes a read packet for a feed, and a server too old to understand it rejects it without storing anything.

| Bytes | Field |
| --- | --- |
| 0 | Zero |
| 1–4 | ASCII `PUDP` |
| 5 | Protocol version, `2` |
| 6 | Opcode |
| 7 | Zero |
| 8–23 | A random 128-bit subscription ID chosen by the client |

| Opcode | Sender | Body after the header |
| --- | --- | --- |
| 1 SUBSCRIBE | Client | JSON request |
| 2 CLOSE | Client | None |
| 3 CHALLENGE | Server | JSON with a cookie |
| 4 PROGRESS | Server | JSON stream status |
| 5 SKIP | Server | JSON skipped range |
| 6 ERROR | Server | JSON error |
| 7 DATA | Server | One stored message line |

A DATA body is the stored message line in UTF-8, including its final LF, with the sequence number and time in its envelope. It can hold up to 65,483 bytes. A client validates the message before using it.

A CLOSE packet consists of the header alone. SUBSCRIBE, CHALLENGE, PROGRESS, SKIP and ERROR each carry one JSON object with no unknown or duplicate fields. A control packet never exceeds 4,096 bytes. Both sides reject unknown opcodes, a nonzero byte 7, malformed fields, and packets from an unexpected endpoint or subscription ID.

To keep the server from amplifying spoofed traffic, a client pads its first SUBSCRIBE with trailing JSON whitespace to at least 256 bytes, and until the client proves it can receive replies, no server reply is longer than the packet that caused it.

### Control objects

| Packet | Fields |
| --- | --- |
| SUBSCRIBE | Optional `selection` and `cookie`. Without a selection, the packet renews an existing read. |
| `selection` | `pool`, a valid pool name; `start`; and `live`, true to keep following or false to stop at the end |
| `start` | `kind`: `new`, `last`, `since`, `ago` or `sequence`. Every kind except `new` has an unsigned 64-bit `value`: a message count, Unix nanoseconds, a duration in nanoseconds, or a sequence number. |
| `cookie` | `expires_ms`, the server's monotonic time, and `mac`, an HMAC-SHA256 in unpadded base64url |
| CHALLENGE | `cookie` |
| PROGRESS | Unsigned `start_seq` and `next_seq`, optional `end_seq`, `lease_ms`, and boolean `terminal` |
| SKIP | Inclusive unsigned `first` and `last`, and `reason`: `oversized`, `retention` or `pressure` |
| ERROR | A stable error `kind` and a `message`. A `RetentionGap` error adds unsigned `missing` and `next_seq`, with `0 < missing < next_seq`. |

`start_seq` and a finite `end_seq` never change during a read. `next_seq` counts the records the server has tried to send, not the pool's newest sequence. No control object ever contains a local path or a secret.

### Subscription lifecycle

1. **Subscribe.** The client opens a fresh socket, picks a random subscription ID and sends SUBSCRIBE with a selection.
2. **Prove reachability.** Before it opens a pool or keeps any state for the client, the server replies with CHALLENGE. The cookie signs the client's IP address and port, the subscription ID, an expiry and the selection in canonical form, using a random secret held by the server process. It lasts ten seconds.
3. **Confirm.** The client sends SUBSCRIBE again with the same selection and the cookie. Only a valid cookie lets the request reach a pool. A cookie proves the client can receive replies, never who it is. A server with reads disabled answers `Permission`, but only after this proof.
4. **Admission.** The server allows 64 UDP reads at once, separately from its HTTP limits. Preparing a read takes one slot and must finish within five seconds. A repeated request with the same selection shares the preparation or gets the current progress, never a restarted read; a conflicting selection gets `Usage`; a full server gets `Busy`.
5. **Stream.** The server sends PROGRESS, then DATA for each matching record. PROGRESS goes first, but packets can arrive in any order, so a client accepts DATA that arrives before it.
6. **Renew.** The client sends SUBSCRIBE without a selection every ten seconds. Each renewal from the same endpoint and subscription ID extends a thirty-second lease. The server answers with PROGRESS, even on a quiet pool, and repeats the final PROGRESS or error once the read has ended. A client that hears nothing from the server for thirty seconds ends the read with `Io`.
7. **Close.** The client sends CLOSE once, as a best effort; a lost CLOSE simply lets the lease expire.

Only the initial SUBSCRIBE exchange retries, once a second for up to five seconds. Feeds and DATA never retry. A client doesn't reconnect automatically or reuse a subscription ID, and a server restart ends every read. If someone deletes or replaces the pool, the read ends with `NotFound`, so a read never continues into a different pool that reuses sequence numbers; the server checks the pool file's identity before sending and on quiet renewals.

A finite read ends when its range is done. The server keeps the final PROGRESS and the pool's identity until the client closes or the lease expires, but releases the pool and its worker right away. A client that lost the final PROGRESS gets it again on its next renewal, without the DATA being resent. Nothing acknowledges individual messages or confirms complete delivery.

### Where a read starts

The `start` kind picks the first record when the read opens:

- `new` starts after the newest record for a live read, and at the oldest retained record for a finite one.
- `last` starts N records before the end, up to what the pool holds. Zero starts at the next unwritten sequence.
- `since` starts at the first retained record whose time is at or after `value`. `ago` does the same, measuring back from the server's clock when the read opens. Either kind starts after the newest record when no record qualifies. The start is set once, and later records can carry earlier times.
- `sequence` starts at `value`. Client libraries send zero for `oldest`, which selects the oldest retained record or sequence 1 if none remain. A positive value below the oldest retained sequence returns `RetentionGap`. A value past the next unwritten sequence returns `Usage`. A value equal to the next unwritten sequence starts there.

A finite read stops at the newest record when it opened, and a live read keeps going. Client libraries map their [read selections](../../v2/SPEC.md#reads) onto these kinds, and filter tags themselves after each DATA arrives.

### Receive ordering and notices

UDP reads favor delivering what arrives over reconstructing what was sent:

- A client delivers each valid DATA packet for its read as soon as it arrives, in arrival order, subject to the selection and tag filters. Late messages and duplicates are delivered too: arrivals `10, 12, 11, 12` produce `10, 12, 11, 12` when all four match.
- A client never buffers to reorder, suppresses duplicates, asks for a resend or fetches missing messages another way.
- A gap in sequence numbers, or PROGRESS moving past a message the client hasn't seen, doesn't mean that message was lost. Neither produces a gap notice or stops later DATA from being delivered.
- A client reports the skips the server announces. A SKIP or PROGRESS never makes a later-arriving DATA packet ineligible. The server never truncates an oversized message; it sends SKIP instead. Filters never produce skips.
- A finite read ends at the first valid final PROGRESS and delivers the DATA it already accepted. DATA still in flight may go unread, so a completed read doesn't promise every message arrived. The client adds no grace period and no repair exchange.

A message can fit in a feed datagram and still exceed the DATA limit once Base64 and the envelope expand it; the server reports it as an `oversized` skip. Oversized and `pressure` skips reach the CLI as structured `udp-skip` notices, and make a completed range `fetch` exit 1. The public `Skip` event describes a server skip, and its `Unknown` reason, in the libraries and C, stays reserved. A `retention` SKIP carries a retention error with `missing = first` and `next_seq = last + 1`.

When the pool drops part of an open read's range, the server sends a final `RetentionGap` error and repeats it on renewals. If the requested start has already been dropped when the read opens, the server refuses it with the same error. CLI `fetch` then exits 9, and CLI `follow` reports the gap and starts a new read at `next_seq`.

A finite read that ends with no skip or error can still have missed datagrams. A `fetch POOL SEQ` for one sequence succeeds only if that message arrives. An unreachable server eventually produces `Io`.

### Version mismatch

A version 2 client sends only version 2 requests and discards packets of any other version; if no compatible server answers, its startup timeout applies.

A version 2 server answers a well-formed version 1 SUBSCRIBE with a version 1 ERROR that echoes the subscription ID, so a 1.x client learns why it failed:

```json
{"kind":"Usage","message":"This server speaks UDP version 2. Upgrade your Plasmite client."}
```

The server sends it only when the whole reply fits within the request's size, counts it against its rate limit for unverified replies, and opens no subscription. It drops every other packet with a mismatched version.

### Server behavior under load

- One bounded worker handles feeds, so reads can't slow down storage. When it falls behind, the server drops whole datagrams.
- Each reader has at most one packet in flight and no unbounded queue. When the socket can't accept more, the server moves on and counts the pressure.
- The server caps unverified CHALLENGE replies globally and keeps no table of challenges.
- Read workers yield between bounded batches, so neither sending nor searching history blocks receiving.
- These limits don't replace congestion control on the open Internet; this version supports networks you control.

The server reports ready once every listener has bound. On shutdown it stops admitting reads, cancels readers, finishes any feed in progress, stops its workers and releases its sockets. HTTPS access keys and revocations don't apply to UDP.

### Read test vectors

| Vector | Bytes | Hex |
| --- | ---: | --- |
| Version 2 DATA, subscription ID all zeros | 116 | `0050554450020700000000000000000000000000000000007b22736571223a312c2274696d65223a22323032362d31312d33305431383a30303a30302e3030303030303030305a222c226d657461223a7b2274616773223a5b5d7d2c2264617461223a7b226f70223a2273616d706c65227d7d0a` |
| Version 1 ERROR, subscription ID all zeros | 116 | `0050554450010600000000000000000000000000000000007b226b696e64223a225573616765222c226d657373616765223a22546869732073657276657220737065616b73205544502076657273696f6e20322e205570677261646520796f757220506c61736d69746520636c69656e742e227d` |

The version 1 ERROR answers a version 1 SUBSCRIBE with the same subscription ID and the body `{"selection":{"pool":"imu","start":{"kind":"new"},"live":true}}`, padded with ASCII spaces to 256 bytes. A shorter request gets no reply.
