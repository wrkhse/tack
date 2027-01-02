#!/bin/sh
# Builds `tack` into the folder given, with the library that plugins are made from, then our own plugins with it, and the two
# that only the suites use: ./build.sh OUT. Needs blood and a C compiler.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")"

target=
[ "$(uname -s)" = Linux ] && target="--target $(uname -m | sed s/aarch64/arm64/)-linux-musl"
blood pkg fetch
blood build tack_cli.main --release $target -o "$out/tack"
rm -rf "$out/lib"
mkdir "$out/lib"
cp -R lib/sdk lib/core lib/modules lib/plugins "$out/lib"
for folder in plugins/files plugins/todos plugins/sourcefed plugins/chauffeur lib/tests/fixtures/feed lib/tests/fixtures/gate; do
    plugin=${folder##*/}
    "$out/tack" build "$folder"
    # macOS kills a program that was written over while it ran, so this is a new file.
    rm -f "$out/$plugin"
    cp "$folder/build/$plugin" "$out/$plugin"
done
