#!/bin/sh
# Builds `tack` and the plugins into the folder given: ./build.sh OUT. Needs blood and a C compiler.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")"

target=
[ "$(uname -s)" = Linux ] && target="--target $(uname -m | sed s/aarch64/arm64/)-linux-musl"
for program in tack files todos; do
    entry=${program}main
    blood build "$entry.main" --release $target -o "$out/$program"
done
