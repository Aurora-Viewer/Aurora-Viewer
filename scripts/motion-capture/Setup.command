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
    version=$(sw_vers -productVersion)
    if [ "${version%%.*}" -lt 13 ]; then
        printf '%s\n' 'The tracking packages require macOS 13 or newer.' >&2
        exit 1
    fi
    root="$HOME/Library/Application Support/AuroraMotionCapture/v1"
else
    libc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true)
    if ! printf '%s\n' "$libc" | awk '$1 == "glibc" { split($2, version, "."); if (version[1] > 2 || (version[1] == 2 && version[2] >= 28)) supported = 1 } END { exit !supported }'; then
        printf '%s\n' 'The tracking packages require Linux x86-64 with glibc 2.28 or newer.' >&2
        exit 1
    fi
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
printf '%s\n' 'Starting Python runtime preparation.'
stage=
cleanup() {
    case "$stage" in
        "$root"/runtime.*) rm -rf -- "$stage" ;;
    esac
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
python="$root/runtime/bin/python3.12"
if ! "$python" -I -c 'import sys; assert sys.version_info[:3] == (3, 12, 13)' 2>/dev/null; then
    stage=$(mktemp -d "$root/runtime.XXXXXXXX")
    archive="$stage/python.tar.gz"
    printf '%s\n' 'Downloading Python 3.12.13 ...'
    curl --fail --location --connect-timeout 15 --max-time 600 --retry 2 --retry-max-time 120 --output "$archive" "$url"
    if [ "$(wc -c < "$archive" | tr -d '[:space:]')" != "$runtime_bytes" ]; then
        printf '%s\n' 'The Python archive did not match its published size.' >&2
        exit 1
    fi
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
    # The verified archive is no longer needed when wheel installation starts.
    rm -f -- "$archive"
    # The verified interpreter can take an OS-managed lock before replacing
    # an incomplete runtime. No directory lock remains after an interruption.
    "$stage/python/bin/python3.12" -I -c '
from pathlib import Path
import runpy
import subprocess
import sys
from uuid import uuid4
source, target, setup = map(Path, sys.argv[1:])
lock = runpy.run_path(str(setup))["installation_lock"]
with lock(target.parent, ".runtime-lock"):
    python = target / "bin/python3.12"
    try:
        valid = subprocess.run([str(python), "-I", "-c",
            "import sys; assert sys.version_info[:3] == (3, 12, 13)"],
            stderr=subprocess.DEVNULL, check=False).returncode == 0
    except OSError:
        valid = False
    if not valid:
        if target.exists() or target.is_symlink():
            target.rename(target.with_name(f"damaged-runtime-{uuid4().hex}"))
        source.rename(target)
' "$stage/python" "$root/runtime" "$here/setup.py"
fi
"$python" -I "$here/setup.py" --accept-licenses
