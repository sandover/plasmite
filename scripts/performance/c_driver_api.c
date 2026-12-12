#include "c_driver_api.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _MSC_VER
#define STRINGIFY_TOKEN(token) #token
#define STRINGIFY(token) STRINGIFY_TOKEN(token)
#define COMPILER_VERSION "MSVC " STRINGIFY(_MSC_FULL_VER)
#else
#define COMPILER_VERSION __VERSION__
#endif

static uint8_t *read_fixture_file(const char *variable, size_t len) {
    const char *path = getenv(variable);
    FILE *file = path ? fopen(path, "rb") : NULL;
    if (!file) return NULL;
    uint8_t *bytes = malloc(len + 1);
    bool valid = bytes && fread(bytes, 1, len, file) == len &&
                 fgetc(file) == EOF && !ferror(file);
    fclose(file);
    if (!valid) {
        free(bytes);
        return NULL;
    }
    bytes[len] = 0;
    return bytes;
}

static uint8_t *encode_base64(const uint8_t *bytes, size_t len, size_t out_len) {
    static const uint8_t digits[] =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    uint8_t *out = malloc(out_len + 1);
    if (!out) return NULL;
    for (size_t in = 0, pos = 0; in < len; in += 3, pos += 4) {
        uint8_t a = bytes[in];
        uint8_t b = in + 1 < len ? bytes[in + 1] : 0;
        uint8_t c = in + 2 < len ? bytes[in + 2] : 0;
        out[pos] = digits[a >> 2];
        out[pos + 1] = digits[((a & 3) << 4) | (b >> 4)];
        out[pos + 2] = in + 1 < len ? digits[((b & 15) << 2) | (c >> 6)] : '=';
        out[pos + 3] = in + 2 < len ? digits[c & 63] : '=';
    }
    out[out_len] = 0;
    return out;
}

static char *escape_diff(const uint8_t *bytes, size_t len) {
    char *escaped = malloc(2 * len + 1);
    if (!escaped) return NULL;
    char *out = escaped;
    for (size_t i = 0; i < len; i++) {
        uint8_t byte = bytes[i];
        if (byte == '\n') {
            *out++ = '\\';
            *out++ = 'n';
        } else {
            if (byte < 32) {
                free(escaped);
                return NULL;
            }
            if (byte == '"' || byte == '\\') *out++ = '\\';
            *out++ = (char)byte;
        }
    }
    *out = 0;
    return escaped;
}

int open_fixture(benchmark_fixture *fixture, bool writing) {
    const char *name = getenv("PLASMITE_BENCH_FIXTURE");
    if (!name || !strcmp(name, "small-json")) return 0;
    bool small = !strcmp(name, "small-binary") || !strcmp(name, "small-native-bytes");
    bool native = !strcmp(name, "small-native-bytes") || !strcmp(name, "image-native-bytes");
    if (!strcmp(name, "agent-diff")) {
        fixture->kind = AGENT_DIFF;
        fixture->len = 16 * 1024;
        fixture->data = read_fixture_file("PLASMITE_BENCH_DIFF", fixture->len);
        if (!fixture->data) return -1;
        if (writing) {
            fixture->escaped_diff = escape_diff(fixture->data, fixture->len);
            fixture->json = malloc(2 * fixture->len + 128);
            if (!fixture->escaped_diff || !fixture->json) return -1;
        }
        return 0;
    }
    if (!small && !native && strcmp(name, "image")) return -1;
#ifdef PLASMITE_DRIVER_V1_3
    if (native) return -1;
#elif !defined(PLS_INTERNAL_ABI)
    if (writing && native) {
        fputs("Native byte writes require the internal C driver (-DPLS_INTERNAL_ABI)\n", stderr);
        return -1;
    }
#endif
    fixture->kind = native ? NATIVE_BYTES : BASE64_BYTES;
    fixture->len = small ? 256 : 256 * 1024;
    fixture->data = read_fixture_file("PLASMITE_BENCH_BYTES", fixture->len);
    if (!fixture->data) return -1;
    if (native) return 0;
    size_t encoded_len = (fixture->len + 2) / 3 * 4;
    uint8_t *encoded = encode_base64(fixture->data, fixture->len, encoded_len);
    free(fixture->data);
    fixture->data = encoded;
    fixture->len = encoded_len;
    if (writing) fixture->json = malloc(encoded_len + 128);
    return !encoded || (writing && !fixture->json) ? -1 : 0;
}

void close_fixture(benchmark_fixture *fixture) {
    free(fixture->json);
    free(fixture->escaped_diff);
    free(fixture->data);
}

#if defined(PLS_INTERNAL_ABI) && !defined(PLASMITE_DRIVER_V1_3)
static int feed_native(pool_t *pool, const benchmark_fixture *fixture, uint64_t id,
                       bool flush, uint64_t *seq);
#endif

int feed_fixture(pool_t *pool, benchmark_fixture *fixture, uint64_t id, bool flush, uint64_t *seq) {
    char json[128];
    switch (fixture->kind) {
    case SMALL_JSON:
        snprintf(json, sizeof(json), "{\"device\":\"roof\",\"id\":%" PRIu64 ",\"reading\":21}", id);
        return feed(pool, json, flush, seq);
    case AGENT_DIFF:
        snprintf(fixture->json, 2 * fixture->len + 128,
                 "{\"id\":%" PRIu64 ",\"path\":\"service/checks.py\",\"diff\":\"%s\"}",
                 id, fixture->escaped_diff);
        return feed(pool, fixture->json, flush, seq);
    case BASE64_BYTES:
        snprintf(fixture->json, fixture->len + 128,
                 "{\"id\":%" PRIu64 ",\"encoding\":\"base64\",\"bytes\":\"%s\"}",
                 id, (const char *)fixture->data);
        return feed(pool, fixture->json, flush, seq);
    case NATIVE_BYTES:
#if defined(PLS_INTERNAL_ABI) && !defined(PLASMITE_DRIVER_V1_3)
        return feed_native(pool, fixture, id, flush, seq);
#else
        return -1;
#endif
    }
    return -1;
}

#ifdef PLASMITE_DRIVER_V1_3
#include "yyjson.h"

static int report_error(const char *op, plsm_error_t *error) {
    fprintf(stderr, "%s: %s\n", op, error && error->message ? error->message : "failed");
    plsm_error_free(error);
    return -1;
}

void print_driver_version(void) {
    printf("Plasmite C 1.3, yyjson %s, %s\n", YYJSON_VERSION_STRING, COMPILER_VERSION);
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

static bool matches_reading(yyjson_val *data) {
    yyjson_val *reading = yyjson_obj_get(data, "reading");
    return yyjson_obj_size(data) == 3 && yyjson_is_uint(reading) &&
           yyjson_get_uint(reading) == 21 &&
           yyjson_equals_str(yyjson_obj_get(data, "device"), "roof");
}

static bool fixture_matches(yyjson_val *data, const benchmark_fixture *fixture) {
    if (yyjson_obj_size(data) != 3) return false;
    if (fixture->kind == SMALL_JSON) return matches_reading(data);
    if (fixture->kind == AGENT_DIFF) {
        return yyjson_equals_str(yyjson_obj_get(data, "path"), "service/checks.py") &&
               yyjson_equals_strn(yyjson_obj_get(data, "diff"), (const char *)fixture->data, fixture->len);
    }
    return fixture->kind == BASE64_BYTES &&
           yyjson_equals_str(yyjson_obj_get(data, "encoding"), "base64") &&
           yyjson_equals_strn(yyjson_obj_get(data, "bytes"), (const char *)fixture->data, fixture->len);
}

receive_result receive(reader_t *reader, const benchmark_fixture *fixture, uint64_t *seq, uint64_t *id) {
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
    receive_result result = INVALID_FIXTURE;
    *seq = yyjson_get_uint(yyjson_obj_get(root, "seq"));
    if (*seq && yyjson_obj_size(data) == 1 && yyjson_is_true(yyjson_obj_get(data, "end"))) {
        result = END_MARKER;
    } else if (*seq && yyjson_is_uint(identifier)) {
        if (yyjson_get_uint(identifier) == UINT64_C(9007199254740991) && matches_reading(data)) {
            result = UNMEASURED_MESSAGE;
        } else if (fixture_matches(data, fixture)) {
            *id = yyjson_get_uint(identifier);
            result = VERIFIED_MESSAGE;
        }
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
#ifdef PLS_INTERNAL_ABI
    printf("Plasmite C ABI %" PRIu32 " (internal native byte writer), %s\n", pls_abi_major(), COMPILER_VERSION);
#else
    printf("Plasmite C ABI %" PRIu32 ", %s\n", pls_abi_major(), COMPILER_VERSION);
#endif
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
    pls_receipt_t receipt = {0};
    const pls_feed_options_t options = {.struct_size = sizeof(options), .durability = flush};
    if (pls_pool_feed_json(pool, (const uint8_t *)json, strlen(json), &options, &receipt, &error))
        return report_error("writing benchmark message", error);
    *seq = receipt.seq;
    return 0;
}

#ifdef PLS_INTERNAL_ABI
static int feed_native(pool_t *pool, const benchmark_fixture *fixture, uint64_t id,
                       bool flush, uint64_t *seq) {
    pls_error_t *error = NULL;
    pls_builder_t *builder = NULL;
    size_t data = 0, child = 0;
    pls_view_value_t identifier = {.kind = PLS_FIELD_I64, .integer = (int64_t)id};
    pls_view_value_t bytes = {.kind = PLS_FIELD_BYTES, .len = fixture->len, .bytes = fixture->data};
    int result;
    if (pls_builder_new(NULL, 0, &builder, &data, &error) ||
        pls_builder_put(builder, data, (const uint8_t *)"id", 2, &identifier, &child, &error) ||
        pls_builder_put(builder, data, (const uint8_t *)"bytes", 5, &bytes, &child, &error)) {
        result = report_error("building benchmark message", error);
    } else {
        const pls_feed_options_t options = {.struct_size = sizeof(options), .durability = flush};
        pls_receipt_t receipt = {0};
        result = pls_internal_pool_feed_builder_receipt(pool, builder, &options, &receipt, &error, false);
        if (result)
            result = report_error("writing benchmark message", error);
        else
            *seq = receipt.seq;
    }
    pls_builder_free(builder);
    return result;
}
#endif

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

static bool field_matches(pls_value_ref_t data, const char *key, pls_field_kind_t kind,
                          const void *value, size_t len) {
    pls_view_value_t field;
    return read_field(data, key, &field) && field.kind == (uint32_t)kind &&
           field.len == len && !memcmp(field.bytes, value, len);
}

static bool fixture_matches(pls_value_ref_t data, size_t count, const benchmark_fixture *fixture) {
    if (fixture->kind == NATIVE_BYTES) {
        return count == 2 && field_matches(data, "bytes", PLS_FIELD_BYTES, fixture->data, fixture->len);
    }
    if (count != 3) return false;
    if (fixture->kind == SMALL_JSON) {
        pls_view_value_t reading;
        return read_field(data, "reading", &reading) && reading.kind == PLS_FIELD_I64 &&
               reading.integer == 21 && field_matches(data, "device", PLS_FIELD_STRING, "roof", 4);
    }
    if (fixture->kind == AGENT_DIFF) {
        return field_matches(data, "path", PLS_FIELD_STRING, "service/checks.py", 17) &&
               field_matches(data, "diff", PLS_FIELD_STRING, fixture->data, fixture->len);
    }
    return field_matches(data, "encoding", PLS_FIELD_STRING, "base64", 6) &&
           field_matches(data, "bytes", PLS_FIELD_STRING, fixture->data, fixture->len);
}

receive_result receive(reader_t *reader, const benchmark_fixture *fixture, uint64_t *seq, uint64_t *id) {
    pls_error_t *error = NULL;
    const pls_message_t *message = NULL;
    if (pls_reader_next(reader, PLS_WAIT_FOREVER, &message, &error) != PLS_READ_MESSAGE) {
        report_error("reading benchmark stream", error);
        return STREAM_ERROR;
    }

    pls_value_ref_t data = pls_message_data(message);
    pls_view_value_t object, field;
    receive_result result = INVALID_FIXTURE;
    *seq = pls_message_seq(message);
    if (*seq && !pls_value_read(data, &object, NULL) && object.kind == PLS_FIELD_OBJECT) {
        if (object.len == 1 && read_field(data, "end", &field) &&
            field.kind == PLS_FIELD_BOOL && field.integer == 1) {
            result = END_MARKER;
        } else if (read_field(data, "id", &field) &&
                   field.kind == PLS_FIELD_I64 && field.integer >= 0 &&
                   fixture_matches(data, object.len, fixture)) {
            *id = (uint64_t)field.integer;
            result = VERIFIED_MESSAGE;
        }
    }
    pls_message_release(message);
    return result;
}
#endif
