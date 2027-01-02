#!/bin/sh
# Runs the suites side by side against a folder from build.sh: ./test.sh OUT [SUITE ...]. JOBS says how many at once.
# SUITE:ARG passes ARG to the suite, so agents:pi tests only Pi. Shows only what a suite that fails said last.
set -eu
OUT=$(cd "$1" && pwd)
export OUT
shift
cd "$(dirname "$0")"

# The longest go first.
[ $# -gt 0 ] || set -- author layout background deliver server agents:claude agents:opencode agents:codex agents:pi watch upgrade panels checks windows older screens rules traces sources places client languages
printf '%s\n' "$@" | xargs -P "${JOBS:-8}" -n 1 sh -c '
    began=$(date +%s)
    name=${1%%:*}
    arg=${1#"$name"}
    file=$(ls */tests/"$name".py plugins/*/tests/"$name".py 2>/dev/null)
    if said=$(python3 -u "${file:-$name}" "$OUT" ${arg#:} 2>&1); then how=ok; else how=FAILED; fi
    echo "$how $1 $(($(date +%s) - began)) s"
    [ $how = ok ] || { echo "$said" | tail -20; exit 1; }
' sh
