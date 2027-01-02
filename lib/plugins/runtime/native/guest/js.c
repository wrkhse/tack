// The JavaScript side: QuickJS with one more function, tack_host, that calls tack.
#include "quickjs.h"
#include "guest.h"

static JSContext *ctx;

// Says why it failed, with where if it was thrown.
static int failed(JSContext *c) {
    JSValue e = JS_GetException(c);
    JSValue stack = JS_GetPropertyStr(c, e, "stack");
    size_t n = 0, m = 0;
    const char *head = JS_ToCStringLen(c, &n, e);
    const char *where = JS_IsString(stack) ? JS_ToCStringLen(c, &m, stack) : 0;
    char *both = head ? malloc(n + m + 1) : 0;
    if (both) {
        memcpy(both, head, n);
        both[n] = '\n';
        if (where) memcpy(both + n + 1, where, m);
    }
    tack_said(both ? both : "out of memory", both ? n + (where ? m + 1 : 0) : 13);
    free(both);
    JS_FreeCString(c, head);
    JS_FreeCString(c, where);
    JS_FreeValue(c, stack);
    JS_FreeValue(c, e);
    return 1;
}

static JSValue host(JSContext *c, JSValueConst this, int argc, JSValueConst *argv) {
    size_t n = 0;
    const char *text = JS_ToCStringLen(c, &n, argv[0]);
    if (!text) return JS_EXCEPTION;
    int32_t got = tack_call(text, n);
    JS_FreeCString(c, text);
    size_t len = got < 0 ? (size_t)(-(int64_t)got - 1) : (size_t)got;
    char *reply = malloc(len + 1);
    if (!reply) return JS_ThrowOutOfMemory(c);
    tack_take(reply);
    JSValue v = got < 0 ? JS_ThrowPlainError(c, "%.*s", (int)len, reply) : JS_NewStringLen(c, reply, len);
    free(reply);
    return v;
}

// Runs a text, or with `check` only compiles it. Returns 1 when it failed.
TACK_EXPORT("tack_eval") int tack_eval(char *text, size_t n, int check) {
    if (!ctx) {
        JSRuntime *rt = JS_NewRuntime();
        JS_SetMemoryLimit(rt, TACK_MEMORY);
        JS_SetMaxStackSize(rt, TACK_STACK);
        ctx = JS_NewContext(rt);
        JSValue global = JS_GetGlobalObject(ctx);
        JS_SetPropertyStr(ctx, global, "tack_host", JS_NewCFunction(ctx, host, "tack_host", 1));
        JS_FreeValue(ctx, global);
        tack_begin();
    }
    JSValue v = JS_Eval(ctx, text, n, "<script>", JS_EVAL_TYPE_GLOBAL | (check ? JS_EVAL_FLAG_COMPILE_ONLY : 0));
    free(text);
    if (JS_IsException(v)) return failed(ctx);
    JS_FreeValue(ctx, v);
    return 0;
}
