#define _POSIX_C_SOURCE 200809L
#include "c_driver_api.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <process.h>
#include <windows.h>
#else
#include <pthread.h>
#include <time.h>
#endif

#define NS_PER_SECOND UINT64_C(1000000000)
#define QUEUE_DEPTH 1024

#ifdef _WIN32
typedef SRWLOCK schedule_lock;
typedef CONDITION_VARIABLE schedule_signal;
typedef HANDLE schedule_thread;
#define LOCK_INITIALIZER SRWLOCK_INIT
#define SIGNAL_INITIALIZER CONDITION_VARIABLE_INIT
#define lock_queue AcquireSRWLockExclusive
#define unlock_queue ReleaseSRWLockExclusive
#define wake_queue WakeConditionVariable
#define wait_queue(signal, lock) SleepConditionVariableSRW((signal), (lock), INFINITE, 0)
#define THREAD_RETURN unsigned __stdcall
#define THREAD_FINISHED 0
#else
typedef pthread_mutex_t schedule_lock;
typedef pthread_cond_t schedule_signal;
typedef pthread_t schedule_thread;
#define LOCK_INITIALIZER PTHREAD_MUTEX_INITIALIZER
#define SIGNAL_INITIALIZER PTHREAD_COND_INITIALIZER
#define lock_queue pthread_mutex_lock
#define unlock_queue pthread_mutex_unlock
#define wake_queue pthread_cond_signal
#define wait_queue pthread_cond_wait
#define THREAD_RETURN void *
#define THREAD_FINISHED NULL
#endif

typedef struct {
    uint64_t epoch_ns;
    uint64_t ticks_ns;
#ifdef _WIN32
    uint64_t ticks_per_second;
    HANDLE timer;
#endif
} clock_anchor;

#ifdef _WIN32
static void windows_clock_error(const char *op) {
    fprintf(stderr, "%s failed: %lu\n", op, GetLastError());
    exit(EXIT_FAILURE);
}

static uint64_t monotonic_ns(const clock_anchor *clock) {
    LARGE_INTEGER counter;
    if (!QueryPerformanceCounter(&counter)) windows_clock_error("QueryPerformanceCounter");
    uint64_t ticks = (uint64_t)counter.QuadPart;
    uint64_t rate = clock->ticks_per_second;
    return (ticks / rate) * NS_PER_SECOND + ((ticks % rate) * NS_PER_SECOND) / rate;
}

static void start_clock(clock_anchor *clock, bool writing) {
    LARGE_INTEGER frequency;
    FILETIME wall;
    if (!QueryPerformanceFrequency(&frequency)) windows_clock_error("QueryPerformanceFrequency");
    clock->ticks_per_second = (uint64_t)frequency.QuadPart;
    clock->ticks_ns = monotonic_ns(clock);
    GetSystemTimePreciseAsFileTime(&wall);
    uint64_t windows_ticks = ((uint64_t)wall.dwHighDateTime << 32) | wall.dwLowDateTime;
    clock->epoch_ns = (windows_ticks - UINT64_C(116444736000000000)) * 100;
    if (writing) {
        clock->timer = CreateWaitableTimerExW(NULL, NULL, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                             TIMER_MODIFY_STATE | SYNCHRONIZE);
        if (!clock->timer) windows_clock_error("CreateWaitableTimerExW");
    }
}

static void sleep_ns(clock_anchor *clock, uint64_t ns) {
    LARGE_INTEGER interval = {.QuadPart = -(LONGLONG)(ns / 100)};
    if (!SetWaitableTimer(clock->timer, &interval, 0, NULL, NULL, FALSE))
        windows_clock_error("SetWaitableTimer");
    if (WaitForSingleObject(clock->timer, INFINITE) != WAIT_OBJECT_0)
        windows_clock_error("WaitForSingleObject");
}
#else
static uint64_t clock_ns(clockid_t kind) {
    struct timespec stamp;
    if (clock_gettime(kind, &stamp)) {
        perror("clock_gettime");
        exit(EXIT_FAILURE);
    }
    return (uint64_t)stamp.tv_sec * NS_PER_SECOND + (uint64_t)stamp.tv_nsec;
}

static uint64_t monotonic_ns(const clock_anchor *clock) {
    (void)clock;
    return clock_ns(CLOCK_MONOTONIC);
}

static void start_clock(clock_anchor *clock, bool writing) {
    (void)writing;
    clock->ticks_ns = monotonic_ns(clock);
    clock->epoch_ns = clock_ns(CLOCK_REALTIME);
}

static void sleep_ns(clock_anchor *clock, uint64_t ns) {
    (void)clock;
    struct timespec pause = {(time_t)(ns / NS_PER_SECOND), (long)(ns % NS_PER_SECOND)};
    nanosleep(&pause, NULL);
}
#endif

static uint64_t now(clock_anchor *clock) {
    return clock->epoch_ns + (monotonic_ns(clock) - clock->ticks_ns);
}

static void wait_for(clock_anchor *clock, uint64_t due) {
    uint64_t current;
    while ((current = now(clock)) < due) {
        uint64_t delay = due - current;
        if (delay > 60000) sleep_ns(clock, delay - 50000);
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
    schedule_lock lock;
    schedule_signal ready;
    size_t queue[QUEUE_DEPTH];
    size_t head, len;
    bool done;
    bool aborted;
} schedule;

static uint64_t identifier(schedule *plan, size_t index) {
    return plan->first + plan->stride * index;
}

static THREAD_RETURN dispatch(void *argument) {
    schedule *plan = argument;
    for (size_t index = 0; index < plan->count; index++) {
        write_event *event = &plan->events[index];
        event->due = plan->epoch + (identifier(plan, index) * NS_PER_SECOND) / plan->rate;
        wait_for(plan->clock, event->due);
        event->queued = now(plan->clock);
        lock_queue(&plan->lock);
        if (plan->aborted) {
            unlock_queue(&plan->lock);
            break;
        }
        if (plan->len < QUEUE_DEPTH) {
            plan->queue[(plan->head + plan->len) % QUEUE_DEPTH] = index;
            plan->len++;
            event->admitted = true;
            wake_queue(&plan->ready);
        }
        unlock_queue(&plan->lock);
    }
    lock_queue(&plan->lock);
    plan->done = true;
    wake_queue(&plan->ready);
    unlock_queue(&plan->lock);
    return THREAD_FINISHED;
}

static write_event *next_due(schedule *plan, size_t *index) {
    lock_queue(&plan->lock);
    while (!plan->len && !plan->done) wait_queue(&plan->ready, &plan->lock);
    bool pending = plan->len > 0;
    if (pending) {
        *index = plan->queue[plan->head];
        plan->head = (plan->head + 1) % QUEUE_DEPTH;
        plan->len--;
    }
    unlock_queue(&plan->lock);
    return pending ? &plan->events[*index] : NULL;
}

static bool start_scheduler(schedule_thread *scheduler, schedule *plan) {
#ifdef _WIN32
    *scheduler = (HANDLE)_beginthreadex(NULL, 0, dispatch, plan, 0, NULL);
    return *scheduler != NULL;
#else
    return pthread_create(scheduler, NULL, dispatch, plan) == 0;
#endif
}

static void join_scheduler(schedule_thread scheduler) {
#ifdef _WIN32
    if (WaitForSingleObject(scheduler, INFINITE) != WAIT_OBJECT_0)
        windows_clock_error("joining scheduler");
    CloseHandle(scheduler);
#else
    pthread_join(scheduler, NULL);
#endif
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
                      FILE *trace, char **args, benchmark_fixture *fixture) {
    schedule plan = {.clock = clock, .first = int_arg(args[0]), .stride = int_arg(args[1]),
                     .rate = int_arg(args[2]), .lock = LOCK_INITIALIZER,
                     .ready = SIGNAL_INITIALIZER};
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

    schedule_thread scheduler;
    if (!start_scheduler(&scheduler, &plan)) goto done;
    status = 0;
    bool flush = !strcmp(args[4], "flush");
    size_t index;
    write_event *event;
    while ((event = next_due(&plan, &index))) {
        event->began = now(clock);
        status = feed_fixture(pool, fixture, identifier(&plan, index), flush, &event->seq);
        event->returned = now(clock);
        if (status) {
            lock_queue(&plan.lock);
            plan.aborted = true;
            unlock_queue(&plan.lock);
            break;
        }
    }
    join_scheduler(scheduler);
    if (!status) write_trace(&plan, trace);

done:
#ifndef _WIN32
    pthread_cond_destroy(&plan.ready);
    pthread_mutex_destroy(&plan.lock);
#endif
    free(plan.events);
    return status;
}

typedef struct { uint64_t id, seq, checked; } read_event;

static int read_work(pool_t *pool, clock_anchor *clock, const char *ready,
                     FILE *trace, uint64_t expected, const benchmark_fixture *fixture) {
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
        result = receive(reader, fixture, &seq, &id);
        if (result == UNMEASURED_MESSAGE) continue;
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

    clock_anchor clock = {0};
    start_clock(&clock, writing);
    client_t *client = NULL;
    pool_t *pool = NULL;
    benchmark_fixture fixture = {0};
    int status = -1;
    if (open_pool(argv[2], &client, &pool)) goto done;
    if (finishing) {
        uint64_t ignored;
        status = feed(pool, "{\"end\":true}", false, &ignored);
    } else {
        if (open_fixture(&fixture, writing)) {
            fputs("could not prepare the benchmark fixture\n", stderr);
            goto done;
        }
        FILE *trace = fopen(argv[4], "wb");
        if (!trace) {
            perror("opening the benchmark output");
            goto done;
        }
        status = writing ? write_work(pool, &clock, argv[3], trace, &argv[5], &fixture)
                         : read_work(pool, &clock, argv[3], trace, int_arg(argv[5]), &fixture);
        if (ferror(trace)) status = -1;
        if (fclose(trace)) status = -1;
    }

done:
#ifdef _WIN32
    if (clock.timer) CloseHandle(clock.timer);
#endif
    close_fixture(&fixture);
    close_pool(client, pool);
    return status ? EXIT_FAILURE : EXIT_SUCCESS;
}
