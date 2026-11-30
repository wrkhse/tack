#!/usr/bin/env bash
set -euo pipefail

# Offline fixture for verify-proof-wiring.sh. It builds a tiny git repo with
# a minimal review workflow, then points the verifier at HEAD commits that
# each carry one wiring defect. Every defect must fail closed with its exact
# named error; the unchanged workflow must pass. No network, no gh.

script_dir=$(cd "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
verifier="$script_dir/verify-proof-wiring.sh"

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

repo="$tmp/repo"
workflow="$repo/.github/workflows/check.yml"
runner="$repo/.github/scripts/verify-proof-wiring.sh"
mkdir -p "$(dirname -- "$workflow")" "$(dirname -- "$runner")"
cp "$verifier" "$runner"
chmod 755 "$runner"

git -C "$repo" init -q
git -C "$repo" config user.name 'Proof Wiring Fixture'
git -C "$repo" config user.email 'fixture@example.invalid'

# The verifier computes its root from its own location, so the copy inside the
# fixture repo makes it read that repo's workflows and git objects.
commit_workflow() {
  local message=$1
  git -C "$repo" add .github
  git -C "$repo" -c commit.gpgsign=false commit -q -m "$message"
  git -C "$repo" rev-parse HEAD
}

run_case() {
  local name=$1 expect_rc=$2 needle=$3 head_sha=$4
  local out="$tmp/$name.out" rc=0
  BASE_SHA="$base_sha" HEAD_SHA="$head_sha" bash "$runner" > "$out" 2>&1 || rc=$?
  if [ "$rc" -ne "$expect_rc" ]; then
    printf 'FAIL: %s exited %s, expected %s\n' "$name" "$rc" "$expect_rc" >&2
    cat "$out" >&2 || true
    exit 1
  fi
  grep -qxF -- "$needle" "$out" || {
    printf 'FAIL: %s did not emit exact line: %s\n' "$name" "$needle" >&2
    exit 1
  }
  printf 'ok: %s exits %s with the exact named line\n' "$name" "$expect_rc"
}

# Base workflow: a review job whose reset step is followed immediately by the
# proof step running the allowlisted script, with no continue-on-error. The
# review job's if: block is folded across lines and must be matched verbatim.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
base_sha=$(commit_workflow base)

run_case positive 0 \
  'ok: head workflow proof wiring matches the base-pinned verifier' "$base_sha"

# A) Delete the proof step.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
YAML
case_a=$(commit_workflow 'A: delete proof step')
run_case case-a 1 \
  'FAIL: proof step is absent from the head workflow' "$case_a"

# B) Add continue-on-error inside the proof step block.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        continue-on-error: true
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_b=$(commit_workflow 'B: continue-on-error')
run_case case-b 1 \
  'FAIL: proof wiring has continue-on-error' "$case_b"

# C) Point the proof step at a different script.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/other.sh
YAML
case_c=$(commit_workflow 'C: other run target')
run_case case-c 1 \
  'FAIL: proof step run target is not the allowlisted script' "$case_c"

# D) Insert an unnamed step between the reset and the proof. It has no name:,
# so the "step between" check must count every step opener, not just named ones.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - run: git checkout HEAD -- .github/scripts
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_d=$(commit_workflow 'D: unnamed step between reset and proof')
run_case case-d 1 \
  'FAIL: a step sits between the base reset and the proof' "$case_d"

# E) Weaken the review job's folded if: block (pull_request -> push).
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'push' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_e=$(commit_workflow 'E: weakened review job if')
run_case case-e 1 \
  'FAIL: review job if: differs from base' "$case_e"

# F) Alter the proof step's run text while still pointing at the allowlisted
# script, by appending an argument.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh --extra
YAML
case_f=$(commit_workflow 'F: proof run text altered with extra arg')
run_case case-f 1 \
  'FAIL: proof step run text differs from base' "$case_f"

# G) Positive allowance branch: exactly one named 'Verify proof wiring' step
# sits between the reset and the proof. It uses shell bash, runs the
# allowlisted verifier script, and binds BASE_SHA/HEAD_SHA to the PR SHAs.
# The verifier must accept this pinned step.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Verify proof wiring
        shell: bash
        run: bash .github/scripts/verify-proof-wiring.sh
        env:
          BASE_SHA: ${{ github.event.pull_request.base.sha }}
          HEAD_SHA: ${{ github.event.pull_request.head.sha }}
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_g=$(commit_workflow 'case-g: valid pinned verifier step')
run_case case-g 0 \
  'ok: head workflow proof wiring matches the base-pinned verifier' "$case_g"
printf 'ok: case-g allows a pinned verifier step between reset and proof\n'

# H) Neutralised run: same as G, but the intervening verifier step runs
# 'true' instead of the allowlisted verifier script.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Verify proof wiring
        shell: bash
        run: true
        env:
          BASE_SHA: ${{ github.event.pull_request.base.sha }}
          HEAD_SHA: ${{ github.event.pull_request.head.sha }}
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_h=$(commit_workflow 'case-h: neutralised verifier run')
run_case case-h 1 \
  'FAIL: intervening Verify proof wiring run is not the allowlisted script' "$case_h"

# I) Neutralised env: same as G, but BASE_SHA is bound to the PR head SHA
# instead of the PR base SHA.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Verify proof wiring
        shell: bash
        run: bash .github/scripts/verify-proof-wiring.sh
        env:
          BASE_SHA: ${{ github.event.pull_request.head.sha }}
          HEAD_SHA: ${{ github.event.pull_request.head.sha }}
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_i=$(commit_workflow 'case-i: neutralised verifier env')
run_case case-i 1 \
  'FAIL: intervening Verify proof wiring env is not bound to the PR SHAs' "$case_i"

# J) The review job's checkout pinned to the PR base SHA must be rejected.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.base.sha }}
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_j=$(commit_workflow 'J: checkout pinned to base SHA')
run_case case-j 1 \
  'FAIL: review job checkout is not pinned to the PR head' "$case_j"

# K) A base-SHA ref hidden under a nested key path must still be caught: the
# verifier scans the whole checkout step, not one remembered indentation.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          nested:
            ref: ${{ github.event.pull_request.base.sha }}
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_k=$(commit_workflow 'K: base ref under nested key')
run_case case-k 1 \
  'FAIL: review job checkout is not pinned to the PR head' "$case_k"

# L) A checkout that pulls a different repository leaves the proof scripts
# coming from somewhere other than this PR's repository.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
          repository: other/repo
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_l=$(commit_workflow 'L: checkout from another repository')
run_case case-l 1 \
  'FAIL: review job checkout repository is not the PR repository' "$case_l"

# M) A checkout that never disables persist-credentials leaves a write token
# in the checked-out tree.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_m=$(commit_workflow 'M: checkout without persist-credentials false')
run_case case-m 1 \
  'FAIL: review job checkout must set persist-credentials: false' "$case_m"

# N) An if: on the 'Prove review gate step conditions' proof step must be
# rejected: a skipped proof proves nothing, and the proof's own assertion
# cannot help because the step never runs.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        if: false
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_n=$(commit_workflow 'N: proof step with if: false')
run_case case-n 1 \
  'FAIL: proof step Prove review gate step conditions must have no if: condition' "$case_n"

# O) The second proof step is guarded too: an if: on 'Test review gate proof
# script' must be rejected by the always-running external verifier.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
      - name: Test review gate proof script
        if: false
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_o=$(commit_workflow 'O: proof script step with if: false')
run_case case-o 1 \
  'FAIL: proof step Test review gate proof script must have no if: condition' "$case_o"

# P) A SECOND checkout pinned to the PR base SHA must be rejected even when the
# first checkout is compliant. Every checkout is scanned, not just the first.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.base.sha }}
          persist-credentials: false
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_p=$(commit_workflow 'P: second checkout pinned to base SHA')
run_case case-p 1 \
  'FAIL: review job checkout is not pinned to the PR head' "$case_p"

# Q) A SECOND checkout from another repository must be rejected even when the
# first checkout is compliant.
cat > "$workflow" <<'YAML'
name: check
on:
  pull_request
jobs:
  review:
    if: >-
      github.event_name == 'pull_request' &&
      github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
          repository: other/repo
      - name: Pin review scripts to the base commit
        shell: bash
        run: echo base
      - name: Prove review gate step conditions
        shell: bash
        run: bash .github/scripts/test-review-gate.sh
YAML
case_q=$(commit_workflow 'Q: second checkout from another repository')
run_case case-q 1 \
  'FAIL: review job checkout repository is not the PR repository' "$case_q"

printf 'ok: all proof-wiring fixture cases passed\n'
