# Plasmite device wire protocol

This is the Plasmite 2.0 contract for UDP and serial device links.
The [1.3 UDP input contract](https://github.com/sandover/plasmite/blob/v1.3.0/spec/udp/v0/SPEC.md)
and [1.3 UDP follow contract](https://github.com/sandover/plasmite/blob/v1.3.0/spec/udp/v1/SPEC.md)
preserve the earlier behavior.

To send a reading before writing device code, start with the [sensor cookbook](../../../docs/cookbook.md#collect-sensor-readings-over-udp). This specification describes the bytes a device sends and how the hub handles them.

## Feed messages

A UDP feed datagram starts with a UTF-8 pool name, then a zero byte, then the
body. Apply the ordinary named-pool rules. Reject an empty name, a path, a
missing separator, or an empty body. On a serial link, the bridge already
knows the readings pool. It decodes the same body without the pool name or
its separator.

- A body whose first byte is `{` contains one UTF-8 JSON object with required
  object-valued `data` and optional string-array `tags`. Reject duplicate or
  unknown top-level keys and trailing content. An ordinary UDP client uses this
  body. Optional `meta.types` maps JSON Pointers to `bytes/base64` markers
  for native byte fields in `data`. Optional `meta.source` carries a
  self-declared name of 1 to 64 UTF-8 bytes without control characters.
  `meta` accepts only `types` and `source`, so the receiver rejects
  `sender`, `tags` (which go at the top level), and any other key under `meta`.
  The receiver preserves tag order and duplicates. An empty string in the tag
  array invalidates the body.
- A body whose first byte is zero carries opaque bytes after that byte. The hub
  stores them as `data.bytes`, with `"/data/bytes":"bytes/base64"` in
  `meta.types`. An empty byte field is valid. The body carries no tags.
- Reject any other first byte. Decode according to the first byte only.

The hub assigns sequence and time. A device can put its own clock ticks inside
its payload. A UDP send confirms only local socket submission. UDP can lose,
duplicate, or reorder datagrams, and each accepted duplicate creates another
message. Use a controlled network. UDP supplies no stored receipt, encryption,
authentication, or retransmission.

The UDP limit is 65,507 bytes, including the Plasmite fields and excluding IP
and UDP headers. An operating system can impose a lower limit. Plasmite does
not fragment or reassemble feed messages. A message may fit as a feed and exceed
the limit as a follow reply, for example after Base64 and the envelope expand it.
The server reports that reply as an oversized skip.

## Serial frames

Append the CRC-32C of the payload as four big-endian bytes. Use the Castagnoli
polynomial with reflected input and output, an initial value of all ones and a
final XOR of all ones. Encode the payload and checksum together with Consistent
Overhead Byte Stuffing (COBS), then append one zero byte as the delimiter.
There are no zero bytes inside the encoded frame. The check value for ASCII
`123456789` is `e3069283`.

From the device, the payload is one feed body as described above. The bridge
writes it to the configured readings pool. Set tags in the JSON form or
through the bridge. If a JSON feed supplies `meta.source`, use it. Otherwise,
use the bridge's source for the port if it has one. Binary feeds can use
that same port source.

From the bridge, the payload comes from the separate command pool. If the
message's data object contains exactly one field, a native byte field named
`bytes`, send a zero byte followed by those raw bytes. This form omits the
message envelope. Otherwise, send the complete JSON message line, starting
with `{` and ending with LF. A Base64 string without a byte-field marker
still uses the JSON form. A reading from the device never becomes an outbound
command.

The bridge accepts decoded inbound payloads up to 65,507 bytes before the
CRC. A receiver discards a malformed, oversized, or CRC-invalid frame and
resumes at the next delimiter. Empty frames carry no message.

The bridge defaults to a maximum outbound frame of 512 bytes on the wire,
including the delimiter. This lets a small device budget half a KiB for one
complete encoded command. A bridge configured for a device with a different
buffer can use that device's limit. Skip and count any command whose encoded
frame exceeds the limit. Count inbound frames the bridge discards as well.
Each valid frame carries one Plasmite message. A device can put several
samples inside that message.

## Enablement and targets

`serve --udp` retains append-only behavior. `--udp-follow` explicitly enables
reads and input, using the saved/configured UDP address or 127.0.0.1:9701.
Installed settings default follow to false; omitted options preserve settings.
`serve install --no-udp-follow` withdraws reads; `--no-udp` removes both.

Feed, fetch, follow and duplex accept `udp://HOST:PORT/POOL`. Port is explicit. Decode one
pool-name segment and apply ordinary named-pool validation. Reject credentials,
queries, fragments, encoded/native separators, and arbitrary paths. Resolve a
host once, preferring IPv4 when both address families exist to match the default
listener; accept no broadcast/multicast endpoint. Keep that endpoint for every
send and follow from the client. Other commands
reject this scheme with Usage.

## Common header

New control/data packets start with NUL, which cannot start a valid v0 pool
name. Old servers reject them without appending anything.

| Byte offsets | Field |
| --- | --- |
| 0 | NUL |
| 1–4 | ASCII PUDP |
| 5 | Version 2 |
| 6 | Opcode |
| 7 | Zero alignment padding |
| 8–23 | Random 128-bit client subscription ID |

| Opcode | Direction / body |
| --- | --- |
| 1 SUBSCRIBE | Client: typed JSON request |
| 2 CLOSE | Client: no body |
| 3 CHALLENGE | Server: cookie JSON |
| 4 PROGRESS | Server: stream bounds/status JSON |
| 5 SKIP | Server: skipped range JSON |
| 6 ERROR | Server: stable error kind/message JSON |
| 7 DATA | Server: one complete JSON message line |

DATA starts at offset 24. It carries the stored JSON message line in UTF-8,
including the final LF, with its sequence and timestamp in the JSON envelope.
The line can occupy up to 65,483 bytes. Validate the message before exposing it.

For a well-formed version 1 SUBSCRIBE, a version 2 server replies using the
version 1 ERROR shape and echoes the subscription ID. The body is
`{"kind":"Usage","message":"This server speaks UDP version 2. Upgrade your Plasmite client."}`.
Send it only when the complete response fits within the request size. The
server allocates no subscription and drops all other mismatched packets.
Upgrade replies share the server's rate limit for unverified replies.

A version 2 client discards packets of another version and sends only version
2 subscription requests. If no compatible server replies, the startup
timeout applies. Both sides also reject unknown opcodes, nonzero padding,
malformed fields, and unexpected endpoints or subscription IDs.

Control packets never exceed 4096 bytes and contain one JSON object, with no
unknown/duplicate fields. Initial SUBSCRIBE packets include trailing JSON
whitespace to make their total length at least 256 bytes. Before verifying
return reachability, responses never exceed the triggering request length.

## Control objects

SUBSCRIBE: optional `selection` and `cookie`. An absent selection means renew,
not create. Selection contains `pool` (validated name), `start`, and `live`.
Start has a `kind` of `new`, `last`, `since`, `ago`, or `sequence`. Kinds other than `new` require unsigned u64 `value` (message count, Unix nanoseconds, duration in nanoseconds, or sequence).
Cookie contains `expires_ms` (server monotonic time) and `mac` (base64url,
without padding, HMAC-SHA256). CHALLENGE contains `cookie`.

PROGRESS contains unsigned `start_seq`, `next_seq`, optional `end_seq`,
`lease_ms`, and boolean `terminal`. The start and
finite upper bound never change. Next sequence names records already attempted,
not merely the current pool newest sequence. SKIP contains inclusive unsigned
`first`, `last`, and `reason` (`oversized`, `retention`, or `pressure`). ERROR
contains stable `kind` and `message`. A `RetentionGap` error also contains unsigned `missing` and `next_seq`, with `0 < missing < next_seq`. Never include local paths or secrets.

## Subscription lifecycle

A fresh client socket and random ID send SUBSCRIBE with a selection. The server
issues a cookie before opening a pool or allocating per-client state. It signs
source IP/port, ID, expiry, and canonical typed selection with a random process
secret. Cookies last ten seconds. The client echoes the selection and cookie.
Only valid cookies permit pool access or tail admission. Disabled reads return
Permission only after this proof. Cookies prove reachability, never identity.

The server admits up to 64 UDP subscriptions independently of its HTTP listeners. Preparation occupies one slot and checks a
five-second deadline. Duplicate creation requests with identical selection
share preparation or receive existing progress; they never restart a cursor.
Conflicting selection returns Usage. Verified capacity failure returns Busy.

Start `new` selects after the opening newest sequence for a live subscription and selects the oldest retained sequence for a finite one. `last` chooses up to N retained records, with zero starting at the next unwritten sequence. `since` scans the opening retained range for the first qualifying timestamp. `ago` resolves to a timestamp using the server clock at opening. If no record qualifies, the reader starts after the opening upper bound. Timestamp selection sets the start once. Later records can carry earlier timestamps. `sequence` starts at the requested sequence, with retained-gap accounting. Sequence zero on the wire selects the oldest retained record. Empty pools begin at 1.

Finite streams fix the opening upper bound and live streams keep following. A core cursor performs reads and retention checks. Workers prepare subscriptions off the receive loop.

Opening PROGRESS precedes DATA in server send order, but arrivals may reorder.
The client accepts DATA before PROGRESS. Later progress describes server attempts
and never establishes which messages the client received. Only initial controls
retry (one-second spacing, five-second deadline). Writes/DATA never retry.

Renew every ten seconds using SUBSCRIBE without selection. Only an existing
matching endpoint/ID extends a thirty-second lease. The server returns progress
for a quiet pool and repeats terminal progress or a retained terminal error when the subscription has ended. Client silence for thirty
seconds ends with Io. Drop/CLOSE sends one best-effort stop; lost close expires.
No automatic reconnect or reuse of IDs across starts. Restart invalidates all
subscriptions. Pool deletion/replacement ends with NotFound; no stream may
silently follow a replacement with reused sequence numbers. Check native file
identity before sends and on idle renewal.

Completed finite streams retain terminal progress and the original pool identity
until close/expiry. Completion releases the pool mapping and reader worker.
A dropped terminal packet can therefore survive normal renewal without DATA
replay. No per-message acknowledgement or confirmation of complete delivery.

## Receive ordering and notices

- Deliver each valid DATA packet received for the active subscription immediately
  in arrival order, subject to the requested selection and filters.
- Deliver late messages and duplicates. Sequence numbers identify messages;
  they never act as a receive cutoff. Arrivals `10, 12, 11, 12` produce
  `10, 12, 11, 12` when all four messages match the filters.
- Do not buffer for reordering, suppress duplicates, retransmit DATA, or fetch
  missing messages through another transport.
- A sequence jump or advancing PROGRESS does not establish loss. Neither
  produces an inferred gap notice or prevents later DATA delivery.
- Report explicit server skips. A SKIP or PROGRESS record never makes a
  later-arriving DATA packet ineligible. Oversized messages produce SKIP;
  the server never truncates them. Filters never create skip notices.
- Keep subscription setup, renewal, expiry, and close behavior.
- A finite read ends on the first valid terminal PROGRESS and drains events
  it already accepted. DATA still in flight may go unread; completion gives
  no assurance of complete delivery. Add no grace period or repair exchange.

Explicit oversized/pressure skips produce structured `udp-skip` notices and cause a completed range fetch to exit 1. When the pool drops part of an open subscription's selected range, the server sends a terminal `RetentionGap` error and repeats it in response to renewals. If the chosen sequence has already expired at opening, the server rejects the subscription with the same error. CLI `fetch` exits 9. CLI `follow` reports the gap and opens a new subscription at `next_seq`.

A finite read with terminal progress and no observed server skip or error can still miss datagrams. A positional `fetch POOL SEQ` only succeeds if it receives that sequence. An unavailable peer eventually produces `Io`.

The public `Skip` event describes a server skip. The public and C `Unknown` reason remains reserved. A `retention` SKIP conveys a retention error with `missing = first` and `next_seq = last + 1`.

## Resource and shutdown rules

One bounded append worker keeps legacy storage behavior independent of control
and egress. Saturation drops whole packets. Each follower has one in-flight
packet and no unbounded queue. WouldBlock advances with pressure accounting.
Bound unverified challenge responses globally and keep no challenge table.
Follow workers yield between bounded batches; neither egress nor history
selection blocks reception. Capacity/queue limits do not replace Internet
congestion control; this version supports controlled networks only.

Server readiness follows all successful binds. Shutdown stops admission,
cancels followers, finishes any active append, joins workers, and releases
sockets. Saved HTTPS keys and revocation do not govern UDP.

## Shared follow selection vocabulary

Language clients use the [shared read selections](../../v2/SPEC.md#reads). Use `oldest` for all retained history. Clients encode it as sequence zero on the wire and require positive numbers for explicit sequence selections. Tag matching happens on the client after it receives a DATA packet.

## Test vectors

The UDP feed examples use the pool name `imu`. The serial examples use the
same body without the name. The CRC in the binary serial reading contains
a zero byte, which the COBS encoding keeps inside the frame. Hex strings
include the final delimiter where applicable.

| Vector | Bytes | Hex |
| --- | ---: | --- |
| Binary UDP feed | 21 | `696d75000015151515151515151515151515151515` |
| Binary serial reading | 23 | `011315151515151515151515151515151515bc7602e100` |
| JSON UDP feed | 97 | `696d75007b2264617461223a7b226279746573223a22465255564652555646525556465255564652555646513d3d227d2c226d657461223a7b227479706573223a7b222f646174612f6279746573223a2262797465732f626173653634227d7d7d` |
| JSON serial reading | 99 | `627b2264617461223a7b226279746573223a22465255564652555646525556465255564652555646513d3d227d2c226d657461223a7b227479706573223a7b222f646174612f6279746573223a2262797465732f626173653634227d7d7d5cf1281600` |
| Binary serial command for bytes de ad | 9 | `0107deadb2cd05f900` |
| JSON serial command | 98 | `617b22736571223a312c2274696d65223a22323032362d31312d33305431383a30303a30302e3030303030303030305a222c226d657461223a7b2274616773223a5b5d7d2c2264617461223a7b226f70223a2273616d706c65227d7d0a1766efa700` |
| UDP v2 DATA, subscription ID all zeros | 116 | `0050554450020700000000000000000000000000000000007b22736571223a312c2274696d65223a22323032362d31312d33305431383a30303a30302e3030303030303030305a222c226d657461223a7b2274616773223a5b5d7d2c2264617461223a7b226f70223a2273616d706c65227d7d0a` |
| UDP v1 ERROR, subscription ID all zeros | 116 | `0050554450010600000000000000000000000000000000007b226b696e64223a225573616765222c226d657373616765223a22546869732073657276657220737065616b73205544502076657273696f6e20322e205570677261646520796f757220506c61736d69746520636c69656e742e227d` |

The version 1 ERROR vector responds to a version 1 SUBSCRIBE with the same
subscription ID and a selection body of
`{"selection":{"pool":"imu","start":{"kind":"new"},"live":true}}`.
Pad the request to 256 bytes with ASCII spaces. A request shorter than the
error receives no reply.

At 1 kHz, 16-byte readings alone take 16,000 bytes per second. A 115,200-baud
UART using 8N1 carries 11,520 bytes per second. One reading per 23-byte frame
requires 230,000 baud at 1,000 frames per second. A 230,400-baud link has
almost no margin at that rate. Use 460,800 baud for this example, or put two
readings in each 39-byte frame at 230,400 baud. The first reading waits an
extra millisecond for the second. USB serial or a lower sample rate also works.

Packing samples inside one message also keeps more history. The message
envelope alone can exceed 100 bytes, so one message per sample at 1 kHz
can fill a 1 MiB pool in seconds.
