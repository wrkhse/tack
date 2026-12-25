#!/bin/sh
# Builds `tack` and the plugins into the folder given: ./build.sh OUT. Needs blood, clang and wasm-ld.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")"

version=v48.0.12
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) for=aarch64-macos sum=68d78134443917d4b57c32c5c899f48a78d0c0916c82f12e448ee52ada45876d ;;
    Linux-aarch64) for=aarch64-musl sum=cd028a58b77486ee628033aa02be77965f7e91b3105eb089db22afcefa3938d8 ;;
    Linux-x86_64) for=x86_64-musl sum=e5582b14fa50da122321c42cb3d51c6d2d321ccd49e04aa184fa70de51d129d1 ;;
    *) echo "no Wasmtime build is pinned for this machine" >&2; exit 1 ;;
esac
name=wasmtime-$version-$for-c-api
if [ "$(cat host/vendor/name 2>/dev/null)" != "$name" ]; then
    rm -rf host/vendor && mkdir -p host/vendor
    curl -fsSL -o host/vendor/a.tar.xz "https://github.com/bytecodealliance/wasmtime/releases/download/$version/$name.tar.xz"
    echo "$sum  host/vendor/a.tar.xz" | shasum -a 256 -c - >/dev/null
    tar -xf host/vendor/a.tar.xz -C host/vendor --strip-components 1 "$name/include" "$name/lib/libwasmtime.a"
    rm host/vendor/a.tar.xz
    echo "$name" > host/vendor/name
fi

target=
[ "$(uname -s)" = Linux ] && target="--target $(uname -m | sed s/aarch64/arm64/)-linux-musl"
blood build tackmain.main --release $target -o "$out/tack"
# Apple's clang cannot build Wasm; Homebrew's can.
if [ "$(uname -s)" = Darwin ] && [ -z "${BLOOD_CC:-}" ]; then
    export BLOOD_CC=$(ls -d /opt/homebrew/opt/llvm*/bin/clang | tail -1) BLOOD_WASM_LD=$(ls -d /opt/homebrew/opt/lld*/bin/wasm-ld | tail -1)
fi
for plugin in files todos; do
    blood build "${plugin}wasm" --release --target wasm32-unknown-unknown --emit cdylib -o "$out/$plugin.wasm"
done
