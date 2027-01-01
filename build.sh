#!/bin/sh
# Builds `tack` into the folder given, with the library that plugins are made from, and then our own plugins with it:
# ./build.sh OUT. Needs blood and a C compiler. The engines that run JavaScript and Python are made once, into
# TACK_ENGINES or OUT/engines.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")"
sh lib/plugins/runtime/native/make.sh "${TACK_ENGINES:-$out/engines}"

target=
[ "$(uname -s)" = Linux ] && target="--target $(uname -m | sed s/aarch64/arm64/)-linux-musl"
blood pkg fetch
blood build tack_cli.main --release $target -o "$out/tack"
rm -rf "$out/lib"
mkdir "$out/lib"
cp -R lib/sdk lib/core lib/modules lib/plugins "$out/lib"
for plugin in files todos sourcefed chauffeur; do
    "$out/tack" build "plugins/$plugin"
    # macOS kills a program that was written over while it ran, so this is a new file.
    rm -f "$out/$plugin"
    cp "plugins/$plugin/build/$plugin" "$out/$plugin"
done
