#define _POSIX_C_SOURCE 200809L
#include "plasmite.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static uint64_t monotonic_ns(void) {
    struct timespec time;
    assert(clock_gettime(CLOCK_MONOTONIC, &time) == 0);
    return (uint64_t)time.tv_sec * 1000000000ULL + (uint64_t)time.tv_nsec;
}

int main(int argc, char **argv) {
    assert(argc == 4);
    FILE *input = fopen(argv[2], "rb");
    assert(input);
    assert(fseek(input, 0, SEEK_END) == 0);
    long len = ftell(input);
    assert(len > 0);
    rewind(input);
    char *json = malloc((size_t)len);
    assert(json && fread(json, 1, (size_t)len, input) == (size_t)len);
    fclose(input);
    uint64_t count = strtoull(argv[3], NULL, 10);
    plsm_client_t *client = NULL;
    plsm_pool_t *writer = NULL, *pool = NULL;
    plsm_stream_t *reader = NULL;
    assert(plsm_client_new(argv[1], &client, NULL) == 0);
    assert(plsm_pool_open(client, "events", 0, &writer, NULL) == 0);
    assert(plsm_pool_open(client, "events", 0, &pool, NULL) == 0);
    assert(plsm_pool_follow(pool, NULL, &reader, NULL) == 0);
    uint64_t start = monotonic_ns();
    for (uint64_t seq = 1; seq <= count; seq++) {
        const plsm_message_t *written = NULL, *message = NULL;
        plsm_value_ref_t value = {0};
        plsm_view_value_t field = {0};
        assert(plsm_pool_feed(writer, PLSM_FEED_JSON, json, (size_t)len, NULL, &written, NULL) == 0);
        assert(plsm_message_seq(written) == seq);
        assert(plsm_stream_next_message(reader, 2000, &message, NULL) == 1);
        assert(plsm_message_seq(message) == seq);
        assert(plsm_value_get(plsm_message_data(message), (const uint8_t *)"value", 5, &value, NULL) == 0);
        assert(plsm_value_read(value, &field, NULL) == 0 && field.kind == 3 && field.integer == 21);
        plsm_message_release(message);
        plsm_message_release(written);
    }
    printf("%llu\n", (unsigned long long)(monotonic_ns() - start));
    plsm_stream_free(reader);
    plsm_pool_free(pool);
    plsm_pool_free(writer);
    plsm_client_free(client);
    free(json);
}
