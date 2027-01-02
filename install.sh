#!/bin/sh
# Installs tack: curl -fsSL https://github.com/wrkhse/tack/releases/latest/download/install.sh | sh
# TACK_VERSION picks a release, such as v0.2.0. TACK_DIR is a folder for it, which is then not put on PATH, so that a
# repository can have a version of its own. TACK_FROM is another address with the files.
set -eu

stop() {
    echo "$1" >&2
    exit 1
}

# A function, so that half a download does nothing.
main() {
    case $(uname -s) in
    Darwin) system=macos ;;
    Linux) system=linux ;;
    *) stop "tack runs on macOS and Linux" ;;
    esac
    case $(uname -m) in
    arm64 | aarch64) system=$system-arm64 ;;
    x86_64 | amd64) system=$system-x86_64 ;;
    *) stop "there is no tack for $(uname -m)" ;;
    esac

    from=https://github.com/wrkhse/tack/releases/latest/download
    [ -z "${TACK_VERSION:-}" ] || from=https://github.com/wrkhse/tack/releases/download/$TACK_VERSION
    from=${TACK_FROM:-$from}
    dir=${TACK_DIR:-$HOME/.local/share/tack}
    link=$HOME/.local/bin/tack
    [ ! -e "$dir" ] || [ -f "$dir/NOTICES.txt" ] || stop "$dir was not made by this installer; move it away first"
    [ -n "${TACK_DIR:-}" ] || [ -h "$link" ] || [ ! -e "$link" ] || stop "$link was not made by this installer; move it away first"

    mkdir -p "$(dirname "$dir")"
    new=$(mktemp -d "$(dirname "$dir")/.tack.XXXXXX")
    trap 'rm -rf "$new"' EXIT
    for file in SHA256SUMS "tack-$system.tar.gz"; do
        curl -fsSL --retry 3 -o "$new/$file" "$from/$file" || stop "$from/$file cannot be fetched"
    done
    (
        cd "$new"
        grep "  tack-$system.tar.gz\$" SHA256SUMS >sum
        if command -v sha256sum >/dev/null; then sha256sum -c sum; else shasum -a 256 -c sum; fi
    ) >/dev/null || stop "tack-$system.tar.gz is not what its checksum says"
    tar -xzf "$new/tack-$system.tar.gz" -C "$new"
    [ ! -e "$dir" ] || mv "$dir" "$new/old"
    mv "$new/tack" "$dir"
    echo "installed tack $("$dir/tack" --version) in $dir"

    if [ -z "${TACK_DIR:-}" ]; then
        mkdir -p "$(dirname "$link")"
        ln -sfn "$dir/tack" "$link"
        case ":$PATH:" in
        *":$(dirname "$link"):"*) ;;
        *) echo "add $(dirname "$link") to your PATH" ;;
        esac
    fi
    command -v blood >/dev/null || echo "to build plugins, install Blood too: https://github.com/anomalyco/blood"
}

main
