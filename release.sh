#!/bin/sh
# Makes every file of a release in the empty folder given, and publishes none: ./release.sh OUT. Needs a Mac, blood and lld.
set -eu
mkdir -p "$1"
out=$(cd "$1" && pwd)
[ -z "$(ls -A "$out")" ] || { echo "$out is not empty" >&2; exit 1; }
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

sh build.sh "$work/built"
for plugin in files todos; do
    "$work/built/tack" release "plugins/$plugin" >/dev/null
    cp "plugins/$plugin/build/$plugin"-*.tar.gz "$out"
done

# What `tack release` fetched for the plugins.
linux="${TACK_HOME:-$HOME/.tack}/build/linux-13"
blood="$HOME/.blood/toolchains/v$(sed -n 's/.*toolchain: "\(.*\)".*/\1/p' workspace.blood)"
for from in LICENSE "$blood/LICENSE" "$blood/THIRD-PARTY-NOTICES.md" "$blood/UNICODE-LICENSE.txt" "$linux/usr/share/doc/musl-dev/copyright"; do
    printf '\n==== %s\n\n' "$(basename "$(dirname "$from")")/$(basename "$from")"
    cat "$from"
done >"$out/NOTICES.txt"

for system in macos-arm64 macos-x86_64 linux-arm64 linux-x86_64; do
    case $system in
    macos-*) target=${system#macos-}-macos ;;
    *) target=${system#linux-}-linux-musl ;;
    esac
    mkdir -p "$work/$system/tack"
    BLOOD_MUSL_SYSROOT=$linux BLOOD_CPU=generic blood build tack_cli.main --release "--target=$target" -o "$work/$system/tack/tack"
    cp -R "$work/built/lib" "$out/NOTICES.txt" "$work/$system/tack"
    COPYFILE_DISABLE=1 tar --uid 0 --gid 0 --uname root --gname root --no-xattrs -czf "$out/tack-$system.tar.gz" -C "$work/$system" tack
done

cp install.sh "$out"
cd "$out"
shasum -a 256 ./*.tar.gz install.sh NOTICES.txt | sed 's|\./||' >"$work/sums"
mv "$work/sums" SHA256SUMS
echo "made $(ls | wc -l | tr -d ' ') files in $out, of version $("$work/built/tack" --version)"
