// make.sh puts this at the top of each engine's generated C, and TACK_STEP at each loop and call in it.
#include <stdint.h>

extern _Thread_local int64_t tack_steps;
void tack_no_steps(void);
#define TACK_STEP if (__builtin_expect(--tack_steps < 0, 0)) tack_no_steps();
