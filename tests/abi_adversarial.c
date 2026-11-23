#define PLS_INTERNAL_ABI
#include "plasmite.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

static int failures = 0;

#define CHECK(condition, label)                                               \
    do {                                                                      \
        if (!(condition)) {                                                   \
            fprintf(stderr, "abi adversarial check failed: %s\n", (label)); \
            failures += 1;                                                    \
        }                                                                     \
    } while (0)

static void require_usage_error(int rc, pls_error_t **err, const char *label) {
    CHECK(rc != 0, label);
    CHECK(*err != NULL, "validation failure returns an error");
    if (*err != NULL) {
        CHECK((*err)->kind == PLS_ERROR_USAGE, "validation failure is Usage");
        pls_error_free(*err);
        *err = NULL;
    }
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: %s <pool_dir>\n", argv[0]);
        return 2;
    }

    /* Documented no-op cleanup inputs. */
    pls_client_free(NULL);
    pls_pool_free(NULL);
    pls_reader_free(NULL);
    pls_lite3_stream_free(NULL);
    pls_buf_free(NULL);
    pls_lite3_frame_free(NULL);
    pls_error_free(NULL);

    /* Returned value structs are reset, so repeated cleanup is supported. */
    pls_buf_t empty_buf = {0};
    pls_buf_free(&empty_buf);
    pls_buf_free(&empty_buf);
    pls_lite3_frame_t empty_frame = {0};
    pls_lite3_frame_free(&empty_frame);
    pls_lite3_frame_free(&empty_frame);

    CHECK(pls_abi_major() == 2, "load ABI major 2");
    pls_error_t *err = NULL;
    require_usage_error(
        pls_client_new(argv[1], NULL, &err), &err, "null client output");
    require_usage_error(
        pls_pool_open(NULL, "missing", NULL, NULL, &err), &err, "null client handle");

    pls_client_t *client = NULL;
    CHECK(pls_client_new(argv[1], &client, &err) == 0, "create client");
    CHECK(client != NULL, "client output initialized");

    require_usage_error(
        pls_pool_create(client, "null-output", 1024 * 1024, NULL, &err),
        &err, "null create output");
    pls_pool_t *unexpected = NULL;
    CHECK(pls_pool_open(client, "null-output", NULL, &unexpected, &err) != 0,
          "invalid create leaves no pool");
    if (err != NULL) { pls_error_free(err); err = NULL; }
    pls_pool_free(unexpected);

    pls_pool_t *pool = NULL;
    CHECK(pls_pool_create(client, "abi-adversarial", 1024 * 1024, &pool, &err) == 0,
          "create pool");
    CHECK(pool != NULL, "pool output initialized");

    pls_buf_t message = {0};
    require_usage_error(
        pls_pool_feed_json(pool, NULL, 1, NULL, &message, &err),
        &err,
        "null JSON bytes");

    const uint8_t invalid_json[] = "{";
    require_usage_error(
        pls_pool_feed_json(pool,
                              invalid_json,
                              sizeof(invalid_json) - 1,
                              NULL,
                              &message,
                              &err),
        &err,
        "invalid JSON bytes");

    const uint8_t json[] = "{\"kind\":\"abi-adversarial\"}";
    require_usage_error(
        pls_pool_feed_json(pool, json, sizeof(json) - 1, NULL, NULL, &err),
        &err, "null append output");
    const pls_feed_options_t flush = { .struct_size = sizeof(flush), .durability = 1 };
    CHECK(pls_pool_feed_json(pool,
                                json,
                                sizeof(json) - 1,
                                &flush,
                                &message,
                                &err) == 0,
          "append flushed JSON");
    CHECK(message.data != NULL && message.len != 0, "message output populated");
    CHECK(message.len >= 9 && memcmp(message.data, "{\"seq\":1,", 9) == 0,
          "invalid append consumes no sequence");
    pls_buf_free(&message);
    CHECK(message.data == NULL && message.len == 0, "message cleanup resets output");
    pls_buf_free(&message);

    pls_feed_receipt_t receipt = {0};
    const pls_feed_options_t invalid_feed = {
        .struct_size = sizeof(invalid_feed),
        .durability = 99,
    };
    require_usage_error(
        pls_pool_feed_lite3_receipt(pool, NULL, 1, NULL, &receipt, &err),
        &err,
        "null Lite3 bytes");
    require_usage_error(
        pls_pool_feed_lite3_receipt(pool, json, sizeof(json) - 1, &invalid_feed, &receipt, &err),
        &err,
        "invalid durability");

    pls_reader_t *stream = NULL;
    CHECK(pls_pool_fetch(pool, NULL, &stream, &err) == 0, "open reader");
    CHECK(stream != NULL, "stream output initialized");
    require_usage_error(pls_stream_next_wait(stream, 0, NULL, &err), &err, "null stream output");
    CHECK(pls_stream_next_wait(stream, 0, &message, &err) == 1,
          "invalid stream read leaves first message available");
    pls_buf_free(&message);
    pls_reader_free(stream);

    pls_lite3_stream_t *lite3_stream = NULL;
    CHECK(pls_pool_fetch_lite3(pool, NULL, &lite3_stream, &err) == 0,
          "open Lite3 stream");
    require_usage_error(pls_lite3_stream_next_wait(lite3_stream, 0, NULL, &err), &err,
                        "null Lite3 stream output");
    CHECK(pls_lite3_stream_next_wait(lite3_stream, 0, &empty_frame, &err) == 1,
          "invalid Lite3 stream read leaves first message available");
    CHECK(empty_frame.seq == 1, "Lite3 stream starts at first message");
    pls_lite3_frame_free(&empty_frame);
    pls_lite3_stream_free(lite3_stream);

    /* The v2 feed and read helpers share the native selection contract. */
    const pls_text_t tags[] = {
        {(const uint8_t *)"gfx", 3},
        {(const uint8_t *)"scope:sharedCanvas", 18},
    };
    pls_read_options_t read = {0};
    read.struct_size = sizeof(read) - 1;
    stream = NULL;
    require_usage_error(
        pls_pool_fetch(pool, &read, &stream, &err), &err,
        "undersized v2 read options");
    CHECK(stream == NULL, "rejected read leaves output untouched");

    read.struct_size = sizeof(read);
    read.tags = tags;
    read.tags_len = 2;
    CHECK(pls_pool_follow(pool, &read, &stream, &err) == 0,
          "open v2 follow before feeding");
    pls_feed_options_t feed = {0};
    feed.struct_size = sizeof(feed);
    feed.tags = tags;
    feed.tags_len = 2;
    const uint8_t scalar[] = "true";
    require_usage_error(
        pls_pool_feed_json(pool, scalar, sizeof(scalar) - 1, &feed, &message, &err),
        &err, "feed rejects non-object");
    CHECK(pls_pool_feed_json(pool, json, sizeof(json) - 1, &feed, &message, &err) == 0,
          "feed tagged message");
    pls_buf_free(&message);
    CHECK(pls_stream_next_wait(stream, UINT64_MAX, &message, &err) == 1,
          "follow receives message fed after open");
    CHECK(message.len >= 9 && memcmp(message.data, "{\"seq\":2,", 9) == 0,
          "follow skips old history");
    pls_buf_free(&message);
    pls_reader_cancel(stream);
    CHECK(pls_stream_next_wait(stream, UINT64_MAX, &message, &err) == 3,
          "v2 follow can cancel");
    pls_reader_free(stream);

    lite3_stream = NULL;
    CHECK(pls_pool_fetch_lite3(pool, &read, &lite3_stream, &err) == 0,
          "open finite tagged read");
    CHECK(pls_lite3_stream_next_wait(lite3_stream, UINT64_MAX, &empty_frame, &err) == 1,
          "v2 fetch returns tagged history");
    CHECK(empty_frame.seq == 2, "v2 fetch applies tags");
    const uint64_t last_time = empty_frame.time;
    pls_lite3_frame_free(&empty_frame);
    CHECK(pls_lite3_stream_next_wait(lite3_stream, 100, &empty_frame, &err) == 2,
          "v2 fetch ends at opening boundary");
    pls_lite3_stream_free(lite3_stream);

    read.tags_len = 0;
    read.start_kind = PLS_READ_LAST;
    read.start_value = 1;
    CHECK(pls_pool_fetch_lite3(pool, &read, &lite3_stream, &err) == 0,
          "open at the last message");
    CHECK(pls_lite3_stream_next_wait(lite3_stream, 0, &empty_frame, &err) == 1 &&
          empty_frame.seq == 2, "last start selects retained history");

    read.start_kind = PLS_READ_TIME;
    read.start_value = last_time;
    CHECK(pls_pool_fetch(pool, &read, &stream, &err) == 0, "open at a time");
    CHECK(pls_stream_next_wait(stream, 0, &message, &err) == 1 &&
          message.len >= 9 && memcmp(message.data, "{\"seq\":2,", 9) == 0,
          "time start includes the selected message");
    pls_buf_free(&message);
    pls_reader_free(stream);

    feed.tags_len = 0;
    CHECK(pls_pool_feed_lite3_receipt(pool, empty_frame.payload.data,
          empty_frame.payload.len, &feed, &receipt, &err) == 0 && receipt.seq == 3,
          "a nonnull tag pointer with zero tags allows forwarding");
    pls_lite3_frame_free(&empty_frame);
    pls_lite3_stream_free(lite3_stream);
    read.tags_len = 2;

    pls_pool_t *small = NULL;
    CHECK(pls_pool_create(client, "short-history", 16384, &small, &err) == 0,
          "create short-history pool");
    CHECK(pls_pool_follow(small, NULL, &stream, &err) == 0, "open live JSON reader");
    CHECK(pls_pool_follow_lite3(small, NULL, &lite3_stream, &err) == 0,
          "open live Lite3 reader");
    pls_reader_t *views = NULL;
    CHECK(pls_pool_follow(small, NULL, &views, &err) == 0, "open live view reader");
    char large[1024] = "{\"padding\":\"";
    memset(large + 12, 'x', sizeof(large) - 14);
    large[sizeof(large) - 2] = '"';
    large[sizeof(large) - 1] = '}';
    for (int i = 0; i < 32; i++) {
        CHECK(pls_pool_feed_json(small, (const uint8_t *)large, sizeof(large),
                                  NULL, &message, &err) == 0,
              "feed until the first record is overwritten");
        pls_buf_free(&message);
    }
    size_t rejected_count = 99;
    CHECK(pls_view_stream_next(views, 0, 1, SIZE_MAX, NULL, &rejected_count, &err) == -1 &&
          err && err->kind == PLS_ERROR_USAGE && rejected_count == 0,
          "invalid view output reports no initialized owners");
    pls_error_free(err);
    err = NULL;
    for (int attempt = 0; attempt < 2; ++attempt) {
        const pls_message_view_t *view = NULL;
        size_t count = 0;
        CHECK(pls_stream_next_wait(stream, 0, &message, &err) == -1 &&
              err && err->kind == PLS_ERROR_RETENTION_GAP && err->missing == 1 &&
              err->next_seq > 1, "JSON reader keeps reporting the gap");
        pls_error_free(err);
        err = NULL;
        CHECK(pls_lite3_stream_next_wait(lite3_stream, 0, &empty_frame, &err) == -1 &&
              err && err->kind == PLS_ERROR_RETENTION_GAP && err->missing == 1 &&
              err->next_seq > 1, "Lite3 reader keeps reporting the gap");
        pls_error_free(err);
        err = NULL;
        CHECK(pls_view_stream_next(views, 0, 1, SIZE_MAX, &view, &count, &err) == -1 &&
              err && err->kind == PLS_ERROR_RETENTION_GAP && err->missing == 1 &&
              err->next_seq > 1 && count == 0, "view reader keeps reporting the gap");
        pls_error_free(err);
        err = NULL;
    }
    pls_reader_free(stream);
    pls_lite3_stream_free(lite3_stream);
    pls_reader_free(views);
    read.start_kind = PLS_READ_SEQUENCE;
    read.start_value = 1;
    stream = NULL;
    CHECK(pls_pool_fetch(small, &read, &stream, &err) != 0,
          "filtered fetch of an expired sequence fails");
    CHECK(stream == NULL, "a failed open returns no stream");
    CHECK(err != NULL && err->kind == PLS_ERROR_RETENTION_GAP &&
          err->missing == 1 && err->next_seq > 1, "retention gap carries both positions");
    if (err != NULL) { pls_error_free(err); err = NULL; }
    pls_pool_free(small);

    pls_pool_t *created = NULL;
    pls_open_options_t open = { sizeof(uint32_t), 1, NULL };
    require_usage_error(pls_pool_open(client, "explicit-create", &open, &created, &err),
                        &err, "reject undersized open options");
    open.struct_size = sizeof open;
    open.create = 2;
    require_usage_error(pls_pool_open(client, "explicit-create", &open, &created, &err),
                        &err, "reject non-boolean create");
    CHECK(pls_pool_open(client, "explicit-create", NULL, &created, &err) != 0,
          "open without create requires an existing pool");
    if (err != NULL) { pls_error_free(err); err = NULL; }
    open.create = 1;
    CHECK(pls_pool_open(client, "explicit-create", &open, &created, &err) == 0,
          "open can create at the default size");
    pls_pool_free(created);

    pls_pool_free(pool);
    pls_client_free(client);
    if (err != NULL) {
        pls_error_free(err);
    }
    return failures == 0 ? 0 : 1;
}
