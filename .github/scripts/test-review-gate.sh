#!/usr/bin/env bash
set -euo pipefail

# Executed proof that the review job's three step-condition paths are
# complementary. The if: expressions are READ from the discovered workflow,
# never hardcoded here: a new or edited token survives translation and fails
# the proof instead of being silently accepted.
#
# The proof's logic is pinned to the base commit; the workflow wiring that runs it is protected by the manager's merge guard.
# The Enforce step's run is pinned too; its verdict logic is covered by
# test-enforce-verdict.sh.
root=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

# ---------------------------------------------------------------------------
# 1. Discover the workflow that owns the review job.
# ---------------------------------------------------------------------------

owners=()
for candidate in "$root"/.github/workflows/*.yml; do
  [ -f "$candidate" ] || continue
  if grep -qE '^  review:' "$candidate"; then
    owners+=("$candidate")
  fi
done

if [ "${#owners[@]}" -ne 1 ]; then
  printf 'FAIL: expected exactly one workflow with a review job, found %s\n' "${#owners[@]}" >&2
  exit 1
fi

workflow="${owners[0]}"
printf 'ok: review job found in %s\n' "$(basename "$workflow")"

# ---------------------------------------------------------------------------
# 2. Extract a named step's if: condition (single line or folded block), or
#    its run: block. Both scans stop at the next step, at the next job, or at
#    the next key sharing the block opener's indentation.
# ---------------------------------------------------------------------------

extract_step_field() {
  awk -v want="$1" -v field="$2" -v scope="${3:-review}" '
    function trim(s) { sub(/^[[:space:]]+/, "", s); sub(/[[:space:]]+$/, "", s); return s }

    {
      if ($0 ~ /^  review:/) in_review = 1
      if (scope != "any" && !in_review) next

      # A new job ends the search. With scope=any cross jobs until the step
      # is found, then stop at the next job so a job-level if: is never read
      # as belonging to the step.
      if ($0 ~ /^  [^[:space:]#]/) {
        if (found || (scope != "any" && $0 !~ /^  review:/)) done = 1
        next
      }

      if ($0 ~ /^[[:space:]]*-[[:space:]]+(name|uses|run|id):/) {
        if (collecting || done) {
          done = 1
          next
        }

        found = 0
        if ($0 ~ /-[[:space:]]*name:/) {
          label = $0
          sub(/^[[:space:]]*-[[:space:]]*name:[[:space:]]*/, "", label)
          if (trim(label) == want) found = 1
        }

        next
      }

      if (done || !found) next

      if (!collecting) {
        marker = "^[[:space:]]+" field ":[[:space:]]*"
        if ($0 ~ marker) {
          value = $0
          sub("^[[:space:]]*" field ":[[:space:]]*", "", value)
          match($0, /^[[:space:]]*/)
          block_indent = RLENGTH

          if (value ~ /^[>|][-+]?[[:space:]]*$/) {
            collecting = 1
            text = ""
          } else {
            text = trim(value)
            done = 1
          }
        }

        next
      }

      match($0, /^[[:space:]]*/)
      if (RLENGTH <= block_indent && trim($0) != "") {
        done = 1
        next
      }

      part = trim($0)
      if (part == "" || part ~ /^#/) next
      text = text (text == "" ? "" : " ") part
    }

    END { if (found && text != "") print text }
  ' "$workflow"
}

require_condition() {
  local step="$1" cond="$2"

  if ! grep -qE -- "^[[:space:]]*-[[:space:]]*name:[[:space:]]*$step[[:space:]]*$" "$workflow"; then
    printf 'FAIL: step "%s" is missing from the review workflow\n' "$step" >&2
    exit 1
  fi

  if [ -z "$cond" ]; then
    printf 'FAIL: step "%s" has no if: condition\n' "$step" >&2
    exit 1
  fi
}

# The Enforce step is named differently across the family. Count whole-line
# step names so a suffix, a comment or a second job cannot be mistaken for it.
posted_count=$(grep -cE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Enforce posted review verdict[[:space:]]*$' "$workflow" || true)
plain_count=$(grep -cE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Enforce review verdict[[:space:]]*$' "$workflow" || true)
if [ "$posted_count" -gt 1 ] || [ "$plain_count" -gt 1 ]; then
  printf 'FAIL: duplicate Enforce review verdict step name\n' >&2
  exit 1
fi
if [ "$posted_count" -eq 1 ] && [ "$plain_count" -eq 1 ]; then
  printf 'FAIL: both Enforce review verdict step names present\n' >&2
  exit 1
fi
if [ "$posted_count" -eq 1 ]; then
  enforce_step='Enforce posted review verdict'
elif [ "$plain_count" -eq 1 ]; then
  enforce_step='Enforce review verdict'
else
  printf 'FAIL: no Enforce review verdict step in the review workflow\n' >&2
  exit 1
fi
post_cond=$(extract_step_field 'Post review' if)
enforce_cond=$(extract_step_field "$enforce_step" if)
failclosed_cond=$(extract_step_field 'Require a fresh posted review' if)

require_condition 'Post review' "$post_cond"
require_condition "$enforce_step" "$enforce_cond"
require_condition 'Require a fresh posted review' "$failclosed_cond"

printf 'ok: extracted if: condition from "Post review"\n'
printf 'ok: extracted if: condition from "%s"\n' "$enforce_step"
printf 'ok: extracted if: condition from "Require a fresh posted review"\n'

# ---------------------------------------------------------------------------
# 3. Translate one extracted GitHub expression into a shell boolean for the
#    current synthetic outcome set, then refuse anything left unmodelled.
# ---------------------------------------------------------------------------

translate() {
  local expr="$1"
  local tok val leftover

  expr=${expr#'${{'}
  expr=${expr%'}}'}
  expr=$(printf '%s' "$expr" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')

  while IFS='|' read -r tok val; do
    expr=${expr//"$tok"/"$val"}
  done <<EOF
always()|$always
steps.carry_forward.outputs.carried == 'true'|$carried_eq_true
steps.carry_forward.outputs.carried != 'true'|$carried_ne_true
steps.post_review.outcome == 'success'|$post_eq_success
steps.post_review.outcome != 'success'|$post_ne_success
steps.core_checks.outcome == 'success'|$core_checks_eq_success
steps.review_primary.outcome == 'success'|$primary_eq_success
steps.review_primary.outputs.failed == 'false'|$primary_failed_eq_false
steps.review_fallback.outcome == 'success'|$fallback_eq_success
steps.review_fallback.outputs.failed == 'false'|$fallback_failed_eq_false
EOF

  leftover=$expr
  leftover=${leftover//true/}
  leftover=${leftover//false/}
  leftover=${leftover//&&/}
  leftover=${leftover//||/}
  leftover=${leftover//\(/}
  leftover=${leftover//\)/}
  leftover=$(printf '%s' "$leftover" | tr -d '[:space:]')

  if [ -n "$leftover" ]; then
    printf 'FAIL: unmodelled tokens in condition: %s\n' "$leftover" >&2
    exit 1
  fi

  # Spacing the parentheses keeps "((" from opening bash arithmetic mode.
  expr=${expr//\(/( }
  expr=${expr//\)/ )}

  if eval "$expr"; then
    printf 'true\n'
  else
    printf 'false\n'
  fi
}

# ---------------------------------------------------------------------------
# 4. Synthetic step-outcome sets. always() is true throughout; at most one
#    review attempt yields a usable review in any one set.
# ---------------------------------------------------------------------------

set_scenario() {
  # $1 = carried (true|false), $2 = post outcome (success|failure|skipped),
  # $3 = primary produced a usable review (true|false),
  # $4 = fallback produced a usable review (default false),
  # $5 = core checks outcome == success (default true)
  local carried="$1" post="$2" primary_ok="$3"
  local fallback_ok="${4:-false}" core_checks_ok="${5:-true}"

  always=true

  if [ "$carried" = true ]; then
    carried_eq_true=true
    carried_ne_true=false
  else
    carried_eq_true=false
    carried_ne_true=true
  fi

  if [ "$post" = success ]; then
    post_eq_success=true
    post_ne_success=false
  else
    post_eq_success=false
    post_ne_success=true
  fi

  if [ "$primary_ok" = true ]; then
    primary_eq_success=true
    primary_failed_eq_false=true
  else
    primary_eq_success=false
    primary_failed_eq_false=false
  fi

  if [ "$fallback_ok" = true ]; then
    fallback_eq_success=true
    fallback_failed_eq_false=true
  else
    fallback_eq_success=false
    fallback_failed_eq_false=false
  fi

  if [ "$core_checks_ok" = true ]; then
    core_checks_eq_success=true
  else
    core_checks_eq_success=false
  fi
}

expect() {
  local label="$1" actual="$2" expected="$3"

  if [ "$actual" != "$expected" ]; then
    printf 'FAIL: %s expected %s, got %s\n' "$label" "$expected" "$actual" >&2
    exit 1
  fi

  printf 'ok: %s=%s\n' "$label" "$actual"
}

check_paths() {
  local name="$1" want_post="$2" want_enforce="$3" want_failclosed="$4"
  local actual

  actual=$(translate "$post_cond")
  expect "$name - Post review" "$actual" "$want_post"

  actual=$(translate "$enforce_cond")
  expect "$name - Enforce posted review verdict" "$actual" "$want_enforce"

  actual=$(translate "$failclosed_cond")
  expect "$name - Require a fresh posted review" "$actual" "$want_failclosed"

  if [ "$want_enforce" = "$want_failclosed" ]; then
    printf 'FAIL: %s - exactly one of Enforce and fail-closed must be true\n' "$name" >&2
    exit 1
  fi

  printf 'ok: %s - exactly one gate path runs\n' "$name"
}

set_scenario true skipped false
check_paths 'carried=true, post=skipped' false true false

set_scenario false success true
check_paths 'carried=false, post=success' true true false

set_scenario false failure false
check_paths 'carried=false, post=failure' false false true

set_scenario false skipped false
check_paths 'carried=false, post=skipped' false false true

# The fallback attempt, not the primary, produced the usable review: Post
# review must still run, so Enforce runs and fail-closed stays off.
set_scenario false success false true
check_paths 'carried=false, post=success via fallback' true true false

# Whether a core_checks conjunct belongs in the gate conditions is a fixed
# repo fact, never inferred from the workflow under test: a PR that deletes
# the conjunct in sourcefed or chauffeur must fail the proof, not silently
# reclassify the gate as tack-style.
core_token="steps.core_checks.outcome == 'success'"

expect_core_checks() {
  case "$1" in
    wrkhse/sourcefed|wrkhse/chauffeur) printf 'true\n' ;;
    wrkhse/tack|wrkhse/barn|wrkhse/workhorse) printf 'false\n' ;;
    *) return 1 ;;
  esac
}

repo="${GITHUB_REPOSITORY:-}"
if [ -n "$repo" ]; then
  expect_core=$(expect_core_checks "$repo") || {
    printf 'FAIL: unknown GITHUB_REPOSITORY %s; add it to the core_checks map\n' "$repo" >&2
    exit 1
  }
else
  # Local and self-test runs have no GitHub context; opt in explicitly.
  case "${EXPECT_CORE_CHECKS:-}" in
    true|false) expect_core="$EXPECT_CORE_CHECKS" ;;
    '') printf 'FAIL: GITHUB_REPOSITORY unset; set EXPECT_CORE_CHECKS=true|false explicitly\n' >&2
        exit 1 ;;
    *) printf 'FAIL: EXPECT_CORE_CHECKS must be true or false\n' >&2
       exit 1 ;;
  esac
fi

core_shape_ok() {
  local want="$1" c
  shift
  for c in "$@"; do
    if [ "$want" = true ]; then
      [[ "$c" == *"$core_token"* ]] || return 1
    else
      [[ "$c" != *"$core_token"* ]] || return 1
    fi
  done
  return 0
}

if ! core_shape_ok "$expect_core" "$post_cond" "$enforce_cond" "$failclosed_cond"; then
  printf 'FAIL: core_checks conjunct does not match the repo map for %s\n' "${repo:-local}" >&2
  exit 1
fi
printf 'ok: core_checks conjunct matches the repo map (%s)\n' "$expect_core"

if [ "$expect_core" = true ]; then
  # Negative fixture: remove the conjunct from a copy of every condition.
  # The same assertion must reject it, so deleting the conjunct from a PR
  # cannot pass as the tack-style shape.
  fixture_conds=()
  for c in "$post_cond" "$enforce_cond" "$failclosed_cond"; do
    fixture_conds+=("${c//$core_token/}")
  done
  if core_shape_ok true "${fixture_conds[@]}"; then
    printf 'FAIL: negative core_checks fixture passed; deletion would go unnoticed\n' >&2
    exit 1
  fi
  printf 'ok: negative core_checks fixture rejected\n'
fi

# Core checks failed but a fresh review was posted. Without a conjunct the
# verdict is still enforced; with it all three gate steps are skipped and the
# review job already failed at "Check core gates" (asserted below).
set_scenario false success true false false
if [ "$expect_core" = true ]; then
  expect 'core-checks-failed - Post review' "$(translate "$post_cond")" false
  expect 'core-checks-failed - Enforce' "$(translate "$enforce_cond")" false
  expect 'core-checks-failed - Require a fresh posted review' "$(translate "$failclosed_cond")" false

  core_run=$(extract_step_field 'Check core gates' run)
  if [ -z "$core_run" ]; then
    printf 'FAIL: "Check core gates" step missing from the review workflow\n' >&2
    exit 1
  fi
  if ! grep -qF 'Core gate failed or was cancelled at' "$core_run"; then
    printf 'FAIL: "Check core gates" does not fail closed on a core failure\n' >&2
    exit 1
  fi
  printf 'ok: core-checks-failed - review job fails at Check core gates\n'
else
  check_paths 'carried=false, post=success, core checks failed' true true false
fi

# A prerequisite failed: with always() false, every gate step that carries
# always() is skipped. A step that drops always() would read true here and
# fail this proof.
set_scenario false skipped false
always=false
actual=$(translate "$post_cond")
expect 'always=false - Post review' "$actual" false
actual=$(translate "$enforce_cond")
expect 'always=false - Enforce posted review verdict' "$actual" false
actual=$(translate "$failclosed_cond")
expect 'always=false - Require a fresh posted review' "$actual" false

# ---------------------------------------------------------------------------
# 5. Pin the fail-closed behavior itself, not just its step condition.
# ---------------------------------------------------------------------------

failclosed_run=$(extract_step_field 'Require a fresh posted review' run)
if [ -z "$failclosed_run" ]; then
  echo 'FAIL: could not read run block of step "Require a fresh posted review"' >&2
  exit 1
fi

printf '%s\n' "$failclosed_run" > "$tmp/failclosed-run.txt"

if ! grep -qF 'No fresh review was posted at this head; the merge gate cannot pass.' "$tmp/failclosed-run.txt"; then
  echo 'FAIL: fail-closed step does not emit the named error' >&2
  exit 1
fi

# The extracted block above joins its lines with spaces, so also keep the
# raw run lines: an "exit 1" buried mid-line must not satisfy the gate.
awk '
  /-[[:space:]]*name:[[:space:]]*Require a fresh posted review[[:space:]]*$/ { in_step = 1; next }
  in_step && /^[[:space:]]*run:[[:space:]]*[|][[:space:]]*$/ { in_run = 1; next }
  in_step && !in_run && /^[[:space:]]*-[[:space:]]+/ { exit }
  in_step && !in_run && /^  [^[:space:]#]/ { exit }
  in_run && /^  [^[:space:]#]/ { exit }
  in_run { print }
' "$workflow" > "$tmp/failclosed-run-raw.txt"

if ! grep -qE '^[[:space:]]*exit 1[[:space:]]*$' "$tmp/failclosed-run-raw.txt"; then
  echo 'FAIL: fail-closed step does not exit 1' >&2
  exit 1
fi

printf 'ok: fail-closed step emits named error and exits 1\n'

# ---------------------------------------------------------------------------
# 6. continue-on-error would let a failed gate read as a passing one. All five
#    family workflows have zero occurrences today, so the key is rejected
#    anywhere in the workflow that owns the review job.
# ---------------------------------------------------------------------------

if grep -qF 'continue-on-error:' "$workflow"; then
  printf 'FAIL: continue-on-error is set in %s\n' "$(basename "$workflow")" >&2
  exit 1
fi

printf 'ok: no continue-on-error in %s\n' "$(basename "$workflow")"

# ---------------------------------------------------------------------------
# 7. The wiring that runs the proof must not be skippable from a PR: the pin
#    step runs only for pull requests, and the proof step has no if: at all.
#    Both are read from the workflow, so an edit that changes either fails.
# ---------------------------------------------------------------------------

# Read a named step's if: with the field extractor, scanning the whole
# workflow (the proof and pin steps live outside the review job). Its step
# and job boundaries stop a folded if: in a later job from being mistaken
# for the step's own condition.
if ! grep -qE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Prove review gate step conditions[[:space:]]*$' "$workflow"; then
  printf 'FAIL: proof step "Prove review gate step conditions" is missing\n' >&2
  exit 1
fi

pin_if=$(extract_step_field 'Pin gate proof to base commit' if any)
if [ "$pin_if" != "github.event_name == 'pull_request'" ]; then
  printf 'FAIL: pin step if: must be exactly github.event_name == '\''pull_request'\'' (got %s)\n' "$pin_if" >&2
  exit 1
fi
printf 'ok: pin step runs only on pull requests\n'

proof_if=$(extract_step_field 'Prove review gate step conditions' if any)
if [ -n "$proof_if" ]; then
  printf 'FAIL: proof step must have no if: condition (got %s)\n' "$proof_if" >&2
  exit 1
fi
printf 'ok: proof step exists and has no if: condition\n'

proof_run=$(extract_step_field 'Prove review gate step conditions' run any)
if [ "$proof_run" != 'bash .github/scripts/test-review-gate.sh' ]; then
  printf 'FAIL: proof step run must be exactly bash .github/scripts/test-review-gate.sh (got %s)\n' "$proof_run" >&2
  exit 1
fi
printf 'ok: proof step runs the pinned script\n'

pin_run=$(extract_step_field 'Pin gate proof to base commit' run any)
for needle in \
  'git fetch --no-tags --depth=1 origin "$BASE_SHA"' \
  'gated_file=.github/scripts/test-review-gate.sh' \
  'git checkout "$BASE_SHA" -- "$gated_file"' \
  '::error::base commit' \
  'refusing HEAD fallback'
do
  if [[ "$pin_run" != *"$needle"* ]]; then
    printf 'FAIL: pin step run is missing %s\n' "$needle" >&2
    exit 1
  fi
done
if [[ "$pin_run" == *"git checkout HEAD --"* ]]; then
  printf 'FAIL: pin step run has a HEAD fallback checkout\n' >&2
  exit 1
fi
printf 'ok: pin step checks out the base copy of the proof\n'

# ---------------------------------------------------------------------------
# 8. The Enforce step's run must invoke the base-pinned script exactly. A
#    no-op, an extra '|| true', or 'set +e' would swallow a FIX FIRST verdict
#    while the conditions above still pass. The verdict logic itself is
#    covered by test-enforce-verdict.sh in the review job's gather-test.
# ---------------------------------------------------------------------------

enforce_run=$(extract_step_field "$enforce_step" run)
if [ "$enforce_run" != 'bash .github/scripts/enforce-review-verdict.sh' ]; then
  printf 'FAIL: Enforce step run must be exactly bash .github/scripts/enforce-review-verdict.sh (got %s)\n' "$enforce_run" >&2
  exit 1
fi
printf 'ok: Enforce step runs the pinned enforce script exactly\n'

# ---------------------------------------------------------------------------
# 9. Every gate step's if: must carry always(); otherwise a failed
#    prerequisite skips the step and can leave the merge gate open.
# ---------------------------------------------------------------------------

for entry in \
  "Post review|$post_cond" \
  "$enforce_step|$enforce_cond" \
  "Require a fresh posted review|$failclosed_cond"
do
  name=${entry%%|*}
  cond=${entry#*|}
  if [[ "$cond" != *"always()"* ]]; then
    printf 'FAIL: %s if: must contain always()\n' "$name" >&2
    exit 1
  fi
done
printf 'ok: all gate steps require always()\n'

# ---------------------------------------------------------------------------
# 10. Nothing else on the Enforce step may swallow its exit: only name, if,
#     env, shell: bash and run are allowed. BASH_ENV or SHELLOPTS in its env
#     could reconfigure bash before the pinned script runs.
# ---------------------------------------------------------------------------

enforce_block=$(awk -v want="$enforce_step" '
  function trim(s) { sub(/^[[:space:]]+/, "", s); sub(/[[:space:]]+$/, "", s); return s }
  {
    if (!seen) {
      if ($0 ~ /^[[:space:]]*-[[:space:]]+name:/) {
        label = $0
        sub(/^[[:space:]]*-[[:space:]]*name:[[:space:]]*/, "", label)
        if (trim(label) == want) { seen = 1; print }
      }
      next
    }
    match($0, /^[[:space:]]*/)
    if (RLENGTH <= 4 && trim($0) != "") exit
    if ($0 ~ /^[[:space:]]*-[[:space:]]+(name|uses|run|id):/) exit
    print
  }
' "$workflow")

if [ -z "$enforce_block" ]; then
  printf 'FAIL: no Enforce step block for %s\n' "$enforce_step" >&2
  exit 1
fi

if printf '%s\n' "$enforce_block" | grep -qE 'BASH_ENV|SHELLOPTS'; then
  printf 'FAIL: Enforce step may not set BASH_ENV or SHELLOPTS\n' >&2
  exit 1
fi

enforce_keys=$(printf '%s\n' "$enforce_block" | awk '
  NR == 1 { match($0, /^[[:space:]]*/); keyindent = RLENGTH + 2 }
  /^[[:space:]]*-[[:space:]]*name:/ { print "name"; next }
  {
    match($0, /^[[:space:]]*/)
    if (RLENGTH == keyindent && $0 !~ /^[[:space:]]*#/ && $0 ~ /[^[:space:]#]/) {
      key = $0
      sub(/^[[:space:]]*/, "", key)
      sub(/:.*/, "", key)
      print key
    }
  }
')

while IFS= read -r key; do
  case "$key" in
    name|if|env|shell|run) ;;
    *) printf 'FAIL: Enforce step has unexpected key %s\n' "$key" >&2; exit 1 ;;
  esac
done <<< "$enforce_keys"

enforce_shell=$(extract_step_field "$enforce_step" shell)
if [ "$enforce_shell" != "bash" ]; then
  printf 'FAIL: Enforce step shell must be exactly bash (got %s)\n' "$enforce_shell" >&2
  exit 1
fi

printf 'ok: Enforce step keys and shell are restricted\n'
