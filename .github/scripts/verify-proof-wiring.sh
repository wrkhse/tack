#!/usr/bin/env bash
set -euo pipefail

# Base-pinned structural verifier for the review job's proof step. It runs
# from the base scripts tree and reads the workflows at HEAD and at the base
# commit, so a pull request cannot weaken the step that proves the review gate
# conditions. Every rejection is a named, single-line error so the job log is
# diagnosable.

: "${BASE_SHA:?BASE_SHA is required}"
: "${HEAD_SHA:?HEAD_SHA is required}"

root=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

# Find the one workflow that defines the review job. Fail closed if the
# checkout does not have exactly one, so no ambiguous file is ever judged.
review_count=0
review_base=''
for wf in "$root"/.github/workflows/*.yml; do
  if grep -qE '^  review:' "$wf"; then
    review_count=$((review_count + 1))
    review_base=$(basename -- "$wf")
  fi
done
if [ "$review_count" -ne 1 ]; then
  printf 'FAIL: expected exactly one workflow with a review job, found %s\n' \
    "$review_count" >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

# Read both copies: the base tree pins the verifier, and its workflow is the
# reference the head must match. Neither copy may come from the working tree.
git show "$HEAD_SHA:.github/workflows/$review_base" > "$tmp/head.yml"
git show "$BASE_SHA:.github/workflows/$review_base" > "$tmp/base.yml"

reset_re='^[[:space:]]*-[[:space:]]*name:[[:space:]]*Pin review scripts to the base commit[[:space:]]*$'
proof_re='^[[:space:]]*-[[:space:]]*name:[[:space:]]*Prove review gate step conditions[[:space:]]*$'
# Any step opener at review-job step indentation, named or unnamed.
step_re='^[[:space:]]*-[[:space:]]'

# Bound a named step: from its name line up to the next step opener, or EOF.
proof_end() {
  local file=$1 start=$2 end='' n total
  for n in $(grep -nE "$step_re" "$file" | cut -d: -f1 || true); do
    if [ "$n" -gt "$start" ]; then
      end=$n
      break
    fi
  done
  if [ -z "$end" ]; then
    total=$(wc -l < "$file")
    end=$((total + 1))
  fi
  printf '%s\n' "$end"
}

# The first run line in a step block, with the leading "run:" stripped.
step_run() {
  awk '
    /^[ \t]*run:[ \t]*/ {
      line = $0
      sub(/^[ \t]*run:[ \t]*/, "", line)
      print line
      exit
    }
  ' "$1"
}

# The review job's if: block, including folded continuation lines.
review_if() {
  awk '
    /^  review:[ \t]*$/ { in_review=1; next }
    in_review && /^    if:/ { print; in_if=1; next }
    in_if && /^      / { print; next }
    in_if { in_if=0 }
  ' "$1"
}

# 1. The base-reset step must exist in the head workflow.
reset_lines=$(grep -nE "$reset_re" "$tmp/head.yml" || true)
reset_line=${reset_lines%%:*}
if [ -z "$reset_line" ]; then
  printf 'FAIL: base-reset step is absent from the head workflow\n' >&2
  exit 1
fi

# 2. Exactly one proof step, named verbatim, must exist in the head workflow.
proof_count=$(grep -cE "$proof_re" "$tmp/head.yml" || true)
if [ "$proof_count" -ne 1 ]; then
  printf 'FAIL: proof step is absent from the head workflow\n' >&2
  exit 1
fi
proof_lines=$(grep -nE "$proof_re" "$tmp/head.yml" || true)
proof_line=${proof_lines%%:*}

# Isolate both proof step blocks and read their run lines.
head_end=$(proof_end "$tmp/head.yml" "$proof_line")
awk -v s="$proof_line" -v e="$head_end" 'NR >= s && NR < e' \
  "$tmp/head.yml" > "$tmp/head-proof-block"
head_run=$(step_run "$tmp/head-proof-block")

base_proof_line=$(grep -nE "$proof_re" "$tmp/base.yml" | head -n1 | cut -d: -f1 || true)
base_end=$(proof_end "$tmp/base.yml" "$base_proof_line")
awk -v s="$base_proof_line" -v e="$base_end" 'NR >= s && NR < e' \
  "$tmp/base.yml" > "$tmp/base-proof-block"
base_run=$(step_run "$tmp/base-proof-block")

# 3. The run target must be the allowlisted script; trailing args may follow.
if ! printf '%s\n' "$head_run" | grep -qE '^bash \.github/scripts/test-review-gate\.sh([[:space:]]|$)'; then
  printf 'FAIL: proof step run target is not the allowlisted script\n' >&2
  exit 1
fi

# 4. The run text must equal the base's, verbatim.
if [ "$head_run" != "$base_run" ]; then
  printf 'FAIL: proof step run text differs from base\n' >&2
  exit 1
fi

# 5. No continue-on-error from the reset through the end of the proof step.
awk -v s="$reset_line" -v e="$head_end" 'NR >= s && NR < e' \
  "$tmp/head.yml" > "$tmp/wiring-block"
if grep -q 'continue-on-error:' "$tmp/wiring-block"; then
  printf 'FAIL: proof wiring has continue-on-error\n' >&2
  exit 1
fi

# 6. The proof must follow the reset, with exactly one permitted step between
# them: 'Verify proof wiring' runs this base-pinned verifier, so the allowance
# is deliberate and bounded. Every other step opener counts, including an
# unnamed "- run:" or "- uses:" step, and fails closed.
verify_re='^[[:space:]]*-[[:space:]]*name:[[:space:]]*Verify proof wiring[[:space:]]*$'
next_line=''
for n in $(grep -nE "$step_re" "$tmp/head.yml" | cut -d: -f1 || true); do
  if [ "$n" -gt "$reset_line" ]; then next_line=$n; break; fi
done
if [ -n "$next_line" ] && awk -v n="$next_line" 'NR == n { print; exit }' "$tmp/head.yml" | grep -qE "$verify_re"; then
  v_end=$(proof_end "$tmp/head.yml" "$next_line")
  awk -v s="$next_line" -v e="$v_end" 'NR >= s && NR < e' "$tmp/head.yml" > "$tmp/verify-step"
  v_run=$(step_run "$tmp/verify-step")
  if [ "$v_run" != 'bash .github/scripts/verify-proof-wiring.sh' ]; then
    printf 'FAIL: intervening Verify proof wiring run is not the allowlisted script\n' >&2
    exit 1
  fi
  if ! grep -qF 'BASE_SHA: ${{ github.event.pull_request.base.sha }}' "$tmp/verify-step" \
    || ! grep -qF 'HEAD_SHA: ${{ github.event.pull_request.head.sha }}' "$tmp/verify-step"; then
    printf 'FAIL: intervening Verify proof wiring env is not bound to the PR SHAs\n' >&2
    exit 1
  fi
  for n in $(grep -nE "$step_re" "$tmp/head.yml" | cut -d: -f1 || true); do
    if [ "$n" -gt "$next_line" ]; then next_line=$n; break; fi
  done
fi
if [ "$next_line" != "$proof_line" ]; then
  printf 'FAIL: a step sits between the base reset and the proof\n' >&2
  exit 1
fi

# A skipped proof step proves nothing: the proof's own if: assertion cannot
# help, because a step with 'if: false' never runs. Only this external
# verifier, which always runs, can see the if:. Absent is the only value
# accepted for either proof step; 'if: false' is rejected by name.
#
# A proof step absent from the head is an accepted difference when the base
# fixture does not have it either; only a present step can carry a forbidden
# if:. The pinned proof step is guaranteed present by check 2 above.
for proof_step in 'Prove review gate step conditions' 'Test review gate proof script'; do
  p_line=$(grep -nE "^[[:space:]]*-[[:space:]]*name:[[:space:]]*$proof_step[[:space:]]*\$" "$tmp/head.yml" | head -n1 | cut -d: -f1 || true)
  if [ -z "$p_line" ]; then
    continue
  fi
  p_end=$(awk -v s="$p_line" -v step_re="$step_re" '
    NR <= s { next }
    $0 ~ step_re || $0 ~ /^  [A-Za-z0-9_-]+:[ \t]*$/ { print NR; found = 1; exit }
    END { if (!found) print NR + 1 }
  ' "$tmp/head.yml")
  awk -v s="$p_line" -v e="$p_end" 'NR >= s && NR < e' "$tmp/head.yml" > "$tmp/proof-if-block"
  if grep -qE '^[[:space:]]*if:[[:space:]]*' "$tmp/proof-if-block"; then
    printf 'FAIL: proof step %s must have no if: condition\n' "$proof_step" >&2
    exit 1
  fi
done
printf 'ok: both proof steps have no if: condition\n'

# 7. The review job's if: block must equal the base's, folded lines included.
review_if "$tmp/head.yml" > "$tmp/head-if"
review_if "$tmp/base.yml" > "$tmp/base-if"
if ! cmp -s "$tmp/head-if" "$tmp/base-if"; then
  printf 'FAIL: review job if: differs from base\n' >&2
  exit 1
fi

# 8. Every checkout in the review job must land on the PR head, stay in this
# repo, and leave no write credential. Scan the WHOLE of each step: a key
# under any nested path is caught, not just one remembered indentation.
sentinel='__WRKHSE_CHECKOUT_BLOCK_END__'
awk -v step_re="$step_re" -v sentinel="$sentinel" '
  function end_block() { if (in_checkout) print sentinel }
  END { end_block() }
  /^  review:[ \t]*$/ { in_review = 1; next }
  in_review && /^[^[:space:]#]/ { exit }
  in_review && /^  [^[:space:]#]/ { exit }
  in_review && $0 ~ step_re {
    end_block()
    in_checkout = ($0 ~ /^[[:space:]]*-[[:space:]]*uses:[[:space:]]*actions\/checkout/)
    if (in_checkout) print
    next
  }
  in_review && in_checkout { print }
' "$tmp/head.yml" > "$tmp/checkout-blocks"

# Each checkout block is terminated by the sentinel; check every one in
# workflow order. The zero-block guard keeps the named "no checkout" failure.
checkout_count=$(grep -cFx -- "$sentinel" "$tmp/checkout-blocks" || true)
if [ "$checkout_count" -eq 0 ]; then
  printf 'FAIL: review job has no actions/checkout step\n' >&2
  exit 1
fi

# The same three checks, applied verbatim to every checkout block.
check_checkout() {
  local checkout_step=$1
  local checkout_ref checkout_repo
  checkout_ref=$(printf '%s\n' "$checkout_step" | awk '
    /^[[:space:]]*ref:[[:space:]]*/ {
      v = $0; sub(/^[[:space:]]*ref:[[:space:]]*/, "", v); sub(/#.*$/, "", v); sub(/[[:space:]]+$/, "", v)
      print v; exit
    }')
  if [ -n "$checkout_ref" ] && [ "$checkout_ref" != '${{ github.event.pull_request.head.sha }}' ]; then
    printf 'FAIL: review job checkout is not pinned to the PR head\n' >&2
    exit 1
  fi
  checkout_repo=$(printf '%s\n' "$checkout_step" | awk '
    /^[[:space:]]*repository:[[:space:]]*/ {
      v = $0; sub(/^[[:space:]]*repository:[[:space:]]*/, "", v); sub(/#.*$/, "", v); sub(/[[:space:]]+$/, "", v)
      print v; exit
    }')
  if [ -n "$checkout_repo" ] && [ "$checkout_repo" != '${{ github.repository }}' ]; then
    printf 'FAIL: review job checkout repository is not the PR repository\n' >&2
    exit 1
  fi
  if ! printf '%s\n' "$checkout_step" | awk '
    /^[[:space:]]*persist-credentials:[[:space:]]*/ {
      v = $0; sub(/^[[:space:]]*persist-credentials:[[:space:]]*/, "", v); sub(/#.*$/, "", v); sub(/[[:space:]]+$/, "", v)
      if (v == "false") { ok = 1; exit }
    }
    END { exit !ok }'; then
    printf 'FAIL: review job checkout must set persist-credentials: false\n' >&2
    exit 1
  fi
}

block=''
checked_first=no
while IFS= read -r line || [ -n "$line" ]; do
  if [ "$line" = "$sentinel" ]; then
    if [ "$checked_first" = no ]; then
      check_checkout "$block"
      checked_first=yes
    fi
    block=''
  elif [ -z "$block" ]; then
    block=$line
  else
    block="$block"$'\n'"$line"
  fi
done < "$tmp/checkout-blocks"

printf 'ok: every review job checkout uses the PR head, this repo, no write credential\n'

printf 'ok: head workflow proof wiring matches the base-pinned verifier\n'
