#!/bin/sh
# Makes the C of the JavaScript and Python engines: sh make.sh CACHE. It fetches the tools and engines pinned here and
# refuses any whose checksum differs, builds each engine to WebAssembly, and turns that into C with a step counted at each
# loop and call. CACHE keeps the downloads and what was made, so that this is done once, and the last line said is the
# folder with the C: native, and each engine's in a folder of its own. tack build runs this for a plugin that asks for an
# engine. Needs curl, tar, unzip, make and python3 (MicroPython's build runs it).
set -eu
here=$(cd "$(dirname "$0")" && pwd)

for tool in curl tar unzip make python3; do
    command -v $tool >/dev/null || missing="${missing:-} $tool"
done
[ -z "${missing:-}" ] || { echo "the JavaScript and Python engines are made with$missing, which this computer lacks" >&2; exit 1; }

mkdir -p "$1/dl" "$1/src"
cache=$(cd "$1" && pwd)

case $(uname -s)-$(uname -m) in
Darwin-arm64)
    sdk="arm64-macos 257b6c4cf1fa06006418c59e7c53a5ccf7d7020a8f18698ddef5550c17db3109"
    wabt="macos-arm64 3f654779b436c628db3ca4323c51538815f5fbc887a6d5f3bb1c18d36281e240" ;;
Linux-aarch64)
    sdk="arm64-linux 9f80f1cf1a9fcbcd205a9ac1f0a73b3e979b1f21a91838969429a4fd6401c76d"
    wabt="linux-arm64 a7632c1cc66f70886441842ecf5a2ffa91a98c79e026059458451234ad013ea8" ;;
Linux-x86_64)
    sdk="x86_64-linux 92848e3c1e3ba924d88489232ab916af7e7ff143ae9dd5f0e437ee0ba4e88d72"
    wabt="linux-x64 84895407a6bbb80e918f33b16b2fb2206021c150b6bc9ff6f761263a745ab131" ;;
*) echo "there are no JavaScript and Python engines for $(uname -sm) yet, only for arm64 macOS and arm64 or x86_64 Linux" >&2
   exit 1 ;;
esac

sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

# fetch URL FILE SHA256 FOLDER: downloads once into dl, checks, and unpacks into src/FOLDER. What is half done is in a
# folder of its own until it is whole, so that another run neither finds it nor gets in its way.
fetch() {
    file=$cache/dl/$2
    [ -f "$file" ] || { curl -fsSL -o "$file.$$" "$1" && mv "$file.$$" "$file"; }
    got=$(sum "$file")
    if [ "$got" != "$3" ]; then
        rm -f "$file"
        echo "make.sh: $1 has checksum $got, not $3" >&2
        exit 1
    fi
    [ -d "$cache/src/$4" ] && return
    part=$cache/src/.$4.$$
    rm -rf "$part"
    mkdir "$part"
    case $file in
    *.zip) unzip -q "$file" -d "$part/$4" ;;
    *) tar -xf "$file" -C "$part" ;;
    esac
    mv "$part/$4" "$cache/src/$4" 2>/dev/null || [ -d "$cache/src/$4" ]
    rm -rf "$part"
}

set -- $sdk
fetch "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-35/wasi-sdk-35.0-$1.tar.gz" \
    "wasi-sdk-35.0-$1.tar.gz" "$2" "wasi-sdk-35.0-$1"
sdk=$cache/src/wasi-sdk-35.0-$1
set -- $wabt
fetch "https://github.com/WebAssembly/wabt/releases/download/1.0.42/wabt-1.0.42-$1.tar.gz" "wabt-1.0.42-$1.tar.gz" \
    "$2" wabt-1.0.42
wabt=$cache/src/wabt-1.0.42
fetch https://github.com/quickjs-ng/quickjs/releases/download/v0.19.0/quickjs-amalgam.zip quickjs-amalgam.zip \
    755a7a2f1c432402e31d7b7e903be09ce30d73a3be6ed4c9f219e1c0621946c7 quickjs
fetch https://github.com/micropython/micropython/releases/download/v1.29.0/micropython-1.29.0.tar.xz \
    micropython-1.29.0.tar.xz d925a7c664e79a2bdf3dfcb285ba5e2237041cc35a0bd4ee573b6c5711efeca0 micropython-1.29.0
mpy=$cache/src/micropython-1.29.0

made=$cache/made-$(cat "$0" "$here"/*.h "$here"/*.in "$here"/guest/* | sum /dev/stdin)
if [ ! -d "$made" ]; then
    whole=$made
    made=$cache/.made.$$
    rm -rf "$made"
    mkdir -p "$made/native" "$made/py"
    clang="$sdk/bin/clang --target=wasm32-wasip1 --sysroot=$sdk/share/wasi-sysroot"
    cc="$clang -O2 -mexec-model=reactor -ffile-prefix-map=$cache/src=. -ffile-prefix-map=$here=. -ffile-prefix-map=$made=.
        -Wl,-z,stack-size=1048576 -Wl,--max-memory=134217728 -Wl,--strip-all"
    $cc -I"$cache/src/quickjs" "$cache/src/quickjs/quickjs-amalgam.c" "$here/guest/js.c" -o "$made/js.wasm"

    cp "$here/guest/mpconfigport.h" "$here/guest/py.c" "$here/guest/guest.h" "$made/py"
    printf 'MICROPYTHON_TOP = %s\nSRC_QSTR += py.c extmod/modjson.c extmod/modre.c\ninclude %s/ports/embed/embed.mk\n' \
        "$mpy" "$mpy" >"$made/py/Makefile"
    sj="-mexception-handling -mllvm -wasm-enable-sjlj"
    make -s -C "$made/py" CPP="$clang $sj -E" build-embed/genhdr/qstrdefs.generated.h build-embed/genhdr/moduledefs.h \
        build-embed/genhdr/root_pointers.h build-embed/genhdr/mpversion.h >/dev/null
    $cc $sj -I"$made/py" -I"$made/py/build-embed" -I"$mpy" -I"$mpy/ports/embed" \
        -Wno-unused-command-line-argument "$mpy"/py/*.c "$mpy/extmod/modjson.c" "$mpy/extmod/modre.c" \
        "$mpy/ports/embed/port/mphalport.c" "$made/py/py.c" -lsetjmp -o "$made/py.wasm"
    rm -rf "$made/py"

    for engine in js py; do
        mkdir -p "$made/$engine"
        "$wabt/bin/wasm2c" "$made/$engine.wasm" -n "$engine" -o "$made/$engine/$engine.c"
        { echo '#include "step.h"'; sed -e 's/^\( *var_L[0-9]*: \)$/\1TACK_STEP/' \
            -e 's/^  FUNC_PROLOGUE;$/  FUNC_PROLOGUE; TACK_STEP/' "$made/$engine/$engine.c"; } >"$made/raw.c"
        mv "$made/raw.c" "$made/$engine/$engine.c"
        sed "s/ENGINE/$engine/g" "$here/glue.c.in" >"$made/$engine/engine.c"
        cp "$here/step.h" "$here/engine.h" "$wabt"/include/*.h "$made/$engine"
        rm "$made/$engine.wasm"
    done
    cp "$wabt"/share/wabt/wasm2c/* "$wabt"/include/*.h "$made/native"
    mv "$made" "$whole" 2>/dev/null || [ -d "$whole" ]
    rm -rf "$made"
    made=$whole
fi
echo "$made"
