// The only C in Tack: runs a plugin in Wasmtime until it wants something, then hands control back.
// Every decision about what a plugin may do is made by the caller, in Blood.
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wasm.h>
#include <wasmtime.h>

enum { MEMORY = 64 << 20, TABLE = 10000 };
static const uint64_t FUEL = 2000000000;

// The call in flight keeps pointers to `entry`, `trap` and `error`, so a run never moves.
typedef struct {
    wasmtime_store_t *store;
    wasmtime_context_t *cx;
    wasmtime_instance_t instance;
    wasmtime_func_t entry;
    wasmtime_call_future_t *call;
    wasm_trap_t *trap;
    wasmtime_error_t *error;
    wasmtime_val_t *result;
    const uint8_t *ask;
    size_t ask_len;
    bool asking;
    uint8_t *reply;
    size_t reply_len;
} Run;

static pthread_once_t opened = PTHREAD_ONCE_INIT;
static wasm_engine_t *engine;
static wasmtime_linker_t *linker;

static void explain(wasmtime_error_t *error, const wasm_trap_t *trap, uint8_t *into, size_t room) {
    wasm_byte_vec_t text;
    if (error) wasmtime_error_message(error, &text);
    else if (trap) wasm_trap_message(trap, &text);
    else wasm_byte_vec_new(&text, 28, "it stopped without answering");
    memcpy(into, text.data, text.size < room ? text.size : room);
    wasm_byte_vec_delete(&text);
}

// The plugin's bytes at args[0], args[1] long, or NULL when any of them lie outside its memory.
static uint8_t *guest_bytes(wasmtime_caller_t *caller, const wasmtime_val_t *args, size_t *len) {
    wasmtime_extern_t memory;
    if (!wasmtime_caller_export_get(caller, "memory", 6, &memory)) return NULL;
    uint8_t *found = NULL;
    if (memory.kind == WASMTIME_EXTERN_MEMORY) {
        wasmtime_context_t *cx = wasmtime_caller_context(caller);
        uint64_t at = (uint32_t)args[0].of.i32, size = (uint32_t)args[1].of.i32;
        *len = size;
        if (at + size <= wasmtime_memory_data_size(cx, &memory.of.memory)) found = wasmtime_memory_data(cx, &memory.of.memory) + at;
    }
    wasmtime_extern_delete(&memory);
    return found;
}

static bool answered(void *env) {
    Run *run = env;
    if (run->asking) return false;
    run->result->kind = WASMTIME_I64;
    run->result->of.i64 = (int64_t)run->reply_len;
    return true;
}

// The plugin is suspended while `ask` is read, so its memory can neither move nor change.
static void on_reach(void *env, wasmtime_caller_t *caller, const wasmtime_val_t *args, size_t nargs, wasmtime_val_t *results,
                     size_t nresults, wasm_trap_t **trap, wasmtime_async_continuation_t *then) {
    (void)env, (void)nargs, (void)nresults;
    Run *run = wasmtime_context_get_data(wasmtime_caller_context(caller));
    run->result = results;
    // Needed even with a trap: Wasmtime 48 aborts the whole process without it, whatever its docs say.
    *then = (wasmtime_async_continuation_t){ answered, run, NULL };
    run->ask = guest_bytes(caller, args, &run->ask_len);
    if (run->ask) run->asking = true; else *trap = wasmtime_trap_new("out of bounds", 13);
}

static wasm_trap_t *on_take(void *env, wasmtime_caller_t *caller, const wasmtime_val_t *args, size_t nargs, wasmtime_val_t *results, size_t nresults) {
    (void)env, (void)nargs, (void)results, (void)nresults;
    Run *run = wasmtime_context_get_data(wasmtime_caller_context(caller));
    size_t room = 0;
    uint8_t *into = guest_bytes(caller, args, &room);
    if (!into || room != run->reply_len) return wasmtime_trap_new("out of bounds", 13);
    if (room) memcpy(into, run->reply, room);
    return NULL;
}

static wasm_functype_t *bytes_to(bool length) {
    wasm_valtype_t *in[2] = { wasm_valtype_new(WASM_I32), wasm_valtype_new(WASM_I32) }, *out[1] = { NULL };
    if (length) out[0] = wasm_valtype_new(WASM_I64);
    wasm_valtype_vec_t params, results;
    wasm_valtype_vec_new(&params, 2, in);
    wasm_valtype_vec_new(&results, length ? 1 : 0, out);
    return wasm_functype_new(&params, &results);
}

static void open_engine(void) {
    wasm_config_t *config = wasm_config_new();
    wasmtime_config_consume_fuel_set(config, true);
    wasmtime_config_wasm_threads_set(config, false);
    wasmtime_config_wasm_memory64_set(config, false);
    wasmtime_config_wasm_gc_set(config, false);
    wasmtime_config_wasm_function_references_set(config, false);
    wasmtime_config_wasm_relaxed_simd_set(config, false);
    engine = wasm_engine_new_with_config(config);
    linker = wasmtime_linker_new(engine);
    wasm_functype_t *reach = bytes_to(true), *take = bytes_to(false);
    wasmtime_error_t *error = wasmtime_linker_define_async_func(linker, "env", 3, "tack_reach", 10, reach, on_reach, NULL, NULL);
    if (!error) error = wasmtime_linker_define_func(linker, "env", 3, "tack_take", 9, take, on_take, NULL, NULL);
    wasm_functype_delete(reach);
    wasm_functype_delete(take);
    if (error) abort();
}

// Compiles a plugin and checks that it asks for nothing but our two imports.
// Returns 0 and fills `why` with a NUL-padded reason when it is refused.
uint64_t tack_load(const uint8_t *code, size_t len, uint8_t *why, size_t room) {
    wasmtime_module_t *module = NULL;
    wasmtime_instance_pre_t *ready = NULL;
    pthread_once(&opened, open_engine);
    wasmtime_error_t *error = wasmtime_module_new(engine, code, len, &module);
    if (!error) error = wasmtime_linker_instantiate_pre(linker, module, &ready);
    if (module) wasmtime_module_delete(module);
    if (!error) return (uintptr_t)ready;
    explain(error, NULL, why, room);
    wasmtime_error_delete(error);
    return 0;
}

// Runs what is not allowed to ask for anything yet. False when it asked, trapped or failed.
static bool finish(Run *run, wasmtime_call_future_t *call) {
    bool done = wasmtime_call_future_poll(call);
    wasmtime_call_future_delete(call);
    return done && !run->trap && !run->error;
}

static bool find(Run *run, const char *name, wasmtime_func_t *func) {
    wasmtime_extern_t item;
    if (!wasmtime_instance_export_get(run->cx, &run->instance, name, strlen(name), &item)) return false;
    bool is_func = item.kind == WASMTIME_EXTERN_FUNC;
    if (is_func) *func = item.of.func;
    wasmtime_extern_delete(&item);
    return is_func;
}

// A fresh instance for one call, told that the first reply is `size` long. A failure to start shows up at the first step.
uint64_t tack_start(uint64_t plugin, uint64_t size) {
    Run *run = calloc(1, sizeof *run);
    if (!run) abort();
    run->store = wasmtime_store_new(engine, run, NULL);
    run->cx = wasmtime_store_context(run->store);
    wasmtime_store_limiter(run->store, MEMORY, TABLE, 1, 1, 1);
    run->error = wasmtime_context_set_fuel(run->cx, FUEL);
    if (run->error) return (uintptr_t)run;
    const wasmtime_instance_pre_t *ready = (const wasmtime_instance_pre_t *)(uintptr_t)plugin;
    wasmtime_func_t setup;
    if (!finish(run, wasmtime_instance_pre_instantiate_async(ready, run->cx, &run->instance, &run->trap, &run->error))) return (uintptr_t)run;
    if (find(run, "__wasm_call_ctors", &setup)
        && !finish(run, wasmtime_func_call_async(run->cx, &setup, NULL, 0, NULL, 0, &run->trap, &run->error))) return (uintptr_t)run;
    if (find(run, "tack_call", &run->entry)) {
        const wasmtime_val_t arg = { .kind = WASMTIME_I64, .of.i64 = (int64_t)size };
        run->call = wasmtime_func_call_async(run->cx, &run->entry, &arg, 1, NULL, 0, &run->trap, &run->error);
    }
    return (uintptr_t)run;
}

// Gives the plugin `reply` and lets it go on. Returns the length of what it asks next, or -1 when it is over.
int64_t tack_step(uint64_t handle, const uint8_t *reply, size_t len) {
    Run *run = (Run *)(uintptr_t)handle;
    if (!run->call) return -1;
    free(run->reply);
    run->reply = malloc(len ? len : 1);
    if (!run->reply) abort();
    if (len) memcpy(run->reply, reply, len);
    run->reply_len = len;
    run->asking = false;
    bool over = wasmtime_call_future_poll(run->call);
    if (!over && run->asking) return (int64_t)run->ask_len;
    wasmtime_call_future_delete(run->call);
    run->call = NULL;
    return -1;
}

void tack_asked(uint64_t handle, uint8_t *into, size_t room) {
    const Run *run = (const Run *)(uintptr_t)handle;
    if (run->asking && room == run->ask_len && room) memcpy(into, run->ask, room);
}

// Why the plugin is over. `into` comes zeroed, so what is left of it ends the text.
void tack_why(uint64_t handle, uint8_t *into, size_t room) {
    const Run *run = (const Run *)(uintptr_t)handle;
    explain(run->error, run->trap, into, room);
}

void tack_stop(uint64_t handle) {
    Run *run = (Run *)(uintptr_t)handle;
    if (run->call) wasmtime_call_future_delete(run->call);
    if (run->trap) wasm_trap_delete(run->trap);
    if (run->error) wasmtime_error_delete(run->error);
    wasmtime_store_delete(run->store);
    free(run->reply);
    free(run);
}
