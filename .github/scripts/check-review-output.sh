#!/usr/bin/env bash
set -euo pipefail

# Four distinct no-result failures, each named, so a review that produces no
# usable verdict is diagnosable from the job log alone. Telemetry is counts,
# kinds and timings only: never the prompt, event text or token contents.
events=${1:?usage: check-review-output.sh EVENTS STATUS MODEL}
status=${2:?usage: check-review-output.sh EVENTS STATUS MODEL}
model=${3:?usage: check-review-output.sh EVENTS STATUS MODEL}

telemetry() {
  [ -s "$events" ] || return 0
  jq -e . "$events" > /dev/null 2>&1 || return 0
  printf 'Review event counts: %s\n' \
    "$(jq -sr 'group_by(.type) | map("\(.[0].type)=\(length)") | join(" ")' "$events")"
  printf 'Review tool kinds: %s\n' \
    "$(jq -sr '[.[] | select(.type == "tool_use") | .part.tool] | map(select(. != null)) | group_by(.) | map("\(.[0])=\(length)") | join(" ")' "$events")"
  printf 'Review step timings ms: %s\n' \
    "$(jq -sr '[.[] | select(.type == "step_finish") | ((.part.time.end // 0) - (.part.time.start // 0))] | add // 0' "$events")"
  printf 'Review token totals: %s\n' \
    "$(jq -sr '[.[] | select(.type == "step_finish") | .part.tokens] | {i:(map(.input // 0)|add), o:(map(.output // 0)|add), r:(map(.reasoning // 0)|add)} | "input=\(.i) output=\(.o) reasoning=\(.r)"' "$events")"
}

if [ "$status" -ne 0 ]; then
  telemetry
  printf '::error::review process failed with status %s for %s\n' "$status" "$model" >&2
  exit 1
fi

if [ ! -s "$events" ] || ! jq -e . "$events" > /dev/null 2>&1; then
  printf '::error::review produced no output for %s\n' "$model" >&2
  exit 1
fi

error_count=$(jq -sr '[.[] | select(.type == "error")] | length' "$events")
if [ "$error_count" -ne 0 ]; then
  telemetry
  printf '::error::review reported %s error event(s) for %s\n' "$error_count" "$model" >&2
  exit 1
fi

if ! jq -es 'any(.[]; .type == "text" and ((.part.text // "") | contains("<!-- opencode-review -->")))' "$events" > /dev/null; then
  telemetry
  printf '::error::review produced no verdict marker for %s\n' "$model" >&2
  exit 1
fi

telemetry
printf 'review output is usable for %s\n' "$model"
