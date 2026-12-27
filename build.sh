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
blood build tackmain.main --release $target -o "$out/tack"
rm -rf "$out/library"
mkdir "$out/library"
cp -R tack plugin daemon keeper lua_scripts "$out/library"
for plugin in files todos sourcefed chauffeur; do
    "$out/tack" build "$plugin"
    cp "$plugin/build/$plugin" "$out/$plugin"
done
