#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
check="$root/.github/scripts/check-review-output.sh"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

model='opencode/test-model'
sentinel='SENSITIVE_TEXT_SENTINEL'

good="$tmp/good.jsonl"
printf '%s\n' \
  '{"type":"step_start","timestamp":1,"part":{"type":"step-start"}}' \
  "{\"type\":\"text\",\"timestamp\":2,\"part\":{\"type\":\"text\",\"text\":\"<!-- opencode-review --> $sentinel\"}}" \
  '{"type":"tool_use","part":{"tool":"BAD<tool>&name-with-special-chars-012345678901234567890123456789"}}' \
  '{"type":"step_finish","timestamp":3,"part":{"type":"step-finish","time":{"start":1,"end":3},"tokens":{"input":10,"output":2,"reasoning":5}}}' \
  > "$good"

expect_failure() {
  local name="$1" events="$2" status="$3" needle="$4"
  local out="$tmp/$name.out" rc=0
  bash "$check" "$events" "$status" "$model" > "$out" 2>&1 || rc=$?
  if [ "$rc" -ne 1 ]; then
    printf 'FAIL: %s exited %s, expected exactly 1\n' "$name" "$rc" >&2
    exit 1
  fi
  grep -qF -- "$needle" "$out" || {
    printf 'FAIL: %s did not emit exactly: %s\n' "$name" "$needle" >&2
    exit 1
  }
  if grep -qF -- "$sentinel" "$out"; then
    printf 'FAIL: %s leaked model text in telemetry\n' "$name" >&2
    exit 1
  fi
  printf 'ok: %s exits 1 with exact error line\n' "$name"
}

bash "$check" "$good" 0 "$model" > "$tmp/good.out" 2>&1
{
  printf '%s\n' 'Review event counts: step_finish=1 step_start=1 text=1 tool_use=1'
  printf '%s\n' 'Review tool kinds: other=1'
  printf '%s\n' \
    'Review step timings ms: 2' \
    'Review token totals: input=10 output=2 reasoning=5' \
    'review output is usable for opencode/test-model'
} > "$tmp/expected.out"
diff -u "$tmp/expected.out" "$tmp/good.out" > /dev/null || {
  printf 'FAIL: good stream telemetry did not match exactly\n' >&2
  diff -u "$tmp/expected.out" "$tmp/good.out" >&2 || true
  exit 1
}
printf 'ok: good stream exits 0 with exact counts-only telemetry\n'
if grep -qF 'BAD<tool>' "$tmp/good.out"; then
  printf 'FAIL: a hostile tool name leaked into telemetry\n' >&2
  exit 1
fi
printf 'ok: hostile tool names are reported as other\n'
if grep -qF -- "$sentinel" "$tmp/good.out"; then
  printf 'FAIL: telemetry leaked model text\n' >&2
  exit 1
fi

expect_failure status "$good" 7 \
  '::error title=review_process_failed::review process failed with status 7 for opencode/test-model'

expect_failure timeout "$good" 124 \
  '::error title=review_timeout::review timed out with status 124 for opencode/test-model'

expect_failure timeout137 "$good" 137 \
  '::error title=review_timeout::review timed out with status 137 for opencode/test-model'

warn_out="$tmp/warning.out"
warn_rc=0
bash "$check" "$good" 7 "$model" warning > "$warn_out" 2>&1 || warn_rc=$?
if [ "$warn_rc" -ne 1 ]; then
  printf 'FAIL: warning mode exited %s, expected exactly 1\n' "$warn_rc" >&2
  exit 1
fi
grep -qF '::warning title=review_process_failed::review process failed with status 7 for opencode/test-model' "$warn_out" || {
  printf 'FAIL: warning mode did not emit the named warning\n' >&2
  exit 1
}
if grep -qF '::error title=' "$warn_out"; then
  printf 'FAIL: a retryable primary failure emitted an error annotation\n' >&2
  exit 1
fi
printf 'ok: a retryable primary failure is a warning and still fails closed\n'

: > "$tmp/empty.jsonl"
expect_failure empty "$tmp/empty.jsonl" 0 \
  '::error title=review_no_output::review produced no output for opencode/test-model'

printf '%s\n' \
  '{"type":"error","part":{"type":"error","name":"provider","message":"SECRET_ERROR_TEXT_LEAK"}}' \
  > "$tmp/error.jsonl"
expect_failure error "$tmp/error.jsonl" 0 \
  '::error title=review_error_event::review reported 1 error event(s) for opencode/test-model'
if grep -qF 'SECRET_ERROR_TEXT_LEAK' "$tmp/error.out"; then
  printf 'FAIL: error telemetry leaked error text\n' >&2
  exit 1
fi
printf 'ok: error telemetry prints counts only\n'

printf '%s\n' \
  '{"type":"text","part":{"type":"text","text":"no verdict here"}}' \
  > "$tmp/no-marker.jsonl"
expect_failure no-marker "$tmp/no-marker.jsonl" 0 \
  '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model'

# A long final text event: the excerpt must keep the end of the oversized
# last line but drop early lines and the start of the oversized last line.
text=''
i=1
while [ "$i" -le 50 ]; do
  text="${text}EXCERPT_OLD_LINE_${i}"$'\n'
  i=$((i + 1))
done
x=''
i=1
while [ "$i" -le 5000 ]; do
  x="${x}X"
  i=$((i + 1))
done
text="${text}EXCERPT_OLD_TAIL_${x}EXCERPT_TAIL_LINE_"
jq -nc --arg text "$text" \
  '{"type":"text","part":{"type":"text","text":$text}}' \
  > "$tmp/no-marker-excerpt.jsonl"

excerpt_out="$tmp/no-marker-excerpt.out"
excerpt_rc=0
bash "$check" "$tmp/no-marker-excerpt.jsonl" 0 "$model" > "$excerpt_out" 2>&1 || excerpt_rc=$?
if [ "$excerpt_rc" -ne 1 ]; then
  printf 'FAIL: no-marker excerpt stream exited %s, expected exactly 1\n' "$excerpt_rc" >&2
  exit 1
fi
grep -qxF -- '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model' "$excerpt_out" || {
  printf 'FAIL: no-marker excerpt stream did not emit the exact named error line\n' >&2
  exit 1
}
grep -qF -- 'Review final text excerpt (last 40 lines, at most 4000 bytes):' "$excerpt_out" || {
  printf 'FAIL: no-marker excerpt header is missing\n' >&2
  exit 1
}
grep -qF -- 'EXCERPT_TAIL_LINE_' "$excerpt_out" || {
  printf 'FAIL: no-marker excerpt is missing the final text\n' >&2
  exit 1
}
if grep -qE -- 'EXCERPT_OLD_LINE_1$' "$excerpt_out"; then
  printf 'FAIL: no-marker excerpt leaked a line outside the 40-line window\n' >&2
  exit 1
fi
if grep -qF -- 'EXCERPT_OLD_TAIL_' "$excerpt_out"; then
  printf 'FAIL: no-marker excerpt leaked text beyond the 4000-byte budget\n' >&2
  exit 1
fi
printf 'ok: no-marker error prints a bounded final-text excerpt\n'

# A bare CR in the model text must not let an injected annotation start at
# column 1 after the excerpt lines are prefixed.
cr_text="INJECT_PREFIX"$'\r'"::error title=injected::injected-message"$'\n'"ANALYSIS_LINE"
jq -nc --arg text "$cr_text" \
  '{"type":"text","part":{"type":"text","text":$text}}' \
  > "$tmp/no-marker-cr.jsonl"

cr_out="$tmp/no-marker-cr.out"
cr_rc=0
bash "$check" "$tmp/no-marker-cr.jsonl" 0 "$model" > "$cr_out" 2>&1 || cr_rc=$?
if [ "$cr_rc" -ne 1 ]; then
  printf 'FAIL: no-marker CR stream exited %s, expected exactly 1\n' "$cr_rc" >&2
  exit 1
fi
grep -qxF -- '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model' "$cr_out" || {
  printf 'FAIL: no-marker CR stream did not emit the exact named error line\n' >&2
  exit 1
}
grep -qF -- 'Review final text excerpt (last 40 lines, at most 4000 bytes):' "$cr_out" || {
  printf 'FAIL: no-marker CR excerpt header is missing\n' >&2
  exit 1
}
if grep -q -- '^::error title=injected' "$cr_out"; then
  printf 'FAIL: a bare CR created an annotation at line start\n' >&2
  exit 1
fi
grep -qF -- '  | INJECT_PREFIX::error title=injected::injected-message' "$cr_out" || {
  printf 'FAIL: no-marker CR excerpt is missing the CR-normalised prefixed text\n' >&2
  exit 1
}
grep -qF -- 'ANALYSIS_LINE' "$cr_out" || {
  printf 'FAIL: no-marker CR excerpt is missing ANALYSIS_LINE\n' >&2
  exit 1
}
printf 'ok: a bare CR cannot create an annotation\n'

# The 40-line window must be kept when the final line is not oversized:
# WINDOW_LINE_11 survives, WINDOW_LINE_10 falls outside the window.
# Build exactly 50 lines with no trailing LF. A trailing LF makes jq emit
# 51 lines, so tail -n 40 keeps 12..51 and drops WINDOW_LINE_11.
window_text=''
sep=''
i=1
while [ "$i" -le 50 ]; do
  window_text="${window_text}${sep}WINDOW_LINE_${i}"
  sep=$'\n'
  i=$((i + 1))
done
jq -nc --arg text "$window_text" \
  '{"type":"text","part":{"type":"text","text":$text}}' \
  > "$tmp/no-marker-window.jsonl"

window_out="$tmp/no-marker-window.out"
window_rc=0
bash "$check" "$tmp/no-marker-window.jsonl" 0 "$model" > "$window_out" 2>&1 || window_rc=$?
if [ "$window_rc" -ne 1 ]; then
  printf 'FAIL: no-marker window stream exited %s, expected exactly 1\n' "$window_rc" >&2
  exit 1
fi
grep -qxF -- '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model' "$window_out" || {
  printf 'FAIL: no-marker window stream did not emit the exact named error line\n' >&2
  exit 1
}
grep -qF -- 'Review final text excerpt (last 40 lines, at most 4000 bytes):' "$window_out" || {
  printf 'FAIL: no-marker window excerpt header is missing\n' >&2
  exit 1
}
grep -qE -- 'WINDOW_LINE_11$' "$window_out" || {
  printf 'FAIL: no-marker window excerpt is missing WINDOW_LINE_11\n' >&2
  exit 1
}
if grep -qE -- 'WINDOW_LINE_10$' "$window_out"; then
  printf 'FAIL: no-marker window excerpt kept WINDOW_LINE_10 outside the window\n' >&2
  exit 1
fi
printf 'ok: the no-marker excerpt keeps the last 40 lines\n'

# An oversized early line must not evict the final text from the excerpt.
y=''
i=1
while [ "$i" -le 5000 ]; do
  y="${y}Y"
  i=$((i + 1))
done
early_big_text="EARLY_BIG_LINE_${y}"$'\n'"FINAL_TEXT_SURVIVES"
jq -nc --arg text "$early_big_text" \
  '{"type":"text","part":{"type":"text","text":$text}}' \
  > "$tmp/no-marker-early-big.jsonl"

early_big_out="$tmp/no-marker-early-big.out"
early_big_rc=0
bash "$check" "$tmp/no-marker-early-big.jsonl" 0 "$model" > "$early_big_out" 2>&1 || early_big_rc=$?
if [ "$early_big_rc" -ne 1 ]; then
  printf 'FAIL: no-marker early-big stream exited %s, expected exactly 1\n' "$early_big_rc" >&2
  exit 1
fi
grep -qxF -- '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model' "$early_big_out" || {
  printf 'FAIL: no-marker early-big stream did not emit the exact named error line\n' >&2
  exit 1
}
grep -qF -- 'Review final text excerpt (last 40 lines, at most 4000 bytes):' "$early_big_out" || {
  printf 'FAIL: no-marker early-big excerpt header is missing\n' >&2
  exit 1
}
grep -qF -- 'FINAL_TEXT_SURVIVES' "$early_big_out" || {
  printf 'FAIL: no-marker early-big excerpt is missing the final text\n' >&2
  exit 1
}
if grep -qF -- 'EARLY_BIG_LINE_' "$early_big_out"; then
  printf 'FAIL: no-marker early-big excerpt kept an oversized early line\n' >&2
  exit 1
fi
printf 'ok: the excerpt keeps the final text when an early line is oversized\n'

# Unicode line/paragraph separators must not put an injected annotation at
# column 1. macOS bash 3.2 has no \u in $'...', so build the bytes with octal.
u2028=$(printf '\342\200\250')
u2029=$(printf '\342\200\251')
unicode_text="UNICODE_PREFIX${u2028}::error title=injected::injected-message"$'\n'"${u2029}UNICODE_ANALYSIS"
jq -nc --arg text "$unicode_text" \
  '{"type":"text","part":{"type":"text","text":$text}}' \
  > "$tmp/no-marker-unicode.jsonl"

unicode_out="$tmp/no-marker-unicode.out"
unicode_rc=0
bash "$check" "$tmp/no-marker-unicode.jsonl" 0 "$model" > "$unicode_out" 2>&1 || unicode_rc=$?
if [ "$unicode_rc" -ne 1 ]; then
  printf 'FAIL: no-marker unicode stream exited %s, expected exactly 1\n' "$unicode_rc" >&2
  exit 1
fi
grep -qxF -- '::error title=review_no_verdict_marker::review produced no verdict marker for opencode/test-model' "$unicode_out" || {
  printf 'FAIL: no-marker unicode stream did not emit the exact named error line\n' >&2
  exit 1
}
if grep -q -- '^::error title=injected' "$unicode_out"; then
  printf 'FAIL: a unicode separator created an annotation at line start\n' >&2
  exit 1
fi
grep -qF -- '  | UNICODE_PREFIX::error title=injected::injected-message' "$unicode_out" || {
  printf 'FAIL: no-marker unicode excerpt is missing the normalised prefixed text\n' >&2
  exit 1
}
grep -qF -- 'UNICODE_ANALYSIS' "$unicode_out" || {
  printf 'FAIL: no-marker unicode excerpt is missing UNICODE_ANALYSIS\n' >&2
  exit 1
}
printf 'ok: unicode separators cannot create an annotation\n'

printf 'ok: all five bad streams are named exactly; only the no-marker path prints a bounded excerpt\n'
