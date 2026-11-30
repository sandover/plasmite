// Native-byte fixture adapter for the released 1.3 Rust benchmark driver.
#include "lite3.h"

int benchmark_encode_reading(unsigned char *buffer, size_t capacity, size_t *length,
                             int64_t id, const unsigned char *bytes, size_t count) {
    size_t metadata, tags, data;
    return lite3_init_obj(buffer, length, capacity) < 0 ||
           lite3_set_obj(buffer, length, 0, capacity, "meta", &metadata) < 0 ||
           lite3_set_arr(buffer, length, metadata, capacity, "tags", &tags) < 0 ||
           lite3_set_obj(buffer, length, 0, capacity, "data", &data) < 0 ||
           lite3_set_i64(buffer, length, data, capacity, "id", id) < 0 ||
           lite3_set_bytes(buffer, length, data, capacity, "bytes", bytes, count) < 0
               ? -1 : 0;
}

int benchmark_check_reading(unsigned char *buffer, size_t length, int64_t *id,
                            const unsigned char *expected, size_t count) {
    size_t data;
    uint32_t fields;
    lite3_bytes bytes;
    if (lite3_get_obj(buffer, length, 0, "data", &data) < 0 ||
        lite3_count(buffer, length, data, &fields) < 0 ||
        fields != 2 ||
        lite3_get_i64(buffer, length, data, "id", id) < 0 ||
        lite3_get_bytes(buffer, length, data, "bytes", &bytes) < 0 ||
        bytes.len != count) {
        return -1;
    }
    const unsigned char *value = LITE3_BYTES(buffer, bytes);
    return value && memcmp(value, expected, count) == 0 ? 0 : -1;
}
