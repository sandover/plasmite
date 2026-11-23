#ifndef PLASMITE_C_DRIVER_API_H
#define PLASMITE_C_DRIVER_API_H

#include <stdbool.h>
#include <stdint.h>

#include "plasmite.h"

#ifdef PLASMITE_DRIVER_V1_3
typedef plsm_client_t client_t;
typedef plsm_pool_t pool_t;
typedef plsm_stream_t reader_t;
#else
typedef pls_client_t client_t;
typedef pls_pool_t pool_t;
typedef pls_reader_t reader_t;
#endif

void print_driver_version(void);
int open_pool(const char *path, client_t **client, pool_t **pool);
void close_pool(client_t *client, pool_t *pool);
int feed(pool_t *pool, const char *json, bool flush, uint64_t *seq);
int follow(pool_t *pool, reader_t **reader);
void close_reader(reader_t *reader);

typedef enum {
    STREAM_ERROR = -2,
    INVALID_FIXTURE = -1,
    END_MARKER = 0,
    VERIFIED_MESSAGE = 1,
} receive_result;

receive_result receive(reader_t *reader, uint64_t *seq, uint64_t *id);
#endif
