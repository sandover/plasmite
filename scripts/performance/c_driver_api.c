#include "c_driver_api.h"

#include <inttypes.h>
#include <stdio.h>
#include <string.h>

#ifdef PLASMITE_DRIVER_V1_3
#include "yyjson.h"

static int report_error(const char *op, plsm_error_t *error) {
    fprintf(stderr, "%s: %s\n", op, error && error->message ? error->message : "failed");
    plsm_error_free(error);
    return -1;
}

void print_driver_version(void) {
    printf("Plasmite C 1.3, yyjson %s, %s\n", YYJSON_VERSION_STRING, __VERSION__);
}

int open_pool(const char *path, client_t **client, pool_t **pool) {
    plsm_error_t *error = NULL;
    if (plsm_client_new(".", client, &error) || plsm_pool_open(*client, path, pool, &error))
        return report_error("opening pool", error);
    return 0;
}

void close_pool(client_t *client, pool_t *pool) {
    plsm_pool_free(pool);
    plsm_client_free(client);
}

int feed(pool_t *pool, const char *json, bool flush, uint64_t *seq) {
    plsm_error_t *error = NULL;
    plsm_buf_t reply = {0};
    if (plsm_pool_append_json(pool, (const uint8_t *)json, strlen(json), NULL, 0,
                             flush, &reply, &error))
        return report_error("writing benchmark message", error);

    yyjson_doc *doc = yyjson_read((const char *)reply.data, reply.len, 0);
    yyjson_val *sequence = yyjson_obj_get(yyjson_doc_get_root(doc), "seq");
    *seq = yyjson_get_uint(sequence);
    yyjson_doc_free(doc);
    plsm_buf_free(&reply);
    if (*seq > 0) return 0;
    return report_error("decoding write receipt", NULL);
}

int follow(pool_t *pool, reader_t **reader) {
    plsm_error_t *error = NULL;
    const plsm_stream_options_t options = {
        .struct_size = sizeof(options), .since_seq = 1, .has_since = 1,
        .gap_policy = PLSM_GAP_ERROR,
    };
    if (plsm_stream_open_ex(pool, &options, reader, &error))
        return report_error("opening benchmark reader", error);
    return 0;
}

void close_reader(reader_t *reader) { plsm_stream_free(reader); }

receive_result receive(reader_t *reader, uint64_t *seq, uint64_t *id) {
    plsm_error_t *error = NULL;
    plsm_buf_t envelope = {0};
    if (plsm_stream_next(reader, &envelope, &error) != 1) {
        report_error("reading benchmark stream", error);
        return STREAM_ERROR;
    }

    yyjson_doc *doc = yyjson_read((const char *)envelope.data, envelope.len, 0);
    yyjson_val *root = yyjson_doc_get_root(doc);
    yyjson_val *data = yyjson_obj_get(root, "data");
    yyjson_val *identifier = yyjson_obj_get(data, "id");
    yyjson_val *reading = yyjson_obj_get(data, "reading");
    receive_result result = INVALID_FIXTURE;
    *seq = yyjson_get_uint(yyjson_obj_get(root, "seq"));
    if (*seq && yyjson_obj_size(data) == 1 && yyjson_is_true(yyjson_obj_get(data, "end"))) {
        result = END_MARKER;
    } else if (*seq && yyjson_obj_size(data) == 3 && yyjson_is_uint(identifier) &&
               yyjson_is_uint(reading) && yyjson_get_uint(reading) == 21 &&
               yyjson_equals_str(yyjson_obj_get(data, "device"), "roof")) {
        *id = yyjson_get_uint(identifier);
        result = VERIFIED_MESSAGE;
    }
    yyjson_doc_free(doc);
    plsm_buf_free(&envelope);
    return result;
}

#else

static int report_error(const char *op, pls_error_t *error) {
    fprintf(stderr, "%s: %s\n", op, error && error->message ? error->message : "failed");
    pls_error_free(error);
    return -1;
}

void print_driver_version(void) {
    printf("Plasmite C ABI %" PRIu32 ", %s\n", pls_abi_major(), __VERSION__);
}

int open_pool(const char *path, client_t **client, pool_t **pool) {
    pls_error_t *error = NULL;
    if (pls_abi_major() != 2) return report_error("expected Plasmite ABI 2", NULL);
    if (pls_client_new(".", client, &error) || pls_pool_open(*client, path, NULL, pool, &error))
        return report_error("opening pool", error);
    return 0;
}

void close_pool(client_t *client, pool_t *pool) {
    pls_pool_free(pool);
    pls_client_free(client);
}

int feed(pool_t *pool, const char *json, bool flush, uint64_t *seq) {
    pls_error_t *error = NULL;
    const pls_message_t *message = NULL;
    const pls_feed_options_t options = {.struct_size = sizeof(options), .durability = flush};
    if (pls_pool_feed(pool, PLS_FEED_JSON, json, strlen(json), &options, &message, &error))
        return report_error("writing benchmark message", error);
    *seq = pls_message_seq(message);
    pls_message_release(message);
    return 0;
}

int follow(pool_t *pool, reader_t **reader) {
    pls_error_t *error = NULL;
    if (pls_pool_follow(pool, NULL, reader, &error))
        return report_error("opening benchmark reader", error);
    return 0;
}

void close_reader(reader_t *reader) { pls_reader_free(reader); }

static bool read_field(pls_value_ref_t data, const char *key, pls_view_value_t *out) {
    pls_value_ref_t child = {0};
    return !pls_value_get(data, (const uint8_t *)key, strlen(key), &child, NULL) &&
           !pls_value_read(child, out, NULL);
}

receive_result receive(reader_t *reader, uint64_t *seq, uint64_t *id) {
    pls_error_t *error = NULL;
    const pls_message_t *message = NULL;
    if (pls_reader_next(reader, PLS_WAIT_FOREVER, &message, &error) != PLS_READ_MESSAGE) {
        report_error("reading benchmark stream", error);
        return STREAM_ERROR;
    }

    pls_value_ref_t data = pls_message_data(message);
    pls_view_value_t object, field, reading, device;
    receive_result result = INVALID_FIXTURE;
    *seq = pls_message_seq(message);
    if (*seq && !pls_value_read(data, &object, NULL) && object.kind == PLS_FIELD_OBJECT) {
        if (object.len == 1 && read_field(data, "end", &field) &&
            field.kind == PLS_FIELD_BOOL && field.integer == 1) {
            result = END_MARKER;
        } else if (object.len == 3 && read_field(data, "id", &field) &&
                   field.kind == PLS_FIELD_I64 && field.integer >= 0 &&
                   read_field(data, "reading", &reading) &&
                   reading.kind == PLS_FIELD_I64 && reading.integer == 21 &&
                   read_field(data, "device", &device) && device.kind == PLS_FIELD_STRING &&
                   device.len == 4 && !memcmp(device.bytes, "roof", 4)) {
            *id = (uint64_t)field.integer;
            result = VERIFIED_MESSAGE;
        }
    }
    pls_message_release(message);
    return result;
}
#endif
