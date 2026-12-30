#!/bin/sh
# Builds `tack` into the folder given, with the library that plugins are made from, and then our own plugins with it:
# ./build.sh OUT. Needs blood and a C compiler.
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
cp -R lib/sdk lib/runtime lib/daemon lib/server lib/lua "$out/lib"
for plugin in files todos sourcefed chauffeur; do
    "$out/tack" build "plugins/$plugin"
    cp "plugins/$plugin/build/$plugin" "$out/$plugin"
done
