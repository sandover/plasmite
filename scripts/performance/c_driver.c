#define _POSIX_C_SOURCE 200809L
#include "c_driver_api.h"

#include <inttypes.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define NS_PER_SECOND UINT64_C(1000000000)
#define QUEUE_DEPTH 1024

typedef struct {
    uint64_t epoch_ns;
    uint64_t ticks_ns;
} clock_anchor;

static uint64_t clock_ns(clockid_t kind) {
    struct timespec stamp;
    if (clock_gettime(kind, &stamp)) {
        perror("clock_gettime");
        exit(EXIT_FAILURE);
    }
    return (uint64_t)stamp.tv_sec * NS_PER_SECOND + (uint64_t)stamp.tv_nsec;
}

static uint64_t now(clock_anchor *clock) {
    return clock->epoch_ns + (clock_ns(CLOCK_MONOTONIC) - clock->ticks_ns);
}

static void wait_for(clock_anchor *clock, uint64_t due) {
    uint64_t current;
    while ((current = now(clock)) < due) {
        uint64_t delay = due - current;
        if (delay > 60000) {
            uint64_t sleep_ns = delay - 50000;
            struct timespec pause = {(time_t)(sleep_ns / NS_PER_SECOND),
                                     (long)(sleep_ns % NS_PER_SECOND)};
            nanosleep(&pause, NULL);
        }
    }
}

typedef struct {
    uint64_t due, queued, seq, began, returned;
    bool admitted;
} write_event;

typedef struct {
    clock_anchor *clock;
    write_event *events;
    uint64_t epoch, first, stride, rate, count;
    pthread_mutex_t lock;
    pthread_cond_t ready;
    size_t queue[QUEUE_DEPTH];
    size_t head, len;
    bool done;
    bool aborted;
} schedule;

static uint64_t identifier(schedule *plan, size_t index) {
    return plan->first + plan->stride * index;
}

static void *dispatch(void *argument) {
    schedule *plan = argument;
    for (size_t index = 0; index < plan->count; index++) {
        write_event *event = &plan->events[index];
        event->due = plan->epoch + (identifier(plan, index) * NS_PER_SECOND) / plan->rate;
        wait_for(plan->clock, event->due);
        event->queued = now(plan->clock);
        pthread_mutex_lock(&plan->lock);
        if (plan->aborted) {
            pthread_mutex_unlock(&plan->lock);
            break;
        }
        if (plan->len < QUEUE_DEPTH) {
            plan->queue[(plan->head + plan->len) % QUEUE_DEPTH] = index;
            plan->len++;
            event->admitted = true;
            pthread_cond_signal(&plan->ready);
        }
        pthread_mutex_unlock(&plan->lock);
    }
    pthread_mutex_lock(&plan->lock);
    plan->done = true;
    pthread_cond_signal(&plan->ready);
    pthread_mutex_unlock(&plan->lock);
    return NULL;
}

static write_event *next_due(schedule *plan, size_t *index) {
    pthread_mutex_lock(&plan->lock);
    while (!plan->len && !plan->done) pthread_cond_wait(&plan->ready, &plan->lock);
    bool pending = plan->len > 0;
    if (pending) {
        *index = plan->queue[plan->head];
        plan->head = (plan->head + 1) % QUEUE_DEPTH;
        plan->len--;
    }
    pthread_mutex_unlock(&plan->lock);
    return pending ? &plan->events[*index] : NULL;
}

static int mark_ready(const char *path) {
    FILE *ready = fopen(path, "wb");
    return ready ? fclose(ready) : -1;
}

static uint64_t int_arg(const char *text) {
    char *end;
    uint64_t value = strtoull(text, &end, 10);
    if (end == text || *end || *text == '-') {
        fprintf(stderr, "bad integer argument: %s\n", text);
        exit(EXIT_FAILURE);
    }
    return value;
}

static void write_trace(schedule *plan, FILE *trace) {
    fputs("{\"scheduled\":[", trace);
    for (size_t i = 0; i < plan->count; i++) {
        write_event *event = &plan->events[i];
        fprintf(trace, "%s[%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%s]", i ? "," : "",
                identifier(plan, i), event->due, event->queued, event->admitted ? "true" : "false");
    }
    fputs("],\"written\":[", trace);
    bool first = true;
    for (size_t i = 0; i < plan->count; i++) {
        write_event *event = &plan->events[i];
        if (!event->admitted) continue;
        fprintf(trace, "%s[%" PRIu64 ",%" PRIu64 ",%" PRIu64 ",%" PRIu64 "]", first ? "" : ",",
                identifier(plan, i), event->seq, event->began, event->returned);
        first = false;
    }
    fputs("]}\n", trace);
}

static int write_work(pool_t *pool, clock_anchor *clock, const char *ready,
                      FILE *trace, char **args) {
    schedule plan = {.clock = clock, .first = int_arg(args[0]), .stride = int_arg(args[1]),
                     .rate = int_arg(args[2]), .lock = PTHREAD_MUTEX_INITIALIZER,
                     .ready = PTHREAD_COND_INITIALIZER};
    uint64_t seconds = int_arg(args[3]);
    if (!seconds || !plan.rate || plan.rate > 10000000 / seconds ||
        !plan.stride || plan.first >= plan.stride)
        return -1;
    uint64_t total = plan.rate * seconds;
    plan.count = total > plan.first ? 1 + (total - plan.first - 1) / plan.stride : 0;
    if (plan.count) {
        plan.events = calloc(plan.count, sizeof(*plan.events));
        if (!plan.events) return -1;
    }
    int status = -1;
    if (mark_ready(ready) || scanf("%" SCNu64, &plan.epoch) != 1) goto done;

    pthread_t scheduler;
    if (pthread_create(&scheduler, NULL, dispatch, &plan)) goto done;
    status = 0;
    bool flush = !strcmp(args[4], "flush");
    size_t index;
    write_event *event;
    while ((event = next_due(&plan, &index))) {
        event->began = now(clock);
        char json[128];
        snprintf(json, sizeof(json), "{\"device\":\"roof\",\"id\":%" PRIu64 ",\"reading\":21}",
                 identifier(&plan, index));
        status = feed(pool, json, flush, &event->seq);
        event->returned = now(clock);
        if (status) {
            pthread_mutex_lock(&plan.lock);
            plan.aborted = true;
            pthread_mutex_unlock(&plan.lock);
            break;
        }
    }
    pthread_join(scheduler, NULL);
    if (!status) write_trace(&plan, trace);

done:
    pthread_cond_destroy(&plan.ready);
    pthread_mutex_destroy(&plan.lock);
    free(plan.events);
    return status;
}

typedef struct { uint64_t id, seq, checked; } read_event;

static int read_work(pool_t *pool, clock_anchor *clock, const char *ready,
                     FILE *trace, uint64_t expected) {
    if (!expected || expected > 10000000) return -1;
    read_event *events = malloc((size_t)expected * sizeof(*events));
    if (!events) return -1;
    reader_t *reader = NULL;
    int status = -1;
    if (follow(pool, &reader) || mark_ready(ready)) goto done;

    uint64_t count = 0;
    receive_result result;
    for (;;) {
        uint64_t seq = 0, id = 0;
        result = receive(reader, &seq, &id);
        if (result != VERIFIED_MESSAGE) break;
        if (count == expected) goto done;
        events[count++] = (read_event){id, seq, now(clock)};
    }
    if (result == INVALID_FIXTURE) {
        fputs("C reader saw unexpected benchmark data\n", stderr);
        goto done;
    }
    fputs("{\"verified\":[", trace);
    for (uint64_t i = 0; i < count; i++) {
        read_event event = events[i];
        fprintf(trace, "%s[%" PRIu64 ",%" PRIu64 ",%" PRIu64 "]", i ? "," : "",
                event.id, event.seq, event.checked);
    }
    fprintf(trace, "],\"error\":\"%s\"}\n", result == STREAM_ERROR ? "C reader failed" : "");
    status = 0;

done:
    close_reader(reader);
    free(events);
    return status;
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "--version")) {
        print_driver_version();
        return 0;
    }
    bool writing = argc == 10 && !strcmp(argv[1], "write");
    bool reading = argc == 6 && !strcmp(argv[1], "read");
    bool finishing = argc == 3 && !strcmp(argv[1], "finish");
    if (!writing && !reading && !finishing) {
        fputs("expected a local benchmark worker invocation\n", stderr);
        return EXIT_FAILURE;
    }

    clock_anchor clock;
    clock.ticks_ns = clock_ns(CLOCK_MONOTONIC);
    clock.epoch_ns = clock_ns(CLOCK_REALTIME);
    client_t *client = NULL;
    pool_t *pool = NULL;
    int status = -1;
    if (open_pool(argv[2], &client, &pool)) goto done;
    if (finishing) {
        uint64_t ignored;
        status = feed(pool, "{\"end\":true}", false, &ignored);
    } else {
        FILE *trace = fopen(argv[4], "wb");
        if (!trace) {
            perror("opening the benchmark output");
            goto done;
        }
        status = writing ? write_work(pool, &clock, argv[3], trace, &argv[5])
                         : read_work(pool, &clock, argv[3], trace, int_arg(argv[5]));
        if (ferror(trace)) status = -1;
        if (fclose(trace)) status = -1;
    }

done:
    close_pool(client, pool);
    return status ? EXIT_FAILURE : EXIT_SUCCESS;
}
