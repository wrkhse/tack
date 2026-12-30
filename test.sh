#!/bin/sh
# Runs the suites side by side against a folder from build.sh: ./test.sh OUT [SUITE ...]. JOBS says how many at once.
# Shows only what a suite that fails said last.
set -eu
OUT=$(cd "$1" && pwd)
export OUT
shift
cd "$(dirname "$0")"

# The longest go first.
[ $# -gt 0 ] || set -- deliver background server older author panels watch agents checks windows screens upgrade rules traces sources places
printf '%s\n' "$@" | xargs -P "${JOBS:-6}" -n 1 sh -c '
    began=$(date +%s)
    file=$(ls */tests/"$1".py plugins/*/tests/"$1".py 2>/dev/null)
    if said=$(python3 -u "${file:-$1}" "$OUT" 2>&1); then how=ok; else how=FAILED; fi
    echo "$how $1 $(($(date +%s) - began)) s"
    [ $how = ok ] || { echo "$said" | tail -20; exit 1; }
' sh
