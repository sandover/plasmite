#include "events.h"

#if defined(_WIN32)
#include <windows.h>
#define PLS_LOOKUP(name) GetProcAddress(GetModuleHandleW(L"plasmite2.dll"), name)
#else
#include <dlfcn.h>
#define PLS_LOOKUP(name) dlsym(RTLD_DEFAULT, name)
#endif

typedef struct {
    pls_udp_event_t event;
    const pls_message_view_t *owner;
} pls_udp_event_result_t;

extern void plsGoUdpEvent(uint64_t, pls_go_udp_next_t *);

static void complete(uint64_t token, int status, const void *value, pls_error_t *error) {
    pls_go_udp_next_t result = {0};
    result.status = status;
    result.error = error;
    if (status == 7) {
        const pls_udp_event_result_t *event = value;
        result.status = 1;
        result.event = event->event;
        result.owner = event->owner;
    }
    plsGoUdpEvent(token, &result);
}

bool pls_go_udp_supports_async(void) {
    return PLS_LOOKUP("pls_internal_async_udp_event") && PLS_LOOKUP("pls_internal_async_job_free");
}

int pls_go_udp_start(pls_udp_follow_t *follow, uint64_t token, void **job, pls_error_t **error) {
    typedef void (*report_fn)(uint64_t, int, const void *, pls_error_t *);
    typedef int (*start_fn)(const pls_udp_follow_t *, uint64_t, uint64_t, report_fn, void **, pls_error_t **);
    start_fn start = (start_fn)PLS_LOOKUP("pls_internal_async_udp_event");
    return start(follow, PLS_WAIT_FOREVER, token, complete, job, error);
}

void pls_go_udp_stop(void *job) {
    typedef void (*free_fn)(void *);
    free_fn stop = (free_fn)PLS_LOOKUP("pls_internal_async_job_free");
    stop(job);
}
