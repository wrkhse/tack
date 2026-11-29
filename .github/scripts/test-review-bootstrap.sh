#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
# Find the one workflow that owns the review job; repos do not all name it
# check.yml. A missing or duplicated review job fails closed with a name.
workflows=()
for candidate in "$root"/.github/workflows/*.yml; do
  [ -f "$candidate" ] || continue
  if grep -qE '^  review:' "$candidate"; then
    workflows+=("$candidate")
  fi
done
if [ "${#workflows[@]}" -ne 1 ]; then
  printf 'FAIL: expected exactly one workflow with a review job, found %s\n' "${#workflows[@]}" >&2
  exit 1
fi
workflow="${workflows[0]}"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

# Read the shipped bootstrap loop out of the workflow, not a copy of it.
awk '
  /^      - name: Pin review scripts to the base commit$/ { in_step = 1; next }
  in_step && /^      - name:/ { exit }
  in_step && /^        run: \|[[:space:]]*$/ { in_run = 1; next }
  in_run && /^  [^[:space:]#]/ { exit }
  in_run { sub(/^          /, ""); print }
' "$workflow" > "$tmp/bootstrap.sh"

if ! grep -qF 'refusing HEAD fallback' "$tmp/bootstrap.sh"; then
  printf 'FAIL: could not read the pinned-script bootstrap run block\n' >&2
  exit 1
fi
if ! grep -qF 'rm -rf -- .github/scripts' "$tmp/bootstrap.sh"; then
  printf 'FAIL: bootstrap does not remove the PR scripts tree\n' >&2
  exit 1
fi

# The allowlist is repo-specific; read it from the shipped bootstrap step so
# the fixtures model this repo exactly.
mapfile -t allowlist < <(awk '
  /^for f in \\/ { in_list = 1; next }
  in_list && /^do$/ { exit }
  in_list {
    line = $0
    sub(/^[[:space:]]+/, "", line)
    sub(/[[:space:]]*\\$/, "", line)
    if (line != "") print line
  }
' "$tmp/bootstrap.sh")
if [ "${#allowlist[@]}" -eq 0 ]; then
  printf 'FAIL: could not read the allowlist from the bootstrap step\n' >&2
  exit 1
fi
printf 'ok: read %s allowlisted files from the bootstrap step\n' "${#allowlist[@]}"

make_repo() {
  local dir="$1" with_new="$2" drop="$3"
  mkdir -p "$dir"
  git -C "$dir" init -q
  git -C "$dir" config user.email tester
  git -C "$dir" config user.name tester
  mkdir -p "$dir/.github/scripts"
  for script in "$root"/.github/scripts/*; do
    [ -f "$script" ] || continue
    name=${script##*/}
    case "$name" in
      check-review-output.sh|test-check-review-output.sh|test-review-bootstrap.sh) continue ;;
    esac
    [ "$name" != "${drop##*/}" ] || continue
    cp -- "$script" "$dir/.github/scripts/"
  done
  printf 'base\n' > "$dir/.github/scripts/review-prompt.txt"
  git -C "$dir" add -A
  git -C "$dir" commit -qm base
  base_commit=$(git -C "$dir" rev-parse HEAD)
  if [ "$with_new" = yes ]; then
    printf 'head copy from PR\n' > "$dir/.github/scripts/check-review-output.sh"
    printf 'unlisted pr script\n' > "$dir/.github/scripts/unlisted.sh"
    printf 'PR-MODIFIED\n' > "$dir/.github/scripts/review-prompt.txt"
    git -C "$dir" add -A
    git -C "$dir" commit -qm head
  fi
  printf '%s\n' "$base_commit"
}

base=$(make_repo "$tmp/added" yes '')
(cd "$tmp/added" && BASE_SHA="$base" bash "$tmp/bootstrap.sh") \
  > "$tmp/added.out" 2>&1 || {
  cat -- "$tmp/added.out" >&2
  printf 'FAIL: bootstrap failed on the added fixture\n' >&2
  exit 1
}
grep -qF 'head copy from PR' "$tmp/added/.github/scripts/check-review-output.sh" || {
  printf 'FAIL: allowlisted A file was not restored from HEAD\n' >&2
  exit 1
}
[ ! -e "$tmp/added/.github/scripts/unlisted.sh" ] || {
  printf 'FAIL: an unlisted PR-added script survived\n' >&2
  exit 1
}
[ "$(cat -- "$tmp/added/.github/scripts/review-prompt.txt")" = base ] || {
  printf 'FAIL: a PR-modified base script did not revert to base contents\n' >&2
  exit 1
}
printf 'ok: exact base tree, allowlisted restore, no unlisted PR scripts\n'

base=$(make_repo "$tmp/absent" no "${allowlist[-1]}")
if (cd "$tmp/absent" && BASE_SHA="$base" bash "$tmp/bootstrap.sh") \
  > "$tmp/absent.out" 2>&1; then
  printf 'FAIL: an allowlisted base-absent non-A file was accepted\n' >&2
  exit 1
fi
grep -qF "${allowlist[-1]} is absent from base and not added by this PR; refusing HEAD fallback" "$tmp/absent.out" || {
  printf 'FAIL: missing named bootstrap error for the dropped allowlisted file\n' >&2
  exit 1
}
printf 'ok: an allowlisted base-absent non-A file fails closed\n'

# Discovery fails closed when no workflow owns a review job. Run a copy of
# this script from a fake root so the real discovery code, not a replica, is
# the thing under test.
no_review="$tmp/no-review"
mkdir -p "$no_review/.github/workflows" "$no_review/.github/scripts"
cp -- "$root/.github/scripts/test-review-bootstrap.sh" "$no_review/.github/scripts/"
printf 'jobs:\n  other:\n    runs-on: ubuntu-latest\n' > "$no_review/.github/workflows/check.yml"
if bash "$no_review/.github/scripts/test-review-bootstrap.sh" > "$tmp/no-review.out" 2>&1; then
  printf 'FAIL: no review job was accepted\n' >&2
  exit 1
fi
grep -qF 'expected exactly one workflow with a review job, found 0' "$tmp/no-review.out" || {
  printf 'FAIL: missing named zero-workflow error\n' >&2
  exit 1
}
printf 'ok: no review workflow fails closed\n'

two_review="$tmp/two-review"
mkdir -p "$two_review/.github/workflows" "$two_review/.github/scripts"
cp -- "$root/.github/scripts/test-review-bootstrap.sh" "$two_review/.github/scripts/"
printf 'jobs:\n  review:\n    runs-on: ubuntu-latest\n' > "$two_review/.github/workflows/check.yml"
printf 'jobs:\n  review:\n    runs-on: ubuntu-latest\n' > "$two_review/.github/workflows/docs.yml"
if bash "$two_review/.github/scripts/test-review-bootstrap.sh" > "$tmp/two-review.out" 2>&1; then
  printf 'FAIL: two review workflows were accepted\n' >&2
  exit 1
fi
grep -qF 'expected exactly one workflow with a review job, found 2' "$tmp/two-review.out" || {
  printf 'FAIL: missing named duplicate-workflow error\n' >&2
  exit 1
}
printf 'ok: two review workflows fail closed\n'

printf 'ok: review bootstrap fixtures pass\n'
