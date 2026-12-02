/* Check each message through the public C reader and feed APIs. */
#include "plasmite.h"
#include "yyjson.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
#else
#include <time.h>
#endif

static void require(int condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "%s\n", message);
        exit(1);
    }
}

static uint64_t now_ns(void) {
#ifdef _WIN32
    LARGE_INTEGER stamp, frequency;
    QueryPerformanceCounter(&stamp);
    QueryPerformanceFrequency(&frequency);
    return (stamp.QuadPart / frequency.QuadPart) * UINT64_C(1000000000) +
           ((stamp.QuadPart % frequency.QuadPart) * UINT64_C(1000000000)) / frequency.QuadPart;
#else
    struct timespec stamp;
    clock_gettime(CLOCK_MONOTONIC, &stamp);
    return stamp.tv_sec * UINT64_C(1000000000) + stamp.tv_nsec;
#endif
}

static char **fixture(const char *path, size_t *count) {
    const size_t limit = 512 * 1024;
    char *text = malloc(limit);
    require(text != NULL, "could not allocate fixture buffer");
    FILE *file = fopen(path, "rb");
    require(file != NULL, "could not open fixture");
    size_t cap = 256;
    char **lines = malloc(cap * sizeof(*lines));
    require(lines != NULL, "could not allocate fixture");
    while (fgets(text, (int)limit, file)) {
        size_t length = strcspn(text, "\r\n");
        require(length < limit - 1, "fixture line too long");
        if (*count == cap) {
            cap *= 2;
            lines = realloc(lines, cap * sizeof(*lines));
            require(lines != NULL, "could not allocate larger fixture");
        }
        char *copy = malloc(length + 1);
        require(copy != NULL, "could not allocate fixture line");
        memcpy(copy, text, length);
        copy[length] = '\0';
        lines[(*count)++] = copy;
    }
    require(!ferror(file) && *count != 0, "fixture missing or empty");
    fclose(file);
    free(text);
    return lines;
}

static void verify_json(const uint8_t *bytes, size_t size, uint64_t seq,
                        const char *log, size_t len, const char **expected_tags,
                        size_t tag_count) {
    yyjson_doc *document = yyjson_read((const char *)bytes, size, 0);
    require(document != NULL, "could not parse the C JSON message");
    yyjson_val *root = yyjson_doc_get_root(document);
    yyjson_val *data = yyjson_obj_get(root, "data");
    yyjson_val *stored = yyjson_obj_get(data, "log");
    yyjson_val *tags = yyjson_obj_get(yyjson_obj_get(root, "meta"), "tags");
    require(yyjson_get_uint(yyjson_obj_get(root, "seq")) == seq &&
            yyjson_obj_size(data) == 3 && yyjson_is_arr(tags) && yyjson_arr_size(tags) == tag_count &&
            yyjson_get_uint(yyjson_obj_get(data, "id")) == seq &&
            yyjson_equals_str(yyjson_obj_get(data, "status"), "ok") &&
            yyjson_is_str(stored) && yyjson_get_len(stored) == len &&
            memcmp(yyjson_get_str(stored), log, len) == 0,
            "C loop read different data");
    for (size_t i = 0; i < tag_count; ++i) {
        require(yyjson_equals_str(yyjson_arr_get(tags, i), expected_tags[i]),
                "C loop read a different tag");
    }
    yyjson_doc_free(document);
}

#ifdef PLAIN_LEGACY

static uint64_t run(const char *pool_path, char **lines, size_t count, int handoff,
                    const char *log, size_t len, const char **expected_tags,
                        size_t tag_count) {
    plsm_client_t *client = NULL;
    plsm_pool_t *pool = NULL;
    plsm_stream_t *reader = NULL;
    plsm_error_t *err = NULL;
    require(plsm_client_new(".", &client, &err) == 0, "open old C client");
    require(plsm_pool_open(client, pool_path, &pool, &err) == 0, "open old C pool");
    require(plsm_stream_open(pool, 1, 1, count, 1, 3000, 1, &reader, &err) == 0, "open old C stream");
    uint64_t start = now_ns();
    for (size_t i = 0; i < count; ++i) {
        plsm_buf_t message = {0};
        if (handoff) {
            plsm_buf_t receipt = {0};
            require(plsm_pool_append_json(pool, (const uint8_t *)lines[i], strlen(lines[i]),
                                         expected_tags, tag_count, 0, &receipt, &err) == 0, "feed old C pool");
            yyjson_doc *reply = yyjson_read((const char *)receipt.data, receipt.len, 0);
            require(reply != NULL &&
                    yyjson_get_uint(yyjson_obj_get(yyjson_doc_get_root(reply), "seq")) == i + 1,
                    "old C feed returned the wrong sequence");
            yyjson_doc_free(reply);
            plsm_buf_free(&receipt);
        }
        require(plsm_stream_next(reader, &message, &err) == 1, "read old C message");
        verify_json(message.data, message.len, i + 1, log, len, expected_tags, tag_count);
        plsm_buf_free(&message);
    }
    if (!handoff) {
        plsm_buf_t none = {0};
        require(plsm_stream_next(reader, &none, &err) == 0, "old C stream ended unexpectedly");
    }
    uint64_t elapsed = now_ns() - start;
    plsm_stream_free(reader);
    plsm_pool_free(pool);
    plsm_client_free(client);
    return elapsed;
}

#else

static uint64_t run(const char *pool_path, char **lines, size_t count, int handoff,
                    const char *log, size_t len, const char **expected_tags,
                        size_t tag_count) {
    pls_client_t *client = NULL;
    pls_pool_t *pool = NULL;
    pls_reader_t *reader = NULL;
    pls_error_t *err = NULL;
    require(pls_client_new(".", &client, &err) == 0, "open C client");
    require(pls_pool_open(client, pool_path, NULL, &pool, &err) == 0, "open C pool");
    int rc = handoff ? pls_pool_follow(pool, NULL, &reader, &err)
                     : pls_pool_fetch(pool, NULL, &reader, &err);
    require(rc == 0, "open C reader");
    pls_text_t *tags = calloc(tag_count ? tag_count : 1, sizeof(*tags));
    require(tags != NULL, "could not allocate C feed tags");
    for (size_t i = 0; i < tag_count; ++i) {
        tags[i] = (pls_text_t){(const uint8_t *)expected_tags[i], strlen(expected_tags[i])};
    }
    const pls_feed_options_t options = {sizeof(options), 0, tags, tag_count};
    uint64_t start = now_ns();
    for (size_t i = 0; i < count; ++i) {
        pls_receipt_t receipt = {0};
        if (handoff) {
            require(pls_pool_feed_json(pool, (const uint8_t *)lines[i], strlen(lines[i]),
                                       tag_count ? &options : NULL, &receipt, &err) == 0, "feed C pool");
        }
        const pls_message_t *message = NULL;
        require(pls_reader_next(reader, 3000, &message, &err) == PLS_READ_MESSAGE, "read C message");
        pls_buf_t json = {0};
        require(pls_message_to_json(message, &json, &err) == 0, "export C JSON message");
        verify_json(json.data, json.len, i + 1, log, len, expected_tags, tag_count);
        pls_buf_free(&json);
        if (handoff) {
            require(receipt.seq == i + 1 && receipt.time == pls_message_time(message),
                    "C write receipt disagrees with the message");
        }
        pls_message_release(message);
    }
    if (!handoff) {
        const pls_message_t *none = NULL;
        require(pls_reader_next(reader, 3000, &none, &err) == PLS_READ_COMPLETE,
                "C reader did not end at the retain boundary");
    }
    uint64_t elapsed = now_ns() - start;
    free(tags);
    pls_reader_free(reader);
    pls_pool_free(pool);
    pls_client_free(client);
    return elapsed;
}

#endif

int main(int argc, char **argv) {
    require(argc >= 4, "expected operation, pool file and fixture");
    size_t count = 0;
    char **lines = fixture(argv[3], &count);
    yyjson_doc *expected = yyjson_read(lines[0], strlen(lines[0]), 0);
    require(expected != NULL, "invalid fixture JSON");
    yyjson_val *text = yyjson_obj_get(yyjson_doc_get_root(expected), "log");
    require(yyjson_is_str(text), "fixture is missing its log");
    uint64_t elapsed = run(argv[2], lines, count, strcmp(argv[1], "handoff") == 0,
                           yyjson_get_str(text), yyjson_get_len(text),
                           (const char **)(argv + 4), (size_t)(argc - 4));
    printf("{\"verified\":%zu,\"elapsed_ns\":%" PRIu64 "}\n", count, elapsed);
    yyjson_doc_free(expected);
    for (size_t i = 0; i < count; ++i) free(lines[i]);
    free(lines);
    return 0;
}
