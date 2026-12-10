#define PLS_INTERNAL_ABI
#include "plasmite.h"
int pls_internal_udp_client_open_pool(pls_udp_client_t *, const char *, const char *, pls_udp_pool_t **, pls_error_t **);
int pls_internal_udp_pool_feed_view(pls_udp_pool_t *, const pls_message_t *, bool, pls_error_t **);
typedef struct {
    int status;
    pls_error_t *error;
    pls_udp_event_t event;
    const pls_message_view_t *owner;
} pls_go_udp_next_t;
static inline pls_go_udp_next_t pls_go_udp_next(pls_udp_follow_t *follow,uint64_t wait) {
    pls_go_udp_next_t result={0};
    result.status=pls_udp_follow_next_view(follow,wait,&result.event,&result.owner,&result.error);
    return result;
}
static inline void pls_go_udp_event_destroy(pls_udp_event_t event) { pls_udp_event_free(&event); }
bool pls_go_udp_supports_async(void);
int pls_go_udp_start(pls_udp_follow_t *, uint64_t, void **, pls_error_t **);
void pls_go_udp_stop(void *);
