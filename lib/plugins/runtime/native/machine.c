// Runs an engine that was built to WebAssembly and turned into C. Each machine has a thread of its own, so that it can
// wait while tack answers its calls; the two take turns.
#include <pthread.h>
#include <stdio.h>
#include <sys/random.h>
#include <time.h>
#include <unistd.h>
#include "engine.h"
#include "wasm-rt-exceptions.h"
#include "wasm-rt-impl.h"

enum { DONE, FAILED, CALLS };
enum { RUN, CHECK, REPLY, REFUSE };

struct w2c_tack {
    pthread_t thread;
    pthread_mutex_t lock;
    pthread_cond_t turn;
    int guest, stop, dead, how, kind;
    char *text, why[64];
    size_t n;
    int64_t steps;
    wasm_rt_memory_t *mem;
    const struct tack_engine *engine;
    void *instance;
};

static const struct tack_engine *engines[4];

void tack_engine_add(const struct tack_engine *engine) {
    for (int i = 0; i < 4; i++) if (!engines[i]) { engines[i] = engine; return; }
}

struct w2c_wasi__snapshot__preview1 { int none; };
static struct w2c_wasi__snapshot__preview1 wasi;
_Thread_local int64_t tack_steps = INT64_MAX;
static _Thread_local struct w2c_tack *self;

void tack_no_steps(void) {
    snprintf(self->why, sizeof self->why, "it took more than %lld steps", (long long)self->steps);
    wasm_rt_trap(WASM_RT_TRAP_EXHAUSTION);
}

// Hands the turn to the guest or back, and waits for it to come back.
static void pass(struct w2c_tack *m, int guest) {
    m->guest = guest;
    pthread_cond_broadcast(&m->turn);
    while (m->guest == guest) pthread_cond_wait(&m->turn, &m->lock);
}

static void keep(struct w2c_tack *m, const void *text, size_t n) {
    free(m->text);
    m->text = malloc(n + 1);
    m->n = m->text ? n : 0;
    if (m->text) memcpy(m->text, text, n);
}

// The guest's memory from `at`, if `n` bytes fit there.
static uint8_t *at(struct w2c_tack *m, uint32_t at, uint64_t n) {
    if (at + n > m->mem->size) wasm_rt_trap(WASM_RT_TRAP_OOB);
    return m->mem->data + at;
}

void w2c_tack_begin(struct w2c_tack *m) { tack_steps = m->steps; }

void w2c_tack_said(struct w2c_tack *m, u32 text, u32 n) { keep(m, at(m, text, n), n); }

s32 w2c_tack_call(struct w2c_tack *m, u32 text, u32 n) {
    keep(m, at(m, text, n), n);
    m->kind = CALLS;
    pass(m, 0);
    if (m->stop) wasm_rt_trap(WASM_RT_TRAP_UNREACHABLE);
    return m->how == REPLY ? (s32)m->n : -(s32)m->n - 1;
}

void w2c_tack_take(struct w2c_tack *m, u32 to) { memcpy(at(m, to, m->n), m->text, m->n); }

static void serve(struct w2c_tack *m) {
    const struct tack_engine *e = m->engine;
    e->make(m->instance, m, &wasi);
    m->mem = e->memory(m->instance);
    e->start(m->instance);
    for (;;) {
        pass(m, 0);
        if (m->stop) return;
        u32 text = e->alloc(m->instance, m->n + 1);
        if (!text) wasm_rt_trap(WASM_RT_TRAP_OOB);
        memcpy(at(m, text, m->n + 1), m->text, m->n);
        m->mem->data[text + m->n] = 0;
        size_t n = m->n;
        keep(m, "", 0);
        m->kind = e->eval(m->instance, text, n, m->how == CHECK) ? FAILED : DONE;
        if (m->kind == DONE) keep(m, "", 0);
    }
}

static void *start(void *arg) {
    struct w2c_tack *m = self = arg;
    wasm_rt_init_thread();
    pthread_mutex_lock(&m->lock);
    wasm_rt_trap_t trap = wasm_rt_impl_try();
    if (!trap) serve(m);
    else if (!m->why[0]) snprintf(m->why, sizeof m->why, "it failed: %s", wasm_rt_strerror(trap));
    m->dead = 1;
    m->guest = 0;
    pthread_cond_broadcast(&m->turn);
    pthread_mutex_unlock(&m->lock);
    return 0;
}

static pthread_once_t once = PTHREAD_ONCE_INIT;

void tack_engines(void);

static void init(void) {
    wasm_rt_init();
    tack_engines();
}

// A machine for the engine named `name`, or 0 when the program has no such engine.
uint64_t tack_open(const uint8_t *name, size_t n, uint64_t steps) {
    pthread_once(&once, init);
    const struct tack_engine *e = 0;
    for (int i = 0; i < 4 && engines[i]; i++)
        if (strlen(engines[i]->name) == n && !memcmp(engines[i]->name, name, n)) e = engines[i];
    struct w2c_tack *m = e ? calloc(1, sizeof *m) : 0;
    pthread_attr_t attr;
    if (m) m->instance = calloc(1, e->size);
    if (!m || !m->instance || pthread_attr_init(&attr)) return m ? free(m->instance) : (void)0, free(m), 0;
    m->engine = e;
    m->steps = (int64_t)steps;
    pthread_mutex_init(&m->lock, 0);
    pthread_cond_init(&m->turn, 0);
    pthread_attr_setstacksize(&attr, (size_t)256 << 20);
    pthread_mutex_lock(&m->lock);
    m->guest = 1;
    int wrong = pthread_create(&m->thread, &attr, start, m);
    while (!wrong && m->guest) pthread_cond_wait(&m->turn, &m->lock);
    pthread_mutex_unlock(&m->lock);
    pthread_attr_destroy(&attr);
    return wrong ? free(m->instance), free(m), 0 : (uint64_t)(uintptr_t)m;
}

// Runs a text, checks it, or answers the call that the guest waits on, then says what the guest did: DONE, FAILED, or
// CALLS, with what it said.
uint64_t tack_run(uint64_t machine, uint64_t how, const uint8_t *text, size_t n) {
    struct w2c_tack *m = (struct w2c_tack *)(uintptr_t)machine;
    pthread_mutex_lock(&m->lock);
    keep(m, text, n);
    m->how = (int)how;
    if (!m->dead) pass(m, 1);
    if (m->dead) keep(m, m->why, strlen(m->why));
    int kind = m->dead ? FAILED : m->kind;
    pthread_mutex_unlock(&m->lock);
    return kind;
}

uint64_t tack_size(uint64_t machine) { return ((struct w2c_tack *)(uintptr_t)machine)->n; }

void tack_take(uint64_t machine, uint8_t *to, size_t n) {
    struct w2c_tack *m = (struct w2c_tack *)(uintptr_t)machine;
    memcpy(to, m->text, n < m->n ? n : m->n);
}

void tack_close(uint64_t machine) {
    struct w2c_tack *m = (struct w2c_tack *)(uintptr_t)machine;
    pthread_mutex_lock(&m->lock);
    m->stop = 1;
    if (!m->dead) pass(m, 1);
    pthread_mutex_unlock(&m->lock);
    pthread_join(m->thread, 0);
    if (m->mem) m->engine->free(m->instance);
    free(m->instance);
    free(m->text);
    free(m);
}

#define W struct w2c_wasi__snapshot__preview1 *w
u32 w2c_wasi__snapshot__preview1_clock_time_get(W, u32 id, u64 precision, u32 to) {
    struct timespec t;
    clock_gettime(id ? CLOCK_MONOTONIC : CLOCK_REALTIME, &t);
    u64 ns = (u64)t.tv_sec * 1000000000u + (u64)t.tv_nsec;
    memcpy(at(self, to, 8), &ns, 8);
    return 0;
}
u32 w2c_wasi__snapshot__preview1_random_get(W, u32 to, u32 n) {
    uint8_t *p = at(self, to, n);
    for (u32 i = 0; i < n; i += 256) getentropy(p + i, n - i < 256 ? n - i : 256);
    return 0;
}
u32 w2c_wasi__snapshot__preview1_environ_sizes_get(W, u32 count, u32 size) {
    memset(at(self, count, 4), 0, 4);
    memset(at(self, size, 4), 0, 4);
    return 0;
}
u32 w2c_wasi__snapshot__preview1_environ_get(W, u32 a, u32 b) { return 0; }
u32 w2c_wasi__snapshot__preview1_fd_write(W, u32 fd, u32 iovs, u32 count, u32 written) {
    u32 all = 0;
    for (u32 i = 0; i < count; i++) all += *(u32 *)at(self, iovs + i * 8 + 4, 4);
    memcpy(at(self, written, 4), &all, 4);
    return 0;
}
u32 w2c_wasi__snapshot__preview1_fd_close(W, u32 fd) { return 8; }
u32 w2c_wasi__snapshot__preview1_fd_fdstat_get(W, u32 fd, u32 to) { return 8; }
u32 w2c_wasi__snapshot__preview1_fd_seek(W, u32 fd, u64 offset, u32 whence, u32 to) { return 8; }
void w2c_wasi__snapshot__preview1_proc_exit(W, u32 code) { wasm_rt_trap(WASM_RT_TRAP_UNREACHABLE); }
