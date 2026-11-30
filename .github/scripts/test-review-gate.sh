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

# Print one step's full block from the review job, or nothing if absent.
step_block() {
  awk -v want="$1" '
    function trim(s) { sub(/^[[:space:]]+/, "", s); sub(/[[:space:]]+$/, "", s); return s }
    {
      if ($0 ~ /^  review:/) in_review = 1
      if (!in_review) next
      if ($0 ~ /^  [^[:space:]#]/ && $0 !~ /^  review:/) exit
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
  ' "$workflow"
}

review_job_block() {
  awk '
    /^  review:/ { in_review = 1; print; next }
    in_review && /^  [^[:space:]#]/ { exit }
    in_review { print }
  ' "$workflow"
}

review_step_order() {
  awk '
    /^  review:/ { in_review = 1; next }
    in_review && /^  [^[:space:]#]/ { exit }
    in_review && /^[[:space:]]*-[[:space:]]/ {
      label = $0
      sub(/^[[:space:]]*-[[:space:]]*/, "", label)
      sub(/[[:space:]]*$/, "", label)
      if (label ~ /^name:[[:space:]]*/) { sub(/^name:[[:space:]]*/, "", label) }
      print label
    }
  ' "$workflow"
}

raw_run_lines() {
  awk -v want="$1" '
    BEGIN { reset = "^[[:space:]]*-[[:space:]]*name:[[:space:]]*" want "[[:space:]]*$" }
    $0 ~ reset { in_step = 1; next }
    in_step && $0 ~ /^[[:space:]]*-[[:space:]]/ { exit }
    in_step && /^[[:space:]]*run:[[:space:]]*[|][[:space:]]*$/ { in_run = 1; next }
    in_step && !in_run && /^  [^[:space:]#]/ { exit }
    in_run && /^  [^[:space:]#]/ { exit }
    in_run { print }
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
# A trailing YAML comment is not part of an if: value.
post_cond=$(extract_step_field 'Post review' if)
post_cond=${post_cond%%#*}
enforce_cond=$(extract_step_field "$enforce_step" if)
enforce_cond=${enforce_cond%%#*}
failclosed_cond=$(extract_step_field 'Require a fresh posted review' if)
failclosed_cond=${failclosed_cond%%#*}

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

# A new port repo must be added to this map in tack and that change landed
# on tack main before its own port PR opens: the base-pinned proof in the
# review job reads this map from the base commit and fails closed for an
# unknown repo. EXPECT_CORE_CHECKS is for local runs only; CI always sets
# GITHUB_REPOSITORY.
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
core_run=${core_run%%#*}
  if [ -z "$core_run" ]; then
    printf 'FAIL: "Check core gates" step missing from the review workflow\n' >&2
    exit 1
  fi
  core_run_raw=$(raw_run_lines 'Check core gates')
  if ! printf '%s\n' "$core_run_raw" | grep -qE '^[[:space:]]*exit 1[[:space:]]*$'; then
    printf 'FAIL: Check core gates does not fail closed on a core failure\n' >&2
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
failclosed_run=${failclosed_run%%#*}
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

# 6. continue-on-error is deny-by-default: a job or step may omit it or set
# the literal false, and nothing else is accepted. Matching only 'true' would
# let an expression such as ${{ true }} turn a failed required check green.
job_re='^  [A-Za-z0-9_-]+:[ \t]*$'
coe_re='^[[:space:]]*continue-on-error:[[:space:]]*(.*)$'
bad_coe=$(awk -v job_re="$job_re" -v coe_re="$coe_re" '
  $0 ~ job_re {
    job = $0; sub(/^  /, "", job); sub(/:[ \t]*$/, "", job); next
  }
  match($0, coe_re) {
    value = $0
    sub(/^[[:space:]]*continue-on-error:[[:space:]]*/, "", value)
    sub(/#.*$/, "", value)
    sub(/[[:space:]]+$/, "", value)
    if (value != "" && value != "false") { print job ":" value; exit }
  }
' "$workflow")
if [ -n "$bad_coe" ]; then
  printf 'FAIL: continue-on-error is set to a non-false value (%s)\n' "$bad_coe" >&2
  exit 1
fi
printf 'ok: no job sets continue-on-error to anything other than false\n'

# ---------------------------------------------------------------------------
# 7. The proof must stay a single step in the review job, after the base
#    reset that supplies this script, with no if:, no env or shell trick, and
#    an exact run. The reset's run is checked here too: without the whole-tree
#    base checkout the proof would execute the PR's own weakened copy.
# ---------------------------------------------------------------------------

reset_name='Pin review scripts to the base commit'
reset_count=$(grep -cE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Pin review scripts to the base commit[[:space:]]*$' "$workflow" || :)
proof_count=$(grep -cE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Prove review gate step conditions[[:space:]]*$' "$workflow" || :)
if [ "$reset_count" != 1 ] || [ "$proof_count" != 1 ]; then
  printf 'FAIL: expected exactly one base-reset step and one proof step (got %s and %s)\n' "$reset_count" "$proof_count" >&2
  exit 1
fi
printf 'ok: exactly one base-reset step and one proof step\n'

reset_if=$(extract_step_field "$reset_name" if)
if [ "$reset_if" != "github.event_name == 'pull_request'" ]; then
  printf "FAIL: base-reset if: must be exactly github.event_name == 'pull_request' (got %s)\n" "$reset_if" >&2
  exit 1
fi
printf 'ok: base-reset runs only on pull requests\n'

order_file="$tmp/review-step-order.txt"
review_step_order > "$order_file"
# 'Verify proof wiring' is the SINGLE permitted step between the base reset
# and the proof: it runs the base-pinned verifier that checks this workflow.
# Any other step, named or unnamed, fails closed below.
next_step=$(awk -v want="$reset_name" '
  $0 == want { getline nxt; print (nxt == "" ? "<none>" : nxt); exit }
' "$order_file")
if [ "$next_step" = 'Verify proof wiring' ]; then
  next_step=$(awk -v want='Verify proof wiring' '
    $0 == want { getline nxt; print (nxt == "" ? "<none>" : nxt); exit }
  ' "$order_file")
fi
if [ "$next_step" != 'Prove review gate step conditions' ]; then
  printf 'FAIL: a step runs between the base reset and the proof: %s\n' "$next_step" >&2
  exit 1
fi
printf 'ok: the proof is the immediately following step after the base reset\n'

# The verifier step is REQUIRED, not merely permitted: it is the only check
# comparing the head review-job if: to base. Assert its count, run and env
# here in the base-pinned proof so a PR cannot delete or neuter it silently.
verify_count=$(grep -cE '^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$' "$workflow" || true)
if [ "$verify_count" -ne 1 ]; then
  printf 'FAIL: expected exactly one Verify proof wiring step\n' >&2
  exit 1
fi
verify_run=$(extract_step_field 'Verify proof wiring' run)
if [ "$verify_run" != 'bash .github/scripts/verify-proof-wiring.sh' ]; then
  printf 'FAIL: Verify proof wiring run must be exactly bash .github/scripts/verify-proof-wiring.sh\n' >&2
  exit 1
fi
verify_if=$(extract_step_field 'Verify proof wiring' if)
if [ -n "$verify_if" ]; then
  printf 'FAIL: Verify proof wiring step may not carry an if: condition\n' >&2
  exit 1
fi
verify_block=$(step_block 'Verify proof wiring')
if ! printf '%s\n' "$verify_block" | grep -qF 'BASE_SHA: ${{ github.event.pull_request.base.sha }}' \
  || ! printf '%s\n' "$verify_block" | grep -qF 'HEAD_SHA: ${{ github.event.pull_request.head.sha }}'; then
  printf 'FAIL: Verify proof wiring env must bind BASE_SHA and HEAD_SHA to the PR SHAs\n' >&2
  exit 1
fi
printf 'ok: the wiring verifier step is present, pinned and bound to the PR SHAs\n'

# Self-healing allowlist guard. During the introducing PR the verifier is new,
# so it is absent from base and this block is inert: the file comes from HEAD.
# From the merge onward base contains it, and the HEAD-restore allowlist entry
# must never hand the proof a different copy.
if [ -n "$GITHUB_EVENT_PATH" ] && [ -f "$GITHUB_EVENT_PATH" ]; then
  pr_base_sha=$(jq -r '.pull_request.base.sha // empty' "$GITHUB_EVENT_PATH")
  if [ -n "$pr_base_sha" ] \
    && git cat-file -e "$pr_base_sha:.github/scripts/verify-proof-wiring.sh" 2>/dev/null; then
    want_blob=$(git rev-parse "$pr_base_sha:.github/scripts/verify-proof-wiring.sh")
    got_blob=$(git hash-object "$root/.github/scripts/verify-proof-wiring.sh")
    if [ "$want_blob" != "$got_blob" ]; then
      printf 'FAIL: allowlist restored a non-base copy of verify-proof-wiring.sh\n' >&2
      exit 1
    fi
  fi
fi
printf 'ok: verifier script matches the base copy when one exists\n'

raw_run_lines "$reset_name" > "$tmp/reset-run-raw.txt"
# Emit only executable run lines. A comment outside quotes, a heredoc body and
# a ':' no-op argument are not executable shell; they must never satisfy a
# structural assertion about the reset.
clean_run_lines() {
  awk '
    function strip_comment(s,   i, c, q, out) {
      q = ""; out = ""
      for (i = 1; i <= length(s); i++) {
        c = substr(s, i, 1)
        if (q == "" && (c == "\"" || c == "\047")) { q = c; out = out c; continue }
        if (q != "" && c == q) { q = ""; out = out c; continue }
        if (q == "" && c == "#") break
        out = out c
      }
      return out
    }
    {
      line = strip_comment($0)
      trimmed = line
      sub(/^[[:space:]]*/, "", trimmed)
      if (heredoc != "") {
        if (trimmed == heredoc) heredoc = ""
        next
      }
      if (trimmed ~ /^:/ || trimmed == "") next
      if (line ~ /<<-?[[:space:]]*[\047"]?[A-Za-z_][A-Za-z0-9_]*/) {
        hd = line
        sub(/^.*<<-?[[:space:]]*[\047"]?/, "", hd)
        sub(/[^A-Za-z0-9_].*$/, "", hd)
        heredoc = hd
      }
      print line
    }
  ' "$1"
}
clean_run_lines "$tmp/reset-run-raw.txt" > "$tmp/reset-run-clean.txt"
require_raw_command() {
  local needle="$1"
  if ! awk -v needle="$needle" '
    { line = $0; sub(/^[[:space:]]*/, "", line) }
    index(line, needle) == 1 && index(line, "echo") == 0 { found = 1; exit }
    END { exit !found }
  ' "$tmp/reset-run-clean.txt"; then
    printf 'FAIL: base-reset run has no executable line for %s\n' "$needle" >&2
    exit 1
  fi
}
for needle in \
  'rm -rf -- .github/scripts' \
  'git checkout "$BASE_SHA" -- .github/scripts' \
  'add_status=$(git diff --name-status "$BASE_SHA" HEAD -- "$f")' \
  'git cat-file -e "$BASE_SHA:$f" || git checkout HEAD -- "$f"'
do
  require_raw_command "$needle"
done
if ! grep -qF '::error::$f is absent from base and not added by this PR; refusing HEAD fallback' "$tmp/reset-run-clean.txt"; then
  printf 'FAIL: base-reset run is missing the named HEAD-fallback error\n' >&2
  exit 1
fi
# The checkout must be guarded in the SAME command. Match it ANYWHERE in the
# comment-stripped line: a brace wrapper or a false-or prefix must not let an
# embedded unguarded checkout past the check.
if awk '
  {
    line = $0; sub(/^[[:space:]]*/, "", line)
    rest = line
    while ((co = index(rest, "git checkout HEAD --")) > 0) {
      prefix = substr(rest, 1, co - 1)
      cmd = prefix
      sub(/^.*[;{}]/, "", cmd)
      if (index(cmd, "git cat-file -e \"$BASE_SHA:$f\"") == 0) { bad = 1; exit }
      rest = substr(rest, co + 1)
    }
  }
  END { exit !bad }
' "$tmp/reset-run-clean.txt"; then
  printf 'FAIL: base-reset step has an unguarded HEAD checkout\n' >&2
  exit 1
fi
printf 'ok: base-reset run is validated on raw executable lines and rejects unguarded HEAD checkouts\n'

allow_restored_from_head='.github/scripts/review-prompt.txt .github/scripts/enforce-review-verdict.sh .github/scripts/enforce-review-verdict.jq .github/scripts/test-enforce-verdict.sh .github/scripts/verify-proof-wiring.sh .github/scripts/check-review-output.sh .github/scripts/test-review-gate.sh .github/scripts/test-review-input-wiring.sh .github/scripts/verify-enforcer-blobs.sh'
# Structural proof of the reset: every script on disk after the reset must be
# the base blob. A substring check cannot see git-show/cp/curl/heredoc writes;
# comparing blobs can. Inert when the event has no base commit.
pr_base_for_scripts=''
if [ -n "$GITHUB_EVENT_PATH" ] && [ -f "$GITHUB_EVENT_PATH" ]; then
  pr_base_for_scripts=$(jq -r '.pull_request.base.sha // empty' "$GITHUB_EVENT_PATH")
fi
if [ -n "$pr_base_for_scripts" ] \
  && git cat-file -e "$pr_base_for_scripts^{commit}" 2>/dev/null; then
  for path in "$root"/.github/scripts/*; do
    [ -f "$path" ] || continue
    rel=${path#"$root"/}
    if git cat-file -e "$pr_base_for_scripts:$rel" 2>/dev/null; then
      want_blob=$(git rev-parse "$pr_base_for_scripts:$rel")
      got_blob=$(git hash-object "$path")
      if [ "$want_blob" != "$got_blob" ]; then
        printf 'FAIL: %s does not match the base blob after the reset\n' "$rel" >&2
        exit 1
      fi
    else
      case " $allow_restored_from_head " in
        *" $rel "*) ;;
        *) printf 'FAIL: %s is absent from base and not allowlisted\n' "$rel" >&2; exit 1 ;;
      esac
      want_blob=$(git rev-parse "HEAD:$rel" 2>/dev/null || true)
      got_blob=$(git hash-object "$path")
      if [ "$want_blob" != "$got_blob" ]; then
        printf 'FAIL: %s does not match the HEAD blob after the allowlist restore\n' "$rel" >&2
        exit 1
      fi
    fi
  done
fi
printf 'ok: every .github/scripts file matches its base or allowlisted HEAD blob\n'

proof_if=$(extract_step_field 'Prove review gate step conditions' if)
if [ -n "$proof_if" ]; then
  printf 'FAIL: proof step must have no if: condition (got %s)\n' "$proof_if" >&2
  exit 1
fi
proof_run=$(extract_step_field 'Prove review gate step conditions' run)
if [ "$proof_run" != 'bash .github/scripts/test-review-gate.sh' ]; then
  printf 'FAIL: proof step run must be exactly bash .github/scripts/test-review-gate.sh (got %s)\n' "$proof_run" >&2
  exit 1
fi
printf 'ok: proof step is in the review job, has no if: and runs the pinned script\n'

proof_block=$(step_block 'Prove review gate step conditions')
if [ -z "$proof_block" ]; then
  printf 'FAIL: no proof step block in the review job\n' >&2
  exit 1
fi
review_block="$tmp/review-job-block.txt"
review_job_block > "$review_block"
if grep -E 'BASH_ENV|SHELLOPTS' "$review_block" | grep -qvE 'GITHUB_ENV'; then
  printf 'FAIL: review job may not set BASH_ENV or SHELLOPTS anywhere\n' >&2
  exit 1
fi
if grep -E 'BASH_ENV|SHELLOPTS' "$workflow" | grep -qvE 'GITHUB_ENV'; then
  printf 'FAIL: workflow may not set BASH_ENV or SHELLOPTS anywhere\n' >&2
  exit 1
fi
if grep -E 'BASH_ENV|SHELLOPTS' "$review_block" \
  | grep -qE '>>?[[:space:]]*"?\$GITHUB_ENV"?'; then
  printf 'FAIL: a step appends BASH_ENV or SHELLOPTS to GITHUB_ENV\n' >&2
  exit 1
fi
proof_keys=$(printf '%s\n' "$proof_block" | awk '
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
    name|shell|run) ;;
    *) printf 'FAIL: proof step has unexpected key %s\n' "$key" >&2; exit 1 ;;
  esac
done <<< "$proof_keys"
proof_shell=$(extract_step_field 'Prove review gate step conditions' shell)
if [ "$proof_shell" != 'bash' ]; then
  printf 'FAIL: proof step shell must be exactly bash (got %s)\n' "$proof_shell" >&2
  exit 1
fi
printf 'ok: proof step keys and shell are restricted\n'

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
  cond=${cond%%#*}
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

enforce_block=$(step_block "$enforce_step")

if [ -z "$enforce_block" ]; then
  printf 'FAIL: no Enforce step block for %s\n' "$enforce_step" >&2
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

# Proof of hermetic fixtures: a child must never inherit CI's real event path.
if [ -n "${WRKHSE_FIXTURE_CHILD:-}" ] \
  && [ -n "${GITHUB_EVENT_PATH:-}" ] \
  && [[ "$GITHUB_EVENT_PATH" != "$root/"* ]]; then
  printf 'FAIL: fixture child inherited a foreign GITHUB_EVENT_PATH\n' >&2
  exit 1
fi
# Every fixture runs a COPY of this proof. A positive fixture's copy passes
# every real check and would otherwise re-enter the fixture section forever,
# so children stop here after the real assertions have run.
if [ -n "${WRKHSE_FIXTURE_CHILD:-}" ]; then
  printf 'ok: child proof run, fixtures skipped\n'
  exit 0
fi
# Negative fixtures for the restored reset trigger: run a copy of this
# proof against a mutated workflow in a fake repo, so the exact assertion
# is exercised without touching the real workflow.
mutate_reset_if() {
  local mode="$1" target="$2"
  mkdir -p "$target/.github/workflows" "$target/.github/scripts"
  awk -v mode="$mode" '
    BEGIN {
      reset = "^[[:space:]]*-[[:space:]]*name:[[:space:]]*"
      reset = reset "Pin review scripts to the base commit[[:space:]]*$"
    }
    $0 ~ reset { in_step = 1; print; next }
    in_step && $0 ~ /^[[:space:]]*-[[:space:]]/ { in_step = 0 }
    in_step && $0 ~ /^[[:space:]]*if:/ {
      if (mode == "changed") sub(/pull_request/, "push")
      if (mode == "missing") next
    }
    { print }
  ' "$workflow" > "$target/.github/workflows/check.yml"
  cp -- "$root/.github/scripts/test-review-gate.sh" \
    "$target/.github/scripts/"
}

mutate_reset_if changed "$tmp/reset-if-changed"
changed_status=0
bash "$tmp/reset-if-changed/.github/scripts/test-review-gate.sh" \
  > "$tmp/reset-if-changed.out" 2>&1 || changed_status=$?
if [ "$changed_status" -ne 1 ]; then
  printf 'FAIL: a changed reset if: was accepted (exit %s)\n' \
    "$changed_status" >&2
  exit 1
fi
first_fail=$(grep -F 'FAIL:' "$tmp/reset-if-changed.out" | head -1)
case "$first_fail" in
  'FAIL: base-reset if: must be exactly'*) ;;
  *) printf 'FAIL: wrong named error for a changed reset if:\n' >&2
     exit 1 ;;
esac

mutate_reset_if missing "$tmp/reset-if-missing"
missing_status=0
bash "$tmp/reset-if-missing/.github/scripts/test-review-gate.sh" \
  > "$tmp/reset-if-missing.out" 2>&1 || missing_status=$?
if [ "$missing_status" -ne 1 ]; then
  printf 'FAIL: a missing reset if: was accepted (exit %s)\n' \
    "$missing_status" >&2
  exit 1
fi
first_fail=$(grep -F 'FAIL:' "$tmp/reset-if-missing.out" | head -1)
case "$first_fail" in
  'FAIL: base-reset if: must be exactly'*) ;;
  *) printf 'FAIL: wrong named error for a missing reset if:\n' >&2
     exit 1 ;;
esac
printf 'ok: changed and missing reset if: both fail the proof\n'

# Negative fixtures for the remaining hardened proofs. Each copies the real
# workflow and the full scripts tree into a fake repo, mutates only the
# workflow copy, and requires the named FAIL line from that copy. The whole
# tree must be present so the base-blob guard resolves inside the fake repo.
make_proof_fixture() {
  mkdir -p "$1/.github/workflows" "$1/.github/scripts"
  cp -- "$workflow" "$1/.github/workflows/check.yml"
  cp -- "$root/.github/scripts/"* "$1/.github/scripts/"
}

expect_fixture_fail() {
  local name="$1" target="$2" needle="$3"
  local status=0 base_sha
  (
    cd "$target"
    git init -q
    git config user.name 'Proof Fixture'
    git config user.email 'proof-fixture@example.invalid'
    git add .github
    git -c commit.gpgsign=false commit -q -m 'base'
  )
  base_sha=$(git -C "$target" rev-parse HEAD)
  printf '{"pull_request":{"base":{"sha":"%s"}}}' "$base_sha" > "$target/fixture-event.json"
  (
    cd "$target"
    WRKHSE_FIXTURE_CHILD=1 GITHUB_EVENT_PATH="$target/fixture-event.json" BASE_SHA="$base_sha" \
      bash "$target/.github/scripts/test-review-gate.sh" > "$tmp/$name.out" 2>&1
  ) || status=$?
  if [ "$status" -ne 1 ]; then
    printf 'FAIL: %s fixture exited %s, expected exactly 1\n' "$name" "$status" >&2
    exit 1
  fi
  if ! grep -qxF -- "$needle" "$tmp/$name.out"; then
    printf 'FAIL: %s fixture did not emit the exact named error: %s\n' "$name" "$needle" >&2
    exit 1
  fi
  printf 'ok: %s fixture rejected by name\n' "$name"
}

# A new named step between the base reset and the proof must be rejected by name.
make_proof_fixture "$tmp/step-between"
awk -v reset='Pin review scripts to the base commit' -v proof='Prove review gate step conditions' '
  $0 ~ ("^[[:space:]]*-[[:space:]]*name:[[:space:]]*" reset "[[:space:]]*$") { in_reset = 1 }
  in_reset && $0 ~ ("^[[:space:]]*-[[:space:]]*name:[[:space:]]*" proof "[[:space:]]*$") {
    print "      - run: git checkout HEAD -- .github/scripts"
    print "        shell: bash"
    in_reset = 0
  }
  { print }
' "$workflow" > "$tmp/step-between/.github/workflows/check.yml"
expect_fixture_fail step-between "$tmp/step-between" \
  'FAIL: a step runs between the base reset and the proof: run: git checkout HEAD -- .github/scripts'

# Commenting out the whole-tree removal leaves no executable rm -rf line.
make_proof_fixture "$tmp/comment-reset"
awk '
  /rm -rf -- \.github\/scripts/ { print "# " $0; next }
  { print }
' "$workflow" > "$tmp/comment-reset/.github/workflows/check.yml"
expect_fixture_fail comment-reset "$tmp/comment-reset" \
  'FAIL: base-reset run has no executable line for rm -rf -- .github/scripts'

# A raw HEAD checkout outside the same-line cat-file guard must be rejected.
make_proof_fixture "$tmp/unguarded-head"
awk '
  /git status --short -- \.github\/scripts/ {
    print
    print "          git checkout HEAD -- \"$f\""
    next
  }
  { print }
' "$workflow" > "$tmp/unguarded-head/.github/workflows/check.yml"
expect_fixture_fail unguarded-head "$tmp/unguarded-head" \
  'FAIL: base-reset step has an unguarded HEAD checkout'

# A job-level BASH_ENV in the review job must be rejected anywhere.
make_proof_fixture "$tmp/job-bash-env"
awk '
  /^  review:/ { in_review = 1; print; next }
  in_review && !inserted && /^    env:[[:space:]]*$/ {
    print "    env:"
    print "      BASH_ENV: /tmp/evil"
    inserted = 1
  }
  { print }
' "$workflow" > "$tmp/job-bash-env/.github/workflows/check.yml"
expect_fixture_fail job-bash-env "$tmp/job-bash-env" \
  'FAIL: review job may not set BASH_ENV or SHELLOPTS anywhere'

make_proof_fixture "$tmp/githubenvironment"
awk '
  /^  review:/ { in_review = 1; print; next }
  in_review && /^  [^[:space:]#]/ { in_review = 0 }
  in_review && /^      - uses: actions\/checkout/ && !done { print; print "      - name: Poison bash env"; print "        shell: bash"; print "        run: echo BASH_ENV=/tmp/evil >> \"$GITHUB_ENV\""; done = 1; next }
  { print }
' "$workflow" > "$tmp/githubenvironment/.github/workflows/check.yml"
expect_fixture_fail githubenvironment "$tmp/githubenvironment" \
  'FAIL: a step appends BASH_ENV or SHELLOPTS to GITHUB_ENV'

# The verifier step is required: deleting it must fail the count assertion.
make_proof_fixture "$tmp/verify-deleted"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$/ { dropping = 1; next }
  dropping && /^[[:space:]]*-[[:space:]]+(name|uses|run|id):/ { dropping = 0 }
  dropping { next }
  { print }
' "$workflow" > "$tmp/verify-deleted/.github/workflows/check.yml"
expect_fixture_fail verify-deleted "$tmp/verify-deleted" \
  'FAIL: expected exactly one Verify proof wiring step'

# A no-op verifier run must fail the exact-run assertion.
make_proof_fixture "$tmp/verify-noop"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$/ { in_verify = 1; print; next }
  in_verify && /^[[:space:]]*-[[:space:]]+(name|uses|run|id):/ { in_verify = 0 }
  in_verify && index($0, "bash .github/scripts/verify-proof-wiring.sh") { print "        run: true"; next }
  { print }
' "$workflow" > "$tmp/verify-noop/.github/workflows/check.yml"
expect_fixture_fail verify-noop "$tmp/verify-noop" \
  'FAIL: Verify proof wiring run must be exactly bash .github/scripts/verify-proof-wiring.sh'

# Binding BASE_SHA to the head SHA must fail the env-binding assertion.
make_proof_fixture "$tmp/verify-wrong-base"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$/ { in_verify = 1; print; next }
  in_verify && /^[[:space:]]*-[[:space:]]+(name|uses|run|id):/ { in_verify = 0 }
  in_verify && index($0, "pull_request.base.sha") { print "        BASE_SHA: ${{ github.event.pull_request.head.sha }}"; next }
  { print }
' "$workflow" > "$tmp/verify-wrong-base/.github/workflows/check.yml"
expect_fixture_fail verify-wrong-base "$tmp/verify-wrong-base" \
  'FAIL: Verify proof wiring env must bind BASE_SHA and HEAD_SHA to the PR SHAs'

# A heredoc body is not an executable command, even though it repeats the text.
make_proof_fixture "$tmp/reset-heredoc"
awk '
  /rm -rf -- \.github\/scripts/ {
    print "          cat <<\047EOF\047"
    print "          rm -rf -- .github/scripts"
    print "          EOF"
    next
  }
  { print }
' "$workflow" > "$tmp/reset-heredoc/.github/workflows/check.yml"
expect_fixture_fail reset-heredoc "$tmp/reset-heredoc" \
  'FAIL: base-reset run has no executable line for rm -rf -- .github/scripts'

# A quoted ':' no-op argument must not count as the removal command.
make_proof_fixture "$tmp/reset-noop"
awk '
  /rm -rf -- \.github\/scripts/ {
    print "          : \047rm -rf -- .github/scripts\047"
    next
  }
  { print }
' "$workflow" > "$tmp/reset-noop/.github/workflows/check.yml"
expect_fixture_fail reset-noop "$tmp/reset-noop" \
  'FAIL: base-reset run has no executable line for rm -rf -- .github/scripts'

# A guard demoted to a comment must not protect the HEAD checkout.
make_proof_fixture "$tmp/checkout-comment"
awk '
  index($0, "|| git checkout HEAD --") {
    print
    print "          git checkout HEAD -- \"$f\" # git cat-file -e \"$BASE_SHA:$f\" ||"
    next
  }
  { print }
' "$workflow" > "$tmp/checkout-comment/.github/workflows/check.yml"
expect_fixture_fail checkout-comment "$tmp/checkout-comment" \
  'FAIL: base-reset step has an unguarded HEAD checkout'

# An if: on the verifier step must be rejected by name.
make_proof_fixture "$tmp/verify-if-false"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$/ {
    print
    print "        if: false"
    next
  }
  { print }
' "$workflow" > "$tmp/verify-if-false/.github/workflows/check.yml"
expect_fixture_fail verify-if-false "$tmp/verify-if-false" \
  'FAIL: Verify proof wiring step may not carry an if: condition'

# A brace-wrapped unguarded checkout must not slip past the guard check.
make_proof_fixture "$tmp/checkout-braces"
awk '
  index($0, "|| git checkout HEAD --") {
    print
    print "          { git checkout HEAD -- \"$f\"; }"
    next
  }
  { print }
' "$workflow" > "$tmp/checkout-braces/.github/workflows/check.yml"
expect_fixture_fail checkout-braces "$tmp/checkout-braces" \
  'FAIL: base-reset step has an unguarded HEAD checkout'

# A false-or prefix is not the cat-file guard either.
make_proof_fixture "$tmp/checkout-false-or"
awk '
  index($0, "|| git checkout HEAD --") {
    print
    print "          false || git checkout HEAD -- \"$f\""
    next
  }
  { print }
' "$workflow" > "$tmp/checkout-false-or/.github/workflows/check.yml"
expect_fixture_fail checkout-false-or "$tmp/checkout-false-or" \
  'FAIL: base-reset step has an unguarded HEAD checkout'

# The allowlist guard needs real git history: base holds the verifier and the
# head restores a different copy. Run the proof from inside that repo with a
# synthetic pull-request event, and require the named FAIL line.
expect_git_fixture_fail() {
  local name="$1" target="$2" event="$3" needle="$4"
  local status=0 base_sha
  cp -- "$event" "$target/fixture-event.json"
  base_sha=$(jq -r '.pull_request.base.sha // empty' "$target/fixture-event.json")
  (
    cd "$target"
    WRKHSE_FIXTURE_CHILD=1 GITHUB_EVENT_PATH="$target/fixture-event.json" \
      BASE_SHA="$base_sha" GITHUB_REPOSITORY=wrkhse/tack \
      bash "$target/.github/scripts/test-review-gate.sh"
  ) > "$tmp/$name.out" 2>&1 || status=$?
  if [ "$status" -ne 1 ]; then
    printf 'FAIL: %s fixture exited %s, expected exactly 1\n' "$name" "$status" >&2
    exit 1
  fi
  if ! grep -qxF -- "$needle" "$tmp/$name.out"; then
    printf 'FAIL: %s fixture did not emit the exact named error: %s\n' "$name" "$needle" >&2
    exit 1
  fi
  printf 'ok: %s fixture rejected by name\n' "$name"
}

make_proof_fixture "$tmp/allowlist-restores-verifier-from-HEAD"
cp -- "$root/.github/scripts/verify-proof-wiring.sh" \
  "$tmp/allowlist-restores-verifier-from-HEAD/.github/scripts/verify-proof-wiring.sh"
(
  cd "$tmp/allowlist-restores-verifier-from-HEAD"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
base_sha=$(git -C "$tmp/allowlist-restores-verifier-from-HEAD" rev-parse HEAD)
printf '# PR-supplied copy\n' >> "$tmp/allowlist-restores-verifier-from-HEAD/.github/scripts/verify-proof-wiring.sh"
(
  cd "$tmp/allowlist-restores-verifier-from-HEAD"
  git add .github
  git -c commit.gpgsign=false commit -q -m 'head restores verifier'
)
head_sha=$(git -C "$tmp/allowlist-restores-verifier-from-HEAD" rev-parse HEAD)
if [ "$head_sha" = "$base_sha" ]; then
  printf 'FAIL: allowlist fixture head equals base\n' >&2
  exit 1
fi
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$base_sha" > "$tmp/allowlist-event.json"
expect_git_fixture_fail allowlist-restores-verifier-from-HEAD \
  "$tmp/allowlist-restores-verifier-from-HEAD" "$tmp/allowlist-event.json" \
  'FAIL: allowlist restored a non-base copy of verify-proof-wiring.sh'

# continue-on-error: false is benign and must pass the narrowed check.
make_proof_fixture "$tmp/continue-on-error-false-pass"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$/ {
    print
    print "        continue-on-error: false"
    next
  }
  { print }
' "$workflow" > "$tmp/continue-on-error-false-pass/.github/workflows/check.yml"
(
  cd "$tmp/continue-on-error-false-pass"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
base_sha=$(git -C "$tmp/continue-on-error-false-pass" rev-parse HEAD)
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$base_sha" > "$tmp/continue-on-error-false-pass/fixture-event.json"
continue_status=0
(
  cd "$tmp/continue-on-error-false-pass"
  WRKHSE_FIXTURE_CHILD=1 GITHUB_EVENT_PATH="$tmp/continue-on-error-false-pass/fixture-event.json" BASE_SHA="$base_sha" \
    bash "$tmp/continue-on-error-false-pass/.github/scripts/test-review-gate.sh" \
    > "$tmp/continue-on-error-false-pass.out" 2>&1
) || continue_status=$?
if [ "$continue_status" -ne 0 ]; then
  printf 'FAIL: continue-on-error false fixture exited %s, expected 0\n' \
    "$continue_status" >&2
  exit 1
fi
if ! grep -qxF 'ok: no job sets continue-on-error to anything other than false' \
  "$tmp/continue-on-error-false-pass.out"; then
  printf 'FAIL: continue-on-error false fixture missing exact ok line\n' >&2
  exit 1
fi
printf 'ok: continue-on-error false passes the narrowed check\n'

# A git-show restore in the reset run cannot be seen by a substring check of
# the run text; blob equality must still reject the script that differs from base.
make_proof_fixture "$tmp/restore-git-show"
(
  cd "$tmp/restore-git-show"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
restore_show_base_sha=$(git -C "$tmp/restore-git-show" rev-parse HEAD)
printf '# PR-supplied copy\n' >> "$tmp/restore-git-show/.github/scripts/test-review-gate.sh"
(
  cd "$tmp/restore-git-show"
  git add .github
  git -c commit.gpgsign=false commit -q -m 'head restores proof script'
)
restore_show_head_sha=$(git -C "$tmp/restore-git-show" rev-parse HEAD)
if [ "$restore_show_head_sha" = "$restore_show_base_sha" ]; then
  printf 'FAIL: restore-git-show fixture head equals base\n' >&2
  exit 1
fi
awk '
  /git status --short -- \.github\/scripts/ {
    print
    print "          git show HEAD:.github/scripts/test-review-gate.sh > .github/scripts/test-review-gate.sh"
    next
  }
  { print }
' "$workflow" > "$tmp/restore-git-show/.github/workflows/check.yml"
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$restore_show_base_sha" > "$tmp/restore-git-show-event.json"
expect_git_fixture_fail restore-git-show \
  "$tmp/restore-git-show" "$tmp/restore-git-show-event.json" \
  'FAIL: .github/scripts/test-review-gate.sh does not match the base blob after the reset'

# A cp restore of a PR-supplied script must be caught by blob equality even
# though the reset run only shows a file copy, not a base checkout.
make_proof_fixture "$tmp/restore-cp"
(
  cd "$tmp/restore-cp"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
restore_cp_base_sha=$(git -C "$tmp/restore-cp" rev-parse HEAD)
printf '# PR-supplied copy\n' >> "$tmp/restore-cp/.github/scripts/test-review-gate.sh"
printf '# PR-supplied copy\n' > "$tmp/pr-supplied.sh"
(
  cd "$tmp/restore-cp"
  git add .github
  git -c commit.gpgsign=false commit -q -m 'head restores proof script'
)
restore_cp_head_sha=$(git -C "$tmp/restore-cp" rev-parse HEAD)
if [ "$restore_cp_head_sha" = "$restore_cp_base_sha" ]; then
  printf 'FAIL: restore-cp fixture head equals base\n' >&2
  exit 1
fi
awk '
  /git status --short -- \.github\/scripts/ {
    print
    print "          cp \"$tmp/pr-supplied.sh\" .github/scripts/test-review-gate.sh"
    next
  }
  { print }
' "$workflow" > "$tmp/restore-cp/.github/workflows/check.yml"
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$restore_cp_base_sha" > "$tmp/restore-cp-event.json"
expect_git_fixture_fail restore-cp \
  "$tmp/restore-cp" "$tmp/restore-cp-event.json" \
  'FAIL: .github/scripts/test-review-gate.sh does not match the base blob after the reset'

# A heredoc write in the reset run is not an executable line to a text scan,
# but the resulting script still differs from the base blob.
make_proof_fixture "$tmp/restore-heredoc-write"
(
  cd "$tmp/restore-heredoc-write"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
restore_heredoc_base_sha=$(git -C "$tmp/restore-heredoc-write" rev-parse HEAD)
printf '# PR-supplied copy\n' >> "$tmp/restore-heredoc-write/.github/scripts/test-review-gate.sh"
(
  cd "$tmp/restore-heredoc-write"
  git add .github
  git -c commit.gpgsign=false commit -q -m 'head restores proof script'
)
restore_heredoc_head_sha=$(git -C "$tmp/restore-heredoc-write" rev-parse HEAD)
if [ "$restore_heredoc_head_sha" = "$restore_heredoc_base_sha" ]; then
  printf 'FAIL: restore-heredoc-write fixture head equals base\n' >&2
  exit 1
fi
awk '
  /git status --short -- \.github\/scripts/ {
    print
    print "          cat > .github/scripts/test-review-gate.sh <<\047EOF\047"
    print "          # PR-supplied copy"
    print "          EOF"
    next
  }
  { print }
' "$workflow" > "$tmp/restore-heredoc-write/.github/workflows/check.yml"
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$restore_heredoc_base_sha" > "$tmp/restore-heredoc-write-event.json"
expect_git_fixture_fail restore-heredoc-write \
  "$tmp/restore-heredoc-write" "$tmp/restore-heredoc-write-event.json" \
  'FAIL: .github/scripts/test-review-gate.sh does not match the base blob after the reset'

# continue-on-error: true on a required job must be rejected by name.
make_proof_fixture "$tmp/coe-required-job"
awk '
  /^  rust:[[:space:]]*$/ { print; print "    continue-on-error: true"; next }
  { print }
' "$workflow" > "$tmp/coe-required-job/.github/workflows/check.yml"
expect_fixture_fail coe-required-job "$tmp/coe-required-job" \
  'FAIL: continue-on-error is set to a non-false value (rust:true)'

# A non-false continue-on-error, whether on a step or on a job, must fail by
# name; a comment cannot turn it back into the literal false.
make_proof_fixture "$tmp/coe-expression-gate"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Post review[[:space:]]*$/ {
    print
    print "        continue-on-error: ${{ true }}"
    next
  }
  { print }
' "$workflow" > "$tmp/coe-expression-gate/.github/workflows/check.yml"
expect_fixture_fail coe-expression-gate "$tmp/coe-expression-gate" \
  'FAIL: continue-on-error is set to a non-false value (review:${{ true }})'

make_proof_fixture "$tmp/coe-expression-job"
awk '
  /^  rust:[[:space:]]*$/ { print; print "    continue-on-error: ${{ true }}"; next }
  { print }
' "$workflow" > "$tmp/coe-expression-job/.github/workflows/check.yml"
expect_fixture_fail coe-expression-job "$tmp/coe-expression-job" \
  'FAIL: continue-on-error is set to a non-false value (rust:${{ true }})'

# A trailing '# always()' must not satisfy the always() requirement. The gate
# step's if: is replaced by a single-line condition that genuinely lacks
# always(), so only the comment could have made the check pass.
make_proof_fixture "$tmp/always-comment"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Enforce posted review verdict[[:space:]]*$/ { in_enforce = 1; print; next }
  in_enforce && /^[[:space:]]*if:[[:space:]]*>-[[:space:]]*$/ {
    print "        if: (steps.carry_forward.outputs.carried == '\''true'\'' || steps.post_review.outcome == '\''success'\'') # always()"
    in_fold = 1
    next
  }
  in_fold && /^[[:space:]]{10}[^[:space:]]/ { next }
  in_fold { in_fold = 0; in_enforce = 0 }
  { print }
' "$workflow" > "$tmp/always-comment/.github/workflows/check.yml"
expect_fixture_fail always-comment "$tmp/always-comment" \
  'FAIL: Enforce posted review verdict if: must contain always()'

# A YAML comment after a literal false is not part of the value: the narrowed
# continue-on-error check must still accept it.
# The continue-on-error key may be absent entirely: deny-by-default must accept
# a workflow that has no such key on any job or step.
make_proof_fixture "$tmp/coe-absent-pass"
(
  cd "$tmp/coe-absent-pass"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
base_sha=$(git -C "$tmp/coe-absent-pass" rev-parse HEAD)
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$base_sha" > "$tmp/coe-absent-pass/fixture-event.json"
absent_status=0
(
  cd "$tmp/coe-absent-pass"
  WRKHSE_FIXTURE_CHILD=1 GITHUB_EVENT_PATH="$tmp/coe-absent-pass/fixture-event.json" BASE_SHA="$base_sha" \
    bash "$tmp/coe-absent-pass/.github/scripts/test-review-gate.sh" \
    > "$tmp/coe-absent-pass.out" 2>&1
) || absent_status=$?
if [ "$absent_status" -ne 0 ] \
  || ! grep -qxF 'ok: no job sets continue-on-error to anything other than false' \
    "$tmp/coe-absent-pass.out"; then
  printf 'FAIL: absent continue-on-error key was rejected\n' >&2
  exit 1
fi
printf 'ok: absent continue-on-error key passes\n'
make_proof_fixture "$tmp/coe-comment-false-pass"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Post review[[:space:]]*$/ {
    print
    print "        continue-on-error: false # note"
    next
  }
  { print }
' "$workflow" > "$tmp/coe-comment-false-pass/.github/workflows/check.yml"
(
  cd "$tmp/coe-comment-false-pass"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
base_sha=$(git -C "$tmp/coe-comment-false-pass" rev-parse HEAD)
printf '{"pull_request":{"base":{"sha":"%s"}}}' "$base_sha" > "$tmp/coe-comment-false-pass/fixture-event.json"
comment_false_status=0
(
  cd "$tmp/coe-comment-false-pass"
  WRKHSE_FIXTURE_CHILD=1 GITHUB_EVENT_PATH="$tmp/coe-comment-false-pass/fixture-event.json" BASE_SHA="$base_sha" \
    bash "$tmp/coe-comment-false-pass/.github/scripts/test-review-gate.sh" \
    > "$tmp/coe-comment-false-pass.out" 2>&1
) || comment_false_status=$?
if [ "$comment_false_status" -ne 0 ] \
  || ! grep -qxF 'ok: no job sets continue-on-error to anything other than false' \
    "$tmp/coe-comment-false-pass.out"; then
  printf 'FAIL: continue-on-error false with comment was rejected\n' >&2
  exit 1
fi
printf 'ok: continue-on-error false with a comment passes\n'

# The same comment must not turn an expression back into literal false.
make_proof_fixture "$tmp/coe-comment-expression"
awk '
  /^[[:space:]]*-[[:space:]]*name:[[:space:]]*Post review[[:space:]]*$/ {
    print
    print "        continue-on-error: ${{ true }} # note"
    next
  }
  { print }
' "$workflow" > "$tmp/coe-comment-expression/.github/workflows/check.yml"
expect_fixture_fail coe-comment-expression "$tmp/coe-comment-expression" \
  'FAIL: continue-on-error is set to a non-false value (review:${{ true }})'

# Post-merge regression: base already carries the verifier and the full
# scripts tree. The base-blob guard must be self-consistent here and the child
# must pass, not exit 128 on a missing verifier or a foreign base object.
make_proof_fixture "$tmp/post-merge-base"
(
  cd "$tmp/post-merge-base"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
post_merge_base_sha=$(git -C "$tmp/post-merge-base" rev-parse HEAD)
if ! git -C "$tmp/post-merge-base" cat-file -e \
  "$post_merge_base_sha:.github/scripts/verify-proof-wiring.sh" 2>/dev/null; then
  printf 'FAIL: post-merge fixture base lacks verify-proof-wiring.sh\n' >&2
  exit 1
fi
printf '{"pull_request":{"base":{"sha":"%s"}}}' \
  "$post_merge_base_sha" > "$tmp/post-merge-base/fixture-event.json"
post_status=0
(
  cd "$tmp/post-merge-base"
  WRKHSE_FIXTURE_CHILD=1 \
    GITHUB_EVENT_PATH="$tmp/post-merge-base/fixture-event.json" \
    BASE_SHA="$post_merge_base_sha" \
    bash "$tmp/post-merge-base/.github/scripts/test-review-gate.sh"
) > "$tmp/post-merge.out" 2>&1 || post_status=$?
if [ "$post_status" -ne 0 ] \
  || ! grep -qxF 'ok: every .github/scripts file matches its base or allowlisted HEAD blob' \
    "$tmp/post-merge.out"; then
  printf 'FAIL: post-merge fixture did not pass\n' >&2
  exit 1
fi
printf 'ok: post-merge fixture passes with verify-proof-wiring.sh in base\n'

# A step inserted after the proof can rewrite the enforcer on disk; the
# pre-Enforce blob re-verification must reject it by name.
make_proof_fixture "$tmp/enforcer-rewritten"
(
  cd "$tmp/enforcer-rewritten"
  git init -q
  git config user.name 'Proof Fixture'
  git config user.email 'proof-fixture@example.invalid'
  git add .github
  git -c commit.gpgsign=false commit -q -m 'base'
)
enf_base_sha=$(git -C "$tmp/enforcer-rewritten" rev-parse HEAD)
printf '# PR-supplied enforcer\n' > "$tmp/enforcer-rewritten/.github/scripts/enforce-review-verdict.sh"
enf_status=0
(
  cd "$tmp/enforcer-rewritten"
  BASE_SHA="$enf_base_sha" bash .github/scripts/verify-enforcer-blobs.sh
) > "$tmp/enforcer-rewritten.out" 2>&1 || enf_status=$?
if [ "$enf_status" -ne 1 ] \
  || ! grep -qxF 'FAIL: .github/scripts/enforce-review-verdict.sh does not match the base blob before Enforce' \
    "$tmp/enforcer-rewritten.out"; then
  printf 'FAIL: enforcer-rewritten fixture did not emit the named error\n' >&2
  exit 1
fi
printf 'ok: enforcer-rewritten fixture rejected by name\n'
printf 'ok: the real workflow passes all hardened proof checks\n'

printf 'ok: Enforce step keys and shell are restricted\n'
