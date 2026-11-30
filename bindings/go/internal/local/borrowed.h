#ifndef PLASMITE_GO_BORROWED_H
#define PLASMITE_GO_BORROWED_H
/* Binding-private synchronous reader. Only views.go may supply proof offsets.
 * The input is an unexported immutable Go allocation validated once. C retains
 * no pointers. Every pointer-free slot refers to that same allocation. */
#define PLS_INTERNAL_ABI
#include "plasmite.h"
int pls_internal_pool_feed(pls_pool_t *, pls_feed_input_kind_t, const void *, size_t,
    const pls_feed_options_t *, const pls_message_t **, pls_error_t **);
bool pls_internal_views_share_storage(const pls_message_t *, const pls_message_t *);
typedef struct {
    uint32_t kind, reserved;
    int64_t integer;
    double real;
    size_t node, offset, len;
    const uint8_t *text;
} pls_go_value;
int pls_go_validate(const uint8_t *, size_t, size_t *, size_t *, pls_buf_t *, pls_error_t **);
int pls_go_select(const uint8_t *, size_t, const size_t *, size_t, size_t,
    const pls_selector_t *, pls_go_value *, size_t, pls_error_t **);
int pls_go_json(const uint8_t *, size_t, size_t, pls_buf_t *, pls_error_t **);

int pls_go_message_json(const uint8_t *, size_t, const size_t *, size_t, size_t, uint64_t, uint64_t, pls_buf_t *, pls_error_t **);

/* Return small C results by value. Go need not heap-allocate one escaping output
 * variable per pointer argument, and every result pointer owns native memory. */
typedef struct { int status; pls_error_t *error; size_t data,meta; pls_buf_t proof; } pls_go_validation_t;
static inline pls_go_validation_t pls_go_validate_result(const uint8_t *data,size_t len) {
    pls_go_validation_t result = {0};
    result.status = pls_go_validate(data,len,&result.data,&result.meta,&result.proof,&result.error);
    return result;
}
typedef struct { int status; pls_error_t *error; } pls_go_status_t;
static inline pls_go_status_t pls_go_select_result(const uint8_t *data,size_t len,const size_t *duplicates,size_t count,size_t root,const pls_selector_t *selector,pls_go_value *values,size_t capacity) {
    pls_go_status_t result = {0};
    result.status = pls_go_select(data,len,duplicates,count,root,selector,values,capacity,&result.error);
    return result;
}
typedef struct { int status; pls_error_t *error; pls_buf_t buffer; } pls_go_json_result_t;
static inline pls_go_json_result_t pls_go_json_result(const uint8_t *data,size_t len,size_t root) {
    pls_go_json_result_t result = {0};
    result.status = pls_go_json(data,len,root,&result.buffer,&result.error);
    return result;
}
static inline pls_go_json_result_t pls_go_message_result(const uint8_t *data,size_t len,const size_t *duplicates,size_t count,size_t root,uint64_t seq,uint64_t timestamp) {
    pls_go_json_result_t result = {0};
    result.status = pls_go_message_json(data,len,duplicates,count,root,seq,timestamp,&result.buffer,&result.error);
    return result;
}
static inline void pls_go_free_buffer(pls_buf_t buffer) { pls_buf_free(&buffer); }

typedef struct pls_go_decoder pls_go_decoder_t;
int pls_go_decoder_new(const pls_selector_t *,const uint8_t *,size_t,pls_go_decoder_t **,pls_error_t **);
void pls_go_decoder_free(pls_go_decoder_t *);
int pls_go_decode_fields(const uint8_t *,size_t,const size_t *,size_t,size_t,const pls_go_decoder_t *,pls_go_value *,size_t,pls_error_t **);
typedef struct { int status; pls_error_t *error; pls_go_decoder_t *decoder; } pls_go_decoder_result_t;
static inline pls_go_decoder_result_t pls_go_prepare_decoder(const pls_selector_t *selector,const uint8_t *objects,size_t count) {
    pls_go_decoder_result_t result={0};
    result.status=pls_go_decoder_new(selector,objects,count,&result.decoder,&result.error);
    return result;
}
const uint8_t *pls_go_text_body(const pls_message_t *owner, size_t *len);
typedef struct {
    const uint8_t *body;
    size_t len, data, meta;
    uint64_t seq, timestamp;
} pls_go_text_snapshot_t;
static inline pls_go_text_snapshot_t pls_go_text_snapshot(const pls_message_t *owner) {
    pls_go_text_snapshot_t result = {0};
    result.body = pls_go_text_body(owner, &result.len);
    result.seq = pls_message_seq(owner);
    result.timestamp = pls_message_time(owner);
    result.data = pls_message_data(owner).offset;
    pls_value_ref_t meta = {0};
    /* Every checked owner has a metadata object. */
    pls_value_get(pls_view_root(owner), (const uint8_t *)"meta", 4, &meta, NULL);
    result.meta = meta.offset;
    return result;
}
int32_t pls_go_text_view(const uint8_t *body, size_t len, uint64_t seq,
                         uint64_t time, const pls_message_t **out, pls_error_t **err);

int pls_go_decode_text_fields(const pls_message_t *, size_t, const pls_go_decoder_t *, pls_go_value *, size_t, pls_error_t **);
static inline pls_go_status_t pls_go_decode_text_result(const pls_message_t *owner, size_t root, const pls_go_decoder_t *decoder, pls_go_value *values, size_t capacity) {
    pls_go_status_t result = {0};
    result.status = pls_go_decode_text_fields(owner, root, decoder, values, capacity, &result.error);
    return result;
}
static inline pls_go_status_t pls_go_decode_result(const uint8_t *data,size_t len,const size_t *duplicates,size_t count,size_t root,const pls_go_decoder_t *decoder,pls_go_value *values,size_t capacity) {
    pls_go_status_t result={0};
    result.status=pls_go_decode_fields(data,len,duplicates,count,root,decoder,values,capacity,&result.error);
    return result;
}

/* Pinned input data borrows Go strings/immutable buffers for one call only.
 * Mutable bytes and hook JSON are private snapshots. No pointer escapes.
 * Kinds 11/12/13 carry packed native-endian i64/f64/u8-bool array snapshots
 * in text; these internal spans never become a second persisted encoding. */
typedef struct { const uint8_t *data; size_t len; } pls_go_input_span_t;
int pls_internal_pool_feed_many_json_messages(pls_pool_t *, const pls_text_t *, size_t,
    const pls_feed_options_t *, pls_receipt_t *, pls_error_t **);
typedef struct {
    size_t parent;
    uint32_t kind, flags;
    int64_t integer;
    double real;
    pls_go_input_span_t key, text;
} pls_go_input_node_t;

int pls_go_append_nodes(pls_pool_t *,const pls_go_input_node_t *,size_t,const pls_go_input_span_t *,size_t,uint32_t,const pls_message_view_t **,pls_error_t **);
typedef struct {
    int status;
    pls_error_t *error;
    const pls_message_view_t *owner;
    const uint8_t *bytes;
    size_t len,data,meta;
    uint64_t seq,timestamp;
} pls_go_input_result_t;
static inline pls_go_input_result_t pls_go_append_input(pls_pool_t *pool,const pls_go_input_node_t *nodes,size_t count,const pls_go_input_span_t *tags,size_t tag_count,uint32_t durability) {
    pls_go_input_result_t result={0};
    result.status=pls_go_append_nodes(pool,nodes,count,tags,tag_count,durability,&result.owner,&result.error);
    if (result.status || pls_internal_view_is_text(result.owner)) return result;
    result.bytes=pls_message_raw(result.owner,&result.len);
    result.seq=pls_message_seq(result.owner);result.timestamp=pls_message_time(result.owner);
    result.data=pls_message_data(result.owner).offset;
    pls_value_ref_t meta={0};
    result.status=pls_value_get(pls_view_root(result.owner),(const uint8_t *)"meta",4,&meta,&result.error);
    if (result.status) { pls_message_release(result.owner);result.owner=NULL;return result; }
    result.meta=meta.offset;
    return result;
}


/* Return-by-value adapters keep pointer-free output temporaries off Go's heap. */
typedef struct { int status; pls_error_t *error; const pls_message_t *owner; bool text; } pls_go_view_next_t;
static inline pls_go_view_next_t pls_go_next_view(pls_reader_t *stream,uint64_t wait) {
    pls_go_view_next_t result={0};
    result.status=pls_reader_next(stream,wait,&result.owner,&result.error);
    if (result.status == PLS_READ_MESSAGE) result.text=pls_internal_view_is_text(result.owner);
    return result;
}
int pls_go_append_sealed(pls_pool_t *,const uint8_t *,size_t,uint32_t,uint64_t *,uint64_t *,pls_error_t **);
int pls_go_append_checked_view(pls_pool_t *,const uint8_t *,size_t,size_t,uint32_t,uint64_t *,uint64_t *,pls_error_t **);
typedef struct { int status; pls_error_t *error; uint64_t seq,timestamp; } pls_go_sealed_result_t;
static inline pls_go_sealed_result_t pls_go_forward_view(pls_pool_t *pool,const uint8_t *data,size_t len,uint32_t durability) {
    pls_go_sealed_result_t result={0};
    result.status=pls_go_append_sealed(pool,data,len,durability,&result.seq,&result.timestamp,&result.error);
    return result;
}
static inline pls_go_sealed_result_t pls_go_forward_checked_view(pls_pool_t *pool,const uint8_t *data,size_t len,size_t meta,uint32_t durability) {
    pls_go_sealed_result_t result={0};
    result.status=pls_go_append_checked_view(pool,data,len,meta,durability,&result.seq,&result.timestamp,&result.error);
    return result;
}

#endif
