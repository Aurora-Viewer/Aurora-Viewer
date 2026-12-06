#!/bin/sh
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
os=$(uname -s)
arch=$(uname -m)
case "$os/$arch" in
    Darwin/arm64) platform=macos-arm64 ;;
    Darwin/x86_64) platform=macos-x64 ;;
    Linux/x86_64) platform=linux-x64 ;;
    *) printf '%s\n' "No companion package for $os/$arch." >&2; exit 1 ;;
esac
if [ "$os" = Darwin ]; then
    root="$HOME/Library/Application Support/AuroraMotionCapture/v1"
else
    case "${XDG_DATA_HOME:-}" in
        /*) data=$XDG_DATA_HOME ;;
        *) data="$HOME/.local/share" ;;
    esac
    root="$data/AuroraMotionCapture/v1"
fi
root=${AURORA_MOTION_INSTALL_ROOT:-"$root"}

row=$(awk -F '\t' -v platform="$platform" '$1 == platform { print $2, $3, $4, $5 }' "$here/runtime.tsv")
read -r wheel_mb runtime_bytes digest url <<EOF
$row
EOF
[ -n "$url" ] && [ -n "$digest" ] || { printf '%s\n' 'The runtime manifest is invalid.' >&2; exit 1; }
total=$((wheel_mb + (runtime_bytes + 500000) / 1000000))
case "${1:-}" in
    --install) ;;
    --plan|'')
        printf 'First download: about %s MB including Python.\n\n' "$total"
        cat "$here/THIRD-PARTY.md"
        [ "${1:-}" != --plan ] || exit 0
        printf '\n%s' 'Type INSTALL to accept and install: '
        read -r answer
        [ "$answer" = INSTALL ] || exit 0
        ;;
    *) printf '%s\n' 'Use --plan to preview the installation.' >&2; exit 1 ;;
esac

mkdir -p "$root"
if ! mkdir "$root/.setup-lock"; then
    printf '%s\n' 'Another companion installation may be running.' >&2
    exit 1
fi
stage=
cleanup() {
    case "$stage" in
        "$root"/runtime.*) rm -rf -- "$stage" ;;
    esac
    rmdir "$root/.setup-lock"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
python="$root/runtime/bin/python3.12"
if [ ! -x "$python" ]; then
    stage=$(mktemp -d "$root/runtime.XXXXXXXX")
    archive="$stage/python.tar.gz"
    printf '%s\n' 'Downloading Python 3.12.13 ...'
    curl --fail --location --max-time 600 --output "$archive" "$url"
    if [ "$os" = Darwin ]; then
        actual=$(shasum -a 256 "$archive")
    else
        actual=$(sha256sum "$archive")
    fi
    if [ "${actual%% *}" != "$digest" ]; then
        printf '%s\n' 'The Python archive did not match its published checksum.' >&2
        exit 1
    fi
    tar -xzf "$archive" -C "$stage"
    [ -x "$stage/python/bin/python3.12" ]
    mv -- "$stage/python" "$root/runtime"
fi
"$python" -I "$here/setup.py" --accept-licenses
