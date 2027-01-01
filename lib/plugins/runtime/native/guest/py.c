// The Python side: MicroPython with one more function, tack_host, that calls tack.
#include "py/compile.h"
#include "py/gc.h"
#include "py/mperrno.h"
#include "py/runtime.h"
#include "py/stackctrl.h"
#include "guest.h"

static size_t held;
static int ready, pending;

// More heap for MicroPython, up to what it may hold.
size_t gc_get_max_new_split(void) { return TACK_MEMORY > held ? TACK_MEMORY - held : 0; }
void *tack_heap(size_t n) {
    held += n;
    return malloc(n);
}

// Pointers that WebAssembly keeps outside its memory cannot be found, so collecting waits until no Python runs.
void gc_collect(void) { pending = 1; }

void nlr_jump_fail(void *val) { abort(); }

// A script reaches no files.
static mp_obj_t no_open(size_t n, const mp_obj_t *args, mp_map_t *kw) { mp_raise_OSError(MP_EPERM); }
MP_DEFINE_CONST_FUN_OBJ_KW(mp_builtin_open_obj, 1, no_open);

static mp_obj_t host(mp_obj_t arg) {
    size_t n;
    const char *text = mp_obj_str_get_data(arg, &n);
    int32_t got = tack_call(text, n);
    size_t len = got < 0 ? (size_t)(-(int64_t)got - 1) : (size_t)got;
    vstr_t reply;
    vstr_init_len(&reply, len);
    tack_take(reply.buf);
    mp_obj_t v = mp_obj_new_str_from_vstr(&reply);
    if (got < 0) mp_raise_msg_varg(&mp_type_RuntimeError, MP_ERROR_TEXT("%s"), mp_obj_str_get_str(v));
    return v;
}
static MP_DEFINE_CONST_FUN_OBJ_1(host_obj, host);

// Says why it failed, as Python prints it.
static void failed(mp_obj_t e) {
    vstr_t said;
    mp_print_t print;
    vstr_init_print(&said, 64, &print);
    mp_obj_print_exception(&print, e);
    tack_said(said.buf, said.len);
    vstr_clear(&said);
}

// Runs a text, or with `check` only compiles it. Returns 1 when it failed.
TACK_EXPORT("tack_eval") int tack_eval(char *text, size_t n, int check) {
    if (!ready) {
        int top;
        mp_stack_set_top(&top);
        mp_stack_set_limit(TACK_STACK);
        void *heap = tack_heap(65536);
        gc_init(heap, (char *)heap + 65536);
        mp_init();
        mp_store_global(MP_QSTR_tack_host, MP_OBJ_FROM_PTR(&host_obj));
        ready = 1;
        tack_begin();
    }
    int wrong = 0;
    nlr_buf_t nlr;
    if (nlr_push(&nlr) == 0) {
        qstr name = qstr_from_str("<script>");
        mp_parse_tree_t tree = mp_parse(mp_lexer_new_from_str_len(name, text, n, 0), MP_PARSE_FILE_INPUT);
        mp_obj_t f = mp_compile(&tree, name, false);
        if (!check) mp_call_function_0(f);
        nlr_pop();
    } else {
        failed(MP_OBJ_FROM_PTR(nlr.ret_val));
        wrong = 1;
    }
    free(text);
    if (pending) {
        pending = 0;
        gc_collect_start();
        gc_collect_end();
    }
    return wrong;
}
