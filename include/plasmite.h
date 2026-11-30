/*
Plasmite C ABI, major version 2.

Plasmite stores JSON messages in pools: bounded ring buffers on disk that many
processes can write and read at once. Feed writes a message, follow waits for
new ones, and fetch reads what the pool holds and stops. A pool reference is a
name in the client's directory, a file path, or an https:// URL on a server
saved with `plasmite access connect`. The Go, Python and Node bindings wrap
this library; spec/v2/SPEC.md in the Plasmite repository holds the contract.

Return values:
  - Functions that return int return 0 on success and -1 on failure. On
    failure they store a new pls_error_t in *out_err. Pass NULL for out_err
    to get the -1 without details.
  - Next calls (pls_reader_next, pls_udp_follow_next_view)
    return PLS_READ_MESSAGE for an item, PLS_READ_TIMEOUT when timeout_ms
    passes, PLS_READ_COMPLETE when a finite read ends, PLS_READ_CANCELLED
    after a cancel, and PLS_READ_ERROR on failure. A timeout leaves the reader
    open. Pass zero to poll once or PLS_WAIT_FOREVER to wait without a limit.
  - A PLS_ERROR_RETENTION_GAP error means the pool overwrote messages before
    the reader reached them. `missing` holds the first missed sequence and
    `next_seq` the oldest sequence still retained. Reopen at next_seq to
    accept the loss.

Handles and their release calls. Every release call accepts NULL; never use a
handle after releasing it.
  pls_client_t        pls_client_new                   pls_client_free
  pls_pool_t          pls_pool_open, pls_pool_create  pls_pool_free
  pls_reader_t        pls_pool_follow, pls_pool_fetch pls_reader_free
  pls_udp_client_t    pls_udp_client_new               pls_udp_client_free
  pls_udp_pool_t      pls_udp_client_open_pool         pls_udp_pool_free
  pls_udp_follow_t    pls_udp_pool_follow/fetch        pls_udp_follow_free
  pls_message_t       pls_pool_feed and reader items   pls_message_release
  pls_view_cursor_t   pls_value_iter                   pls_cursor_free
  pls_selector_t      pls_selector_new                 pls_selector_free
  pls_builder_t       pls_builder_new                  pls_builder_free
  pls_error_t         any failing call                  pls_error_free

Buffers and outputs:
  - Initialize output structs to zero. Free a successful pls_buf_t with
    pls_buf_free and a UDP event with pls_udp_event_free.
  - A stored message owns its encoded payload. Its borrowed spans stay valid
    until the last owner releases it, including after reader and pool closure.
  - pls_pool_info and pls_pool_list return typed snapshots of pool details.
  - Strings inside pls_error_t belong to the error and go away with
    pls_error_free. Free any previous error before reusing its output slot.

Example: print every retained message from a saved sequence onward.

    pls_client_t *client = NULL;
    pls_pool_t *pool = NULL;
    pls_reader_t *stream = NULL;
    pls_error_t *err = NULL;
    pls_open_options_t open = { sizeof open, 1, NULL };
    pls_read_options_t from = { sizeof from, PLS_READ_SEQUENCE, checkpoint, NULL, 0 };

    if (pls_client_new("./data", &client, &err) == 0 &&
        pls_pool_open(client, "sensors", &open, &pool, &err) == 0 &&
        pls_pool_fetch(pool, &from, &stream, &err) == 0) {
        for (;;) {
            const pls_message_t *message = NULL;
            pls_read_status_t status = pls_reader_next(stream, 1000, &message, &err);
            if (status == PLS_READ_MESSAGE) {
                printf("message %llu\n", (unsigned long long)pls_message_seq(message));
                pls_message_release(message);
            } else if (status != PLS_READ_TIMEOUT) {
                break;
            }
        }
    }
    if (err && err->kind == PLS_ERROR_RETENTION_GAP)
        fprintf(stderr, "lost from %llu; reopen at %llu\n",
                (unsigned long long)err->missing, (unsigned long long)err->next_seq);
    else if (err)
        fprintf(stderr, "plasmite: %s\n", err->message);
    pls_error_free(err);
    pls_reader_free(stream);
    pls_pool_free(pool);
    pls_client_free(client);

Use pls_pool_follow instead of pls_pool_fetch to keep waiting for new
messages.

Threads:
  - Serialize all calls on each client, pool or stream handle, including
    reads and free. Separate handles may run concurrently.
  - A local stream cancel may overlap a read; wait for the read to return
    before freeing the stream.
  - UDP pool send and read calls may overlap while the handle stays alive;
    wait for all of them before freeing it. A UDP follow cancel may run during
    next; cancel and wait for active calls before close.

Caller obligations: every non-NULL pointer and pointer/length pair must refer
to valid, suitably aligned storage for the whole call. Handles and errors must
come from this library and go to their release call exactly once. Using a
handle after release, releasing it twice, passing an arbitrary non-NULL
address or overstating a buffer or tag length is undefined behavior; Plasmite
cannot turn it into an error.

ABI stability: within a major version this header only grows. Struct members
keep their order, enum values keep their numbers, and new functions and
fields go at the end. A breaking change takes a new major version, and each
major version has its own library file name.

Linking:
  - Dynamic: libplasmite.2.dylib, libplasmite.so.2 or plasmite2.dll.
  - Static: libplasmite.a, plus the system libraries -lpthread -ldl -lm.
  - pkg-config: `pkg-config --cflags --libs plasmite` works after a Homebrew
    or release SDK install.
*/

#ifndef PLASMITE_H
#define PLASMITE_H

#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

#define PLS_ABI_MAJOR 2

#ifdef __cplusplus
extern "C" {
#endif

#ifdef PLS_INTERNAL_ABI
#define pls_lite3_frame_free pls_internal_lite3_frame_free
#define pls_lite3_stream_cancel pls_internal_lite3_stream_cancel
#define pls_lite3_stream_free pls_internal_lite3_stream_free
#define pls_lite3_stream_next_wait pls_internal_lite3_stream_next_wait
#define pls_pool_feed_builder_view pls_internal_pool_feed_builder_view
#define pls_pool_feed_json pls_internal_pool_feed_json
#define pls_pool_feed_json_receipt pls_internal_pool_feed_json_receipt
#define pls_pool_feed_json_view pls_internal_pool_feed_json_view
#define pls_pool_feed_lite3 pls_internal_pool_feed_lite3
#define pls_pool_feed_lite3_receipt pls_internal_pool_feed_lite3_receipt
#define pls_pool_feed_view pls_internal_pool_feed_view
#define pls_pool_fetch_lite3 pls_internal_pool_fetch_lite3
#define pls_pool_follow_lite3 pls_internal_pool_follow_lite3
#define pls_stream_next_wait pls_internal_stream_next_wait
#define pls_udp_event_message pls_internal_udp_event_message
#define pls_udp_follow_next pls_internal_udp_follow_next
#define pls_udp_pool_feed_json pls_internal_udp_pool_feed_json
#define pls_udp_pool_feed_lite3 pls_internal_udp_pool_feed_lite3
#define pls_udp_pool_read pls_internal_udp_pool_read
#define pls_view_stream_next pls_internal_view_stream_next
#endif

uint32_t pls_abi_major(void);

typedef struct pls_client pls_client_t;
typedef struct pls_pool pls_pool_t;
typedef struct pls_reader pls_reader_t;
#ifdef PLS_INTERNAL_ABI
typedef struct pls_lite3_stream pls_lite3_stream_t;
#endif
typedef struct pls_udp_client pls_udp_client_t;
typedef struct pls_udp_pool pls_udp_pool_t;
typedef struct pls_udp_follow pls_udp_follow_t;

typedef enum pls_error_kind {
    PLS_ERROR_INTERNAL = 1,
    PLS_ERROR_USAGE = 2,
    PLS_ERROR_NOT_FOUND = 3,
    PLS_ERROR_ALREADY_EXISTS = 4,
    PLS_ERROR_BUSY = 5,
    PLS_ERROR_PERMISSION = 6,
    PLS_ERROR_CORRUPT = 7,
    PLS_ERROR_IO = 8,
    PLS_ERROR_RETENTION_GAP = 9
} pls_error_kind_t;

typedef struct pls_buf {
    uint8_t *data;
    size_t len;
} pls_buf_t;

typedef enum pls_udp_event_kind {
    PLS_UDP_EVENT_FRAME = 1,
    PLS_UDP_EVENT_SKIP = 2,
    PLS_UDP_EVENT_PROGRESS = 3
} pls_udp_event_kind_t;

typedef enum pls_udp_skip_reason {
    PLS_UDP_SKIP_UNKNOWN = 0, /* Reserved ABI value; invalid in wire SKIP packets. */
    PLS_UDP_SKIP_OVERSIZED = 1,
    PLS_UDP_SKIP_RETENTION = 2,
    PLS_UDP_SKIP_PRESSURE = 3
} pls_udp_skip_reason_t;

/* Initialize to zero. Free every event with pls_udp_event_free after reading it. */
typedef struct pls_udp_event {
    uint32_t kind;
    uint32_t reason;
    uint64_t seq;
    uint64_t time;
    uint64_t first;
    uint64_t last;
    uint64_t start_seq;
    uint64_t next_seq;
    uint64_t end_seq;
    uint8_t has_end;
    uint8_t terminal;
    uint8_t reserved;
    pls_buf_t payload;
} pls_udp_event_t;

#ifdef PLS_INTERNAL_ABI
/* A caller-owned receipt from a successful feed. Time counts Unix nanoseconds.
 * A failed call leaves the output untouched. */
typedef struct pls_feed_receipt {
    uint64_t seq;
    uint64_t time;
} pls_feed_receipt_t;

typedef struct pls_lite3_frame {
    uint64_t seq;
    uint64_t time;
    uint32_t flags;
    pls_buf_t payload;
} pls_lite3_frame_t;
#endif

typedef struct pls_error {
    int32_t kind;
    char *message;
    char *path;
    uint64_t seq;
    uint64_t offset;
    uint8_t has_seq;
    uint8_t has_offset;
    uint64_t missing;  /* For a retention gap. Zero otherwise. */
    uint64_t next_seq; /* Oldest retained at gap detection. Zero otherwise. */
} pls_error_t;

typedef struct { const uint8_t *data; size_t len; } pls_text_t;

/* Read and feed options (pls_read_options_t, pls_feed_options_t): pass NULL
 * for defaults, or set struct_size to sizeof the struct. Tag arrays and their
 * strings must stay valid for the call; a stream keeps its own copy.
 * start_value means: SEQUENCE, the first sequence to read; TIME, Unix
 * nanoseconds; AGO, nanoseconds before now; LAST, a message count. DEFAULT
 * starts a follow at the next new message and a fetch at the oldest. */
typedef enum pls_read_start_kind {
    PLS_READ_DEFAULT = 0,
    PLS_READ_OLDEST = 1,
    PLS_READ_SEQUENCE = 2,
    PLS_READ_TIME = 3,
    PLS_READ_AGO = 4,
    PLS_READ_LAST = 5
} pls_read_start_kind_t;

typedef struct pls_read_options {
    uint32_t struct_size;
    uint32_t start_kind;
    uint64_t start_value; /* Time and duration are in nanoseconds. */
    const pls_text_t *tags;
    size_t tags_len;
} pls_read_options_t;

typedef struct pls_feed_options {
    uint32_t struct_size;
    uint32_t durability; /* 0=fast, 1=flush */
    const pls_text_t *tags;
    size_t tags_len;
} pls_feed_options_t;

/* Bounds are inclusive. Both sequences are zero when no messages remain.
 * Text is UTF-8 with a length in bytes. An absent description or example has
 * a NULL pointer and zero length. An example, when present, is a JSON object.
 * The size and layout of these output structs are fixed for ABI major 2. */
typedef struct pls_pool_info {
    pls_buf_t path;
    uint64_t file_size;
    uint64_t oldest_seq;
    uint64_t newest_seq;
    pls_buf_t about;
    pls_buf_t example_json;
} pls_pool_info_t;

typedef struct pls_pool_list {
    const pls_pool_info_t *entries;
    size_t len;
} pls_pool_list_t;

/* Initialize output structs to zero and free each successful result with its
 * matching free call before reusing it. Treat the views as read-only and free
 * them only through the owning info result or list. Retained
 * bounds can go stale immediately after inspection. */
int pls_pool_info(pls_pool_t *, pls_pool_info_t *, pls_error_t **);
void pls_pool_info_free(pls_pool_info_t *);
int pls_pool_list(pls_client_t *, pls_pool_list_t *, pls_error_t **);
void pls_pool_list_free(pls_pool_list_t *);

#ifdef PLS_INTERNAL_ABI
int pls_internal_pool_info_json(pls_pool_t *, pls_buf_t *, pls_error_t **);
int pls_internal_pool_list_json(pls_client_t *, pls_buf_t *, pls_error_t **);
#endif
/* Description JSON is an object with optional about and example fields. Set
 * replaces both fields. See the pool size and ownership rules for create. */
int pls_pool_create_described(pls_client_t *, const char *, uint64_t,
                              const uint8_t *, size_t, pls_pool_t **, pls_error_t **);
int pls_pool_set_description(pls_pool_t *, const uint8_t *, size_t, pls_error_t **);
int pls_pool_delete(pls_client_t *, const char *, pls_error_t **);

#ifdef PLS_INTERNAL_ABI
int pls_pool_feed_json(pls_pool_t *, const uint8_t *, size_t,
    const pls_feed_options_t *, pls_buf_t *, pls_error_t **);
int pls_pool_feed_lite3(pls_pool_t *, const uint8_t *, size_t,
    const pls_feed_options_t *, pls_buf_t *, pls_error_t **);
int pls_pool_feed_json_receipt(pls_pool_t *, const uint8_t *, size_t,
    const pls_feed_options_t *, pls_feed_receipt_t *, pls_error_t **);
int pls_pool_feed_lite3_receipt(pls_pool_t *, const uint8_t *, size_t,
    const pls_feed_options_t *, pls_feed_receipt_t *, pls_error_t **);
#endif
int pls_pool_fetch(pls_pool_t *, const pls_read_options_t *, pls_reader_t **, pls_error_t **);
#ifdef PLS_INTERNAL_ABI
int pls_pool_fetch_lite3(pls_pool_t *, const pls_read_options_t *, pls_lite3_stream_t **, pls_error_t **);
#endif
/* Pass NULL to open an existing pool without a source label. Set struct_size
 * to sizeof the struct. Set create to 1 to create a missing pool with defaults.
 * source is an optional UTF-8 label for new messages. The pool copies it. */
typedef struct pls_open_options {
    uint32_t struct_size;
    uint32_t create;
    const char *source;
} pls_open_options_t;
int pls_pool_open(pls_client_t *, const char *, const pls_open_options_t *,
    pls_pool_t **, pls_error_t **);
int pls_pool_follow(pls_pool_t *, const pls_read_options_t *, pls_reader_t **, pls_error_t **);
#ifdef PLS_INTERNAL_ABI
int pls_pool_follow_lite3(pls_pool_t *, const pls_read_options_t *, pls_lite3_stream_t **, pls_error_t **);
#endif

/* A NULL pool_dir uses the default directory, ~/.plasmite/pools. */
int pls_client_new(const char *pool_dir, pls_client_t **out_client, pls_error_t **out_err);
void pls_client_free(pls_client_t *client);

/* pool_ref names resolve in the client's directory. Native path separators
 * select a file path; use ./bare.plasmite (or .\bare.plasmite on Windows)
 * for an explicit bare file. Windows drive-relative forms are unsupported. */
int pls_pool_create(pls_client_t *client, const char *pool_ref, uint64_t size_bytes, pls_pool_t **out_pool, pls_error_t **out_err);
void pls_pool_free(pls_pool_t *pool);

void pls_reader_free(pls_reader_t *stream);
#ifdef PLS_INTERNAL_ABI
void pls_lite3_stream_free(pls_lite3_stream_t *stream);
#endif

void pls_buf_free(pls_buf_t *buf);
#ifdef PLS_INTERNAL_ABI
void pls_lite3_frame_free(pls_lite3_frame_t *frame);
#endif
void pls_error_free(pls_error_t *err);

/*
 * UDP uses one explicit endpoint and a separate client/pool/follow handle.
 * `pool_name` must be a named pool. Send calls report local validation and OS
 * send errors only; success does not confirm that the server stored a message.
 * Follow delivers matching DATA in arrival order, including late messages and
 * duplicates. Only explicit server skips produce gap events. Progress describes
 * server attempts and never suppresses a later-arriving DATA packet.
 * Finite follows end on terminal progress after draining accepted events;
 * DATA still in flight may go unread. Completion does not confirm full delivery.
 */
int pls_udp_client_new(
    const char *endpoint,
    pls_udp_client_t **out_client,
    pls_error_t **out_err);
void pls_udp_client_free(pls_udp_client_t *client);
int pls_udp_client_open_pool(
    pls_udp_client_t *client,
    const char *pool_name,
    pls_udp_pool_t **out_pool,
    pls_error_t **out_err);
void pls_udp_pool_free(pls_udp_pool_t *pool);
#ifdef PLS_INTERNAL_ABI
/* UDP feed confirms local socket admission. It has no storage receipt. */
int pls_udp_pool_feed_json(pls_udp_pool_t *, const uint8_t *, size_t,
    const pls_feed_options_t *, pls_error_t **);
/* Pass live=1 for follow or zero for fetch. Pass views=1 to receive owned
 * views through pls_udp_follow_next_view. The same cancel/close rules apply. */
int pls_udp_pool_read(pls_udp_pool_t *, const pls_read_options_t *, uint32_t live,
    uint32_t views, pls_udp_follow_t **, pls_error_t **);
int pls_udp_pool_feed_lite3(
    pls_udp_pool_t *pool,
    const uint8_t *payload,
    size_t payload_len,
    const pls_feed_options_t *options,
    pls_error_t **out_err);
/*
 * pls_udp_follow_next returns 1 for an event, 0 when `timeout_ms` expires,
 * 2 when a finite follow ends, 3 after a concurrent cancel, and -1 on error.
 * Use one reader per follow handle. Cancel may run during next; a wait checks
 * cancellation within 50 ms. Before close, cancel and wait for every active
 * call to return. Close releases the subscription and frees the handle.
 * Zero polls once. UINT64_MAX waits without a time limit.
 */
int pls_udp_follow_next(
    pls_udp_follow_t *follow,
    uint64_t timeout_ms,
    pls_udp_event_t *out_event,
    pls_error_t **out_err);
#endif
void pls_udp_follow_cancel(pls_udp_follow_t *follow);
void pls_udp_follow_free(pls_udp_follow_t *follow);
void pls_udp_event_free(pls_udp_event_t *event);
#ifdef PLS_INTERNAL_ABI
int pls_udp_event_message(
    const pls_udp_event_t *event,
    pls_buf_t *out_message,
    pls_error_t **out_err);
#endif

/*
 * Reader waits: 1=message, 0=wait expired, 2=reader finished, 3=cancelled,
 * -1=error. A timeout leaves the reader open. Zero polls once; UINT64_MAX
 * waits without a time limit. A read failure remains visible on later calls.
 * The wait cannot interrupt a file operation already waiting on an OS lock.
 * Cancel may overlap a read and is permanent. Wait for the read before free.
 * Output buffers belong to the caller only on status 1.
 */
#ifdef PLS_INTERNAL_ABI
int pls_stream_next_wait(pls_reader_t *stream, uint64_t timeout_ms,
                          pls_buf_t *out_message, pls_error_t **out_err);
int pls_lite3_stream_next_wait(pls_lite3_stream_t *stream, uint64_t timeout_ms,
                               pls_lite3_frame_t *out_frame, pls_error_t **out_err);
#endif
void pls_reader_cancel(pls_reader_t *stream);
#ifdef PLS_INTERNAL_ABI
void pls_lite3_stream_cancel(pls_lite3_stream_t *stream);
#endif

/* Coarse selection from data. Paths are JSON Pointers: /metrics/power,
 * /samples/0/name, or empty for data itself. ~0 means ~ and ~1 means /.
 * Missing members or traversal through a scalar produce MISSING. Array indices
 * use decimal digits without leading zeroes. OBJECT/ARRAY return their member
 * count in integer; other unused fields stay zero. STRING/BYTES refer to offset
 * and len inside out_bytes, which owns copies of only requested values.
 *
 * Supply count caller-owned slots and a zero-initialized out_bytes. Free the
 * bytes with pls_buf_free; slots contain no pointers and need no native free.
 * Keep payload/paths immutable for the call. Selection validates the frame once
 * per call, accepts unaligned payload bytes, and leaves outputs untouched on
 * error. Returned bytes survive source mutation, pool/stream close and overwrite.
 */
typedef enum pls_field_kind {
    PLS_FIELD_MISSING = 0, PLS_FIELD_NULL = 1, PLS_FIELD_BOOL = 2,
    PLS_FIELD_I64 = 3, PLS_FIELD_F64 = 4, PLS_FIELD_STRING = 5,
    PLS_FIELD_BYTES = 6, PLS_FIELD_OBJECT = 7, PLS_FIELD_ARRAY = 8
} pls_field_kind_t;
typedef struct pls_field_value {
    uint32_t kind;
    uint32_t reserved;
    int64_t integer;
    double real;
    size_t offset;
    size_t len;
} pls_field_value_t;
int pls_lite3_select(const uint8_t *payload, size_t len,
    const char *const *paths, size_t count, pls_field_value_t *out_values,
    pls_buf_t *out_bytes, pls_error_t **out_err);
/* Additive immutable snapshot API. Owners retain four-byte-aligned private
 * bytes independently of pool/stream lifetime. Retain/release and immutable
 * reads may run concurrently on independently held references. Keep an owner
 * alive through every borrowed access; never alter or forge a value_ref.
 * from_lite3 copies caller bytes. View readers return owned snapshots.
 * Value references and borrowed key/string/byte spans need no individual free.
 * Mutation requires copying. A zero owner represents an absent value.
 */
typedef struct pls_message_view pls_message_view_t;
typedef pls_message_view_t pls_message_t;
typedef enum pls_feed_input_kind {
    PLS_FEED_JSON = 1,
    PLS_FEED_LITE3 = 2,
    PLS_FEED_MESSAGE = 3,
    PLS_FEED_BUILDER = 4
} pls_feed_input_kind_t;
/* JSON input is an object. Lite3 input is a stored envelope. Message input is
 * a direct pls_message_t pointer with length zero. A builder input is a direct
 * pls_builder_t pointer with length zero. Leave tags unset when
 * forwarding. The returned message owns its bytes and survives closing the pool.
 * Release it with pls_message_release. */
int pls_pool_feed(pls_pool_t *, pls_feed_input_kind_t kind, const void *input, size_t len,
    const pls_feed_options_t *, const pls_message_t **, pls_error_t **);
/* UDP feed reports socket admission and returns no committed message. */
int pls_udp_pool_feed(pls_udp_pool_t *, pls_feed_input_kind_t kind, const void *input, size_t len,
    const pls_feed_options_t *, pls_error_t **);
int pls_udp_pool_follow(pls_udp_pool_t *, const pls_read_options_t *, pls_udp_follow_t **, pls_error_t **);
int pls_udp_pool_fetch(pls_udp_pool_t *, const pls_read_options_t *, pls_udp_follow_t **, pls_error_t **);

typedef enum pls_read_status {
    PLS_READ_ERROR = -1,
    PLS_READ_TIMEOUT = 0,
    PLS_READ_MESSAGE = 1,
    PLS_READ_COMPLETE = 2,
    PLS_READ_CANCELLED = 3
} pls_read_status_t;
#define PLS_WAIT_FOREVER UINT64_MAX

/* Wait for one owned message. A timeout leaves the reader open. */
pls_read_status_t pls_reader_next(pls_reader_t *, uint64_t timeout_ms,
    const pls_message_t **, pls_error_t **);
/* Borrow the sender's UTF-8 bytes while the owner lives. NULL means absent. */
const uint8_t *pls_message_sender(const pls_message_t *, size_t *len);
/* Borrow the declared source's UTF-8 bytes while the owner lives. NULL means absent. */
const uint8_t *pls_message_source(const pls_message_t *, size_t *len);
typedef struct pls_value_ref {
    const pls_message_view_t *owner;
    size_t offset;
} pls_value_ref_t;
/* Borrow the tags array and data while the message owner lives. */
pls_value_ref_t pls_message_tags(const pls_message_t *);
typedef struct pls_view_value {
    uint32_t kind; /* pls_field_kind_t; zero means absent */
    int64_t integer;
    double real;
    const uint8_t *bytes;
    size_t len; /* bytes for strings/bytes, unique count for containers */
} pls_view_value_t;
typedef struct pls_view_entry {
    const uint8_t *key; /* NULL for array entries */
    size_t key_len;
    pls_value_ref_t value;
} pls_view_entry_t;
int pls_view_from_lite3(const uint8_t *bytes, size_t len, uint64_t seq,
    uint64_t timestamp_ns, const pls_message_view_t **out, pls_error_t **err);
#ifdef PLS_INTERNAL_ABI
/* New view API: exact integer tokens must fit i64; rejects before publication. */
int pls_pool_feed_json_view(pls_pool_t *pool, const uint8_t *json, size_t len,
    const pls_feed_options_t *options, const pls_message_view_t **out, pls_error_t **err);
int pls_pool_feed_view(pls_pool_t *pool, const pls_message_view_t *source,
    const pls_feed_options_t *options, const pls_message_view_t **out, pls_error_t **err);
#endif
void pls_message_retain(const pls_message_view_t *view);
void pls_message_release(const pls_message_view_t *view);
pls_value_ref_t pls_view_root(const pls_message_view_t *view);
pls_value_ref_t pls_message_data(const pls_message_view_t *view);
#ifdef PLS_INTERNAL_ABI
const uint8_t *pls_message_raw(const pls_message_view_t *view, size_t *len);
#endif
/* Borrow the Lite3 encoding until the message is released. A plaintext
 * message converts on first use and returns an error if it can't.
 * On error, out and len stay unchanged. */
int pls_message_to_binary(const pls_message_t *, const uint8_t **out, size_t *len,
    pls_error_t **);
#ifdef PLS_INTERNAL_ABI
bool pls_internal_view_is_text(const pls_message_view_t *view);
bool pls_internal_pool_is_text(pls_pool_t *pool);
#endif
/* Conservative whole-owner property: finite numbers, exact binary64 integers,
 * and no native bytes. False for NULL or an owner whose builder did not track it. */
bool pls_view_json_native_safe(const pls_message_view_t *view);
uint64_t pls_message_seq(const pls_message_view_t *view);
uint64_t pls_message_time(const pls_message_view_t *view);
/* Reserved payload storage capacity, excluding owner/index metadata. Shared
 * children/forwarded owners retain the same storage; NULL returns zero. */
size_t pls_view_retained_bytes(const pls_message_view_t *view);
int pls_value_get(pls_value_ref_t value, const uint8_t *key, size_t len,
    pls_value_ref_t *out, pls_error_t **err);
int pls_value_index(pls_value_ref_t value, uint32_t index,
    pls_value_ref_t *out, pls_error_t **err);
int pls_value_read(pls_value_ref_t value, pls_view_value_t *out, pls_error_t **err);
/* For a valid container, out_count receives the required capacity. A smaller
 * buffer returns Usage without filling slots. Keys use unique canonical
 * last-entry values. */
int pls_value_entries(pls_value_ref_t value, pls_view_entry_t *slots,
    size_t capacity, size_t *out_count, pls_error_t **err);
/* Sequential cursor retains one owner and bounded state. Serialize calls on
 * each cursor. next fills at most capacity slots; zero written means end when
 * capacity > 0. No collection-sized entry array or full scan per chunk. */
typedef struct PlsmViewCursor pls_view_cursor_t;
int pls_value_iter(pls_value_ref_t value, pls_view_cursor_t **out, pls_error_t **err);
int pls_cursor_next(pls_view_cursor_t *cursor, pls_view_entry_t *slots,
    size_t capacity, size_t *written, pls_error_t **err);
void pls_cursor_free(pls_view_cursor_t *cursor);
/* Compile JSON Pointers once; reuse without parsing paths or validating the
 * immutable message again. Selection returns borrowed refs, no string copies.
 * Keep selector immutable and alive during calls; free it independently. */
typedef struct PlsmSelector pls_selector_t;
int pls_selector_new(const char *const *paths, size_t count,
    pls_selector_t **out, pls_error_t **err);
void pls_selector_free(pls_selector_t *selector);
int pls_view_select(const pls_message_view_t *view,
    const pls_selector_t *selector, pls_value_ref_t *slots,
    size_t capacity, pls_error_t **err);
int pls_value_to_json(pls_value_ref_t value, pls_buf_t *out, pls_error_t **err);
/* Native-copy helper preserves view key order; normal JSON output stays canonical. */
int pls_value_to_json_stored(pls_value_ref_t value, pls_buf_t *out, pls_error_t **err);
/* Complete seq/time/meta/data envelope, with no intermediate native object tree. */
int pls_message_to_json(const pls_message_view_t *view, pls_buf_t *out, pls_error_t **err);

/* Native input walkers. All calls on a builder require caller serialization.
 * Text spans borrow input for the call only; embedded NUL is valid in values
 * and tags, but object keys reject it. NULL key means an array element; a
 * non-NULL empty span names the empty object key. Kinds match pls_view_value_t.
 * Nodes are opaque handles, not byte offsets; pass them back unchanged and
 * use only nodes returned by this builder. Container puts return a child node.
 * pls_pool_feed with PLS_FEED_BUILDER consumes the contents after validating the
 * arguments. Free the handle once afterward. A build error stops publication.
 * A flush error can follow publication, as for other appends. */
typedef struct pls_builder pls_builder_t;
#ifdef PLS_INTERNAL_ABI
/* View reads: pls_view_stream_next reads immutable message views from a
 * pls_reader_t opened by pls_pool_follow or pls_pool_fetch, as an
 * alternative to pls_stream_next_wait. The caller owns each returned view.
 * Use pls_reader_cancel and pls_reader_free. Serialize reads. Cancel may run
 * concurrently.
 * next waits for the first matching item. Local reads then acquire available
 * companions without waiting. Each HTTPS call returns at most one item.
 * max_count/max_bytes must be positive; bytes bound encoded payload snapshots.
 * An oversized first record errors without consuming it. Each returned owner
 * requires pls_message_release, including any prefix returned before an error.
 * Zero polls once; UINT64_MAX waits without a time limit.
 * Status: 0=wait expired, 1=items, 2=finished, 3=cancelled, -1=error.
 * out has max_count slots; count always reports initialized owners. */
int pls_view_stream_next(pls_reader_t *stream, uint64_t timeout_ms,
    size_t max_count, size_t max_bytes, const pls_message_view_t **out,
    size_t *count, pls_error_t **err);
#endif

/* UDP views reuse cancel/close and 1/event, 0/timeout, 2/end, 3/cancelled
 * statuses. Use next_view with view readers. Initialize event to zero
 * and free it normally; payload stays empty. DATA returns an independent owner
 * (release with pls_message_release); controls return NULL. Other statuses leave
 * outputs untouched. Close only after active calls return. */
pls_read_status_t pls_udp_follow_next_view(pls_udp_follow_t *follow, uint64_t timeout_ms,
    pls_udp_event_t *out_event, const pls_message_view_t **out_owner,
    pls_error_t **err);

int pls_builder_new(const pls_text_t *tags, size_t count,
    pls_builder_t **out, size_t *data_node, pls_error_t **err);
int pls_builder_put(pls_builder_t *builder, size_t parent,
    const uint8_t *key, size_t key_len, const pls_view_value_t *value,
    size_t *child_node, pls_error_t **err);
#ifdef PLS_INTERNAL_ABI
int pls_pool_feed_builder_view(pls_pool_t *pool, pls_builder_t *builder,
    const pls_feed_options_t *options, const pls_message_view_t **out, pls_error_t **err);
#endif
/* Copy a checked subtree while the source owner remains alive. SIZE_MAX parent
 * fills an empty data object from a source object and requires NULL key/zero
 * length. It preserves the data_node returned by builder_new; other parents use
 * the ordinary object-key/array-item rule. No host scalar conversion occurs. */
int pls_builder_copy_value(pls_builder_t *builder, size_t parent,
    const uint8_t *key, size_t key_len, pls_value_ref_t source, pls_error_t **err);
void pls_builder_free(pls_builder_t *builder);

#ifdef __cplusplus
} // extern "C"
#endif

#endif // PLASMITE_H
