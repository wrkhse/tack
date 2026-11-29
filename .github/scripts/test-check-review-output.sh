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
  '{"type":"step_finish","timestamp":3,"part":{"type":"step-finish","time":{"start":1,"end":3},"tokens":{"input":10,"output":2,"reasoning":5}}}' \
  > "$good"

expect_failure() {
  local name="$1" events="$2" status="$3" needle="$4"
  local out="$tmp/$name.out" rc=0
  bash "$check" "$events" "$status" "$model" > "$out" 2>&1 || rc=$?
  if [ "$rc" -eq 0 ]; then
    printf 'FAIL: %s exited 0, expected a named error\n' "$name" >&2
    exit 1
  fi
  grep -qF -- "$needle" "$out" || {
    printf 'FAIL: %s did not emit %s\n' "$name" "$needle" >&2
    exit 1
  }
  if grep -qF -- "$sentinel" "$out"; then
    printf 'FAIL: %s leaked model text in telemetry\n' "$name" >&2
    exit 1
  fi
  printf 'ok: %s -> %s\n' "$name" "$needle"
}

bash "$check" "$good" 0 "$model" > "$tmp/good.out" 2>&1
grep -qF 'Review token totals: input=10 output=2 reasoning=5' "$tmp/good.out" || {
  printf 'FAIL: good stream did not print token telemetry\n' >&2
  exit 1
}
if grep -qF -- "$sentinel" "$tmp/good.out"; then
  printf 'FAIL: telemetry leaked model text\n' >&2
  exit 1
fi
printf 'ok: good stream passes with counts-only telemetry\n'

expect_failure status "$good" 7 \
  '::error::review process failed with status 7 for opencode/test-model'

: > "$tmp/empty.jsonl"
expect_failure empty "$tmp/empty.jsonl" 0 \
  '::error::review produced no output for opencode/test-model'

printf '%s\n' \
  '{"type":"error","part":{"type":"error","name":"provider","message":"SECRET_ERROR_TEXT_LEAK"}}' \
  > "$tmp/error.jsonl"
expect_failure error "$tmp/error.jsonl" 0 \
  '::error::review reported 1 error event(s) for opencode/test-model'
if grep -qF 'SECRET_ERROR_TEXT_LEAK' "$tmp/error.out"; then
  printf 'FAIL: error telemetry leaked error text\n' >&2
  exit 1
fi
printf 'ok: error telemetry prints counts only\n'

printf '%s\n' \
  '{"type":"text","part":{"type":"text","text":"no verdict here"}}' \
  > "$tmp/no-marker.jsonl"
expect_failure no-marker "$tmp/no-marker.jsonl" 0 \
  '::error::review produced no verdict marker for opencode/test-model'

printf 'ok: all four bad streams are named and telemetry is text-free\n'
