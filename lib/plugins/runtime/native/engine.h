// What each engine brings, so that one machine can run any of them. make.sh writes an engine.c for each, from glue.c.in.
#include "wasm-rt.h"

typedef uint32_t u32;
typedef int32_t s32;
typedef uint64_t u64;

struct w2c_tack;
struct w2c_wasi__snapshot__preview1;

struct tack_engine {
    const char *name;
    size_t size;
    void (*make)(void *engine, struct w2c_tack *tack, struct w2c_wasi__snapshot__preview1 *wasi);
    void (*free)(void *engine);
    wasm_rt_memory_t *(*memory)(void *engine);
    void (*start)(void *engine);
    u32 (*alloc)(void *engine, u32 n);
    u32 (*eval)(void *engine, u32 text, u32 n, u32 check);
};

void tack_engine_add(const struct tack_engine *engine);
