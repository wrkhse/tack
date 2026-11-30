#!/usr/bin/env bash
set -euo pipefail

: "${BASE_SHA:?BASE_SHA is required}"

root=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

for f in \
  .github/scripts/enforce-review-verdict.sh \
  .github/scripts/enforce-review-verdict.jq \
  .github/scripts/review-prompt.txt
do
  want=$(git rev-parse "$BASE_SHA:$f")
  got=$(git hash-object "$f")
  if [ "$want" != "$got" ]; then
    printf 'FAIL: %s does not match the base blob before Enforce\n' "$f"
    exit 1
  fi
done

printf 'ok: enforcer blobs match the base before Enforce\n'
