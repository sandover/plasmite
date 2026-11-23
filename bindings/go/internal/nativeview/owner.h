#include "plasmite.h"
typedef struct {
    const uint8_t *bytes;
    size_t len, data_node, meta_node, duplicate_count;
    uint64_t seq, timestamp_ns;
} pls_go_owned_info_t;
pls_go_owned_info_t pls_go_view_info(const pls_message_view_t *owner);
size_t pls_go_view_duplicates(const pls_message_view_t *owner, size_t *out, size_t capacity);
