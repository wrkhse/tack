// What an engine built to WebAssembly asks of tack, and gives it. Everything it passes is JSON.
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define TACK_IMPORT(name) __attribute__((import_module("tack"), import_name(name)))
#define TACK_EXPORT(name) __attribute__((export_name(name)))
// What an engine may hold, below the 128 MB that its memory can grow to, and the stack it may use of its 1 MB.
#define TACK_MEMORY (120 * 1024 * 1024)
#define TACK_STACK (768 * 1024)

// Calls tack with `[name, args...]`. Returns the length of the answer, or -1 less that of the error; tack_take copies
// either.
TACK_IMPORT("call") int32_t tack_call(const char *text, size_t n);
TACK_IMPORT("take") void tack_take(char *to);
// Why a text failed.
TACK_IMPORT("said") void tack_said(const char *text, size_t n);
// Steps count from here: the engine is ready.
TACK_IMPORT("begin") void tack_begin(void);

// Room for a text that tack gives tack_eval, which frees it.
TACK_EXPORT("tack_alloc") void *tack_alloc(size_t n) { return malloc(n); }
