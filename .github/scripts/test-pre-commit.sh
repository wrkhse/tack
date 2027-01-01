#!/usr/bin/env bash
set -euo pipefail
# Git's own variables could point the commits below at another repository.
unset $(git rev-parse --local-env-vars)

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

export TIDY_CACHE_ROOT="$work/cache"
mkdir -p "$work/repo/.githooks" "$work/repo/.github" "$TIDY_CACHE_ROOT"
cp "$repo_root/tidy.json" "$work/repo/tidy.json"
cd "$work/repo"
git init -q -b main
git config user.email precommit@example.invalid
git config user.name precommit
cp "$repo_root/.githooks/pre-commit" .githooks/pre-commit
cp "$repo_root/.github/tidy.env" .github/tidy.env
mkdir -p .github/scripts
cp "$repo_root/.github/scripts/lint.py" .github/scripts/lint.py
chmod +x .githooks/pre-commit
git config core.hooksPath .githooks
printf '# hook selftest\n' > README.md
git add .githooks/pre-commit .github/tidy.env README.md
git commit -qm 'chore: setup'

printf 'const value={a:1};\n' > tidy-input.ts
git add tidy-input.ts
git commit -qm 'fmt: badly formatted TypeScript'
git show HEAD:tidy-input.ts | grep -q 'const value = { a: 1 };'

printf 'const = ;\n' > tidy-parse.ts
git add tidy-parse.ts
if git commit -qm 'fmt: tidy parse error' > "$work/tidyparse.out" 2>&1; then
  echo 'tidy parse error commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy format' "$work/tidyparse.out"
git restore --staged --worktree tidy-parse.ts
rm -f tidy-parse.ts

printf 'namespace a\nfn one()->u8{1}\n' > input.blood
git add input.blood
git commit -qm 'fmt: badly formatted Blood'
git show HEAD:input.blood | grep -q '^fn one() -> u8 {'

printf 'namespace a\n\nfn two(x: u8) -> u8 {\n    let y = x\n    if y == 0 { return 1 }\n    y\n}\n' > cramped.blood
git add cramped.blood
if git commit -qm 'fmt: cramped Blood' > "$work/lint.out" 2>&1; then
  echo 'cramped Blood commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'cramped.blood:5: no blank line before the guard' "$work/lint.out"
grep -q 'FAILED at lint' "$work/lint.out"
git restore --staged --worktree cramped.blood
rm -f cramped.blood

printf 'fn {\n' > parse.blood
git add parse.blood
if git commit -qm 'fmt: Blood parse error' > "$work/bloodparse.out" 2>&1; then
  echo 'Blood parse error commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at bloodier format' "$work/bloodparse.out"
git restore --staged --worktree parse.blood
rm -f parse.blood

printf 'corrupt archive\n' | tee "$TIDY_CACHE_ROOT"/bloodier-*.vsix > /dev/null
printf 'namespace b\n' > input.blood
git add input.blood
if git commit -qm 'chore: corrupted Blood formatter' > "$work/bloodsha.out" 2>&1; then
  echo 'corrupted Blood formatter commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at bloodier checksum' "$work/bloodsha.out"
git restore --staged --worktree input.blood

printf 'const value={a:1};\n' > multi-a.ts
printf 'const = ;\n' > multi-b.ts
git add multi-a.ts multi-b.ts
if git commit -qm 'fmt: multi file failure' > "$work/multi.out" 2>&1; then
  echo 'multi-file failure commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy format' "$work/multi.out"
if ! git show :multi-a.ts | grep -q 'const value = { a: 1 };'; then
  echo 'successfully formatted file was not staged' >&2
  exit 1
fi
git restore --staged --worktree multi-a.ts multi-b.ts
rm -f multi-a.ts multi-b.ts

printf 'one\n' > partial.md
git add partial.md
git commit -qm 'docs: partial base'
printf 'two\n' >> partial.md
git add partial.md
printf 'three\n' >> partial.md
if git commit -qm 'docs: partial' > "$work/partial.out" 2>&1; then
  echo 'partially staged commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'partially staged: partial.md' "$work/partial.out"
git restore --staged --worktree partial.md

printf 'const dash={a:1};\n' > --dash.ts
git add -- --dash.ts
git commit -qm 'fmt: dash filename'
git show 'HEAD:--dash.ts' | grep -q 'const dash = { a: 1 };'

for cache_dir in "$TIDY_CACHE_ROOT"/tidy-*; do
  printf 'corrupt archive\n' > "$cache_dir/tidy.tar.gz"
done
printf '# note\n' > note.md
git add note.md
if git commit -qm 'chore: corrupted cache' > "$work/sha.out" 2>&1; then
  echo 'corrupted cache commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy checksum' "$work/sha.out"
for cache_dir in "$TIDY_CACHE_ROOT"/tidy-*; do
  rm -f "$cache_dir/tidy.tar.gz"
done
for cache_dir in "$TIDY_CACHE_ROOT"/tidy-*; do
  printf 'not a tidy binary\n' > "$cache_dir/tidy"
  chmod -x "$cache_dir/tidy"
done
printf '# cached binary\n' > cache.md
git add cache.md
git commit -qm 'fmt: cached binary repair'
git show HEAD:cache.md | grep -q '# cached binary'

cp .github/tidy.env "$work/tidy.env.orig"
zeros="$(printf '0%.0s' {1..64})"
while IFS= read -r line; do
  case "$line" in
    TIDY_*SHA256=*) printf '%s\n' "${line%%=*}=$zeros" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$work/tidy.env.orig" > .github/tidy.env
git add .github/tidy.env
if git commit -qm 'chore: bad pin' > "$work/pin.out" 2>&1; then
  echo 'bad pin commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy checksum' "$work/pin.out"
if [ -f "$TIDY_CACHE_ROOT/tidy-$zeros/tidy.tar.gz" ]; then
  echo 'unverified download was cached' >&2
  exit 1
fi
git restore --staged --worktree .github/tidy.env

while IFS= read -r line; do
  case "$line" in
    TIDY_*ASSET=*) ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$work/tidy.env.orig" > .github/tidy.env
git add .github/tidy.env
if git commit -qm 'test: missing pin' > "$work/missing.out" 2>&1; then
  echo 'missing pin commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy pin' "$work/missing.out"
cp "$work/tidy.env.orig" .github/tidy.env
git restore --staged --worktree .github/tidy.env

while IFS= read -r line; do
  case "$line" in
    TIDY_*SHA256=*) printf '%s\n' "${line%%=*}=nothex" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$work/tidy.env.orig" > .github/tidy.env
git add .github/tidy.env
if git commit -qm 'test: bad sha format' > "$work/badsha.out" 2>&1; then
  echo 'bad SHA format commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy pin' "$work/badsha.out"
cp "$work/tidy.env.orig" .github/tidy.env
git restore --staged --worktree .github/tidy.env

printf '# platform\n' > platform.md
git add platform.md
if TIDY_PLATFORM=Unknown-test git commit -qm 'test: unknown platform' > "$work/platform.out" 2>&1; then
  echo 'unknown platform commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy platform' "$work/platform.out"
git restore --staged --worktree platform.md
rm -f platform.md

ones="$(printf '1%.0s' {1..64})"
while IFS= read -r line; do
  case "$line" in
    TIDY_RELEASE_BASE=*) printf '%s\n' "${line%%=*}=https://127.0.0.1:9/unreachable" ;;
    TIDY_*SHA256=*) printf '%s\n' "${line%%=*}=$ones" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$work/tidy.env.orig" > .github/tidy.env
git add .github/tidy.env
printf '# download failure\n' > download.md
git add download.md
if git commit -qm 'test: download failure' > "$work/download.out" 2>&1; then
  echo 'download failure commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at tidy download' "$work/download.out"
cp "$work/tidy.env.orig" .github/tidy.env
git restore --staged --worktree .github/tidy.env
git restore --staged --worktree download.md
rm -f download.md

# Prove the hook works under the system bash on macOS.
printf '# bash probe\n' > bash32.md
git add bash32.md
if [[ "$(uname -s)" == "Darwin" ]]; then
  /bin/bash --version
  if ! /bin/bash .githooks/pre-commit; then
    echo 'hook failed under /bin/bash' >&2
    exit 1
  fi
fi
git commit -qm 'fmt: system bash probe'

printf 'probe\n' > "$work/outside-target.md"
ln -s "$work/outside-target.md" staged-link.md
git add staged-link.md
if git commit -qm 'fmt: staged symlink md' > "$work/symlink-md.out" 2>&1; then
  echo 'staged symlink md commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at staged path' "$work/symlink-md.out"
if [[ "$(cat "$work/outside-target.md")" != 'probe' ]]; then
  echo 'tidy wrote through staged symlink md' >&2
  exit 1
fi
git restore --staged staged-link.md
rm -f staged-link.md "$work/outside-target.md"

printf 'probe\n' > "$work/mode-target.md"
ln -s "$work/mode-target.md" mode-link.md
git add mode-link.md
rm mode-link.md
printf 'plain regular file\n' > mode-link.md
if git commit -qm 'fmt: staged symlink vs regular worktree' > "$work/mode.out" 2>&1; then
  echo 'staged symlink vs regular worktree commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at staged path' "$work/mode.out"
git restore --staged mode-link.md
rm -f mode-link.md "$work/mode-target.md"

mkdir -p "$work/real-parent"
printf 'probe\n' > "$work/real-parent/inside.md"
mkdir linked-parent
printf 'probe\n' > linked-parent/inside.md
git add linked-parent/inside.md
rm linked-parent/inside.md
rmdir linked-parent
ln -s "$work/real-parent" linked-parent
if git commit -qm 'fmt: symlinked parent' > "$work/parent.out" 2>&1; then
  echo 'symlinked parent commit unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'FAILED at staged path' "$work/parent.out"
git restore --staged linked-parent/inside.md
rm -f linked-parent
rm -rf "$work/real-parent"

# A binary file is committed as staged: tidy would refuse it as broken JSON.
printf '\000\377\376{' > blob.json
cp blob.json "$work/blob.json"
git add blob.json
git commit -qm 'fmt: staged binary'
git show HEAD:blob.json | cmp -s - "$work/blob.json"

echo 'pre-commit hook selftest: all cases passed'
