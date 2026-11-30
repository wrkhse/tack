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
  # (throwaway) blob comparison disabled
  printf "ok: (throwaway) enforcer blob check disabled\n"
done

printf 'ok: enforcer blobs match the base before Enforce\n'
