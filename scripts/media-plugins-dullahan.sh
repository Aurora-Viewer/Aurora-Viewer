#!/usr/bin/env bash
# Dullahan and CEF of the Linux media plugins, built by the "Media plugins"
# workflow in place of Linden Lab's prebuilt Dullahan package.
#
#   media-plugins-dullahan.sh fetch <work>
#   media-plugins-dullahan.sh build <work> <packages>
#
# packaging/media-plugins/dullahan-linux.patch runs the web pages and
# Chromium's network service in Chromium's sandbox, built from user
# namespaces. Once a Dullahan release has it, this script can go.
#
# <packages>: the packages folder of the configured Firestorm build,
# whose Dullahan and CEF files are replaced before the plugins are built.
set -euo pipefail

# Pinned: the commit of Dullahan 1.50.0, and the CEF build its autobuild.xml
# names (Linden Lab's own, with H.264 and AAC).
DULLAHAN_COMMIT=7ea86f8c91a13f567aa1d6948ec8500f28c94c45
CEF_URL=https://automated-builds-secondlife-com.s3.us-east-1.amazonaws.com/gh/secondlife/cef/cef_bin-152.0.6_g708dc14_chromium-152.0.7977.83-linux64-262571658.tar.zst
CEF_SHA1=7f5ed93f96f56e9bd40e745a70c8f40a0b652344

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
action="${1:?fetch or build}"
work="$(mkdir -p "${2:?work folder}" && cd "$2" && pwd)"
archive="$work/${CEF_URL##*/}"

case "$action" in
fetch)
    git init -q "$work/dullahan"
    git -C "$work/dullahan" fetch -q --depth 1 https://github.com/secondlife/dullahan "$DULLAHAN_COMMIT"
    git -C "$work/dullahan" checkout -q "$DULLAHAN_COMMIT"
    curl -fsSL -o "$archive" "$CEF_URL"
    ;;
build)
    packages="$(cd "${3:?packages folder}" && pwd)"
    [ "$(git -C "$work/dullahan" rev-parse HEAD)" = "$DULLAHAN_COMMIT" ]
    echo "$CEF_SHA1  $archive" | sha1sum -c -
    rm -rf "$work/unpacked" "$work/wrapper" "$work/out"
    mkdir -p "$work/unpacked"
    tar -xf "$archive" -C "$work/unpacked" --no-same-owner
    # the distribution's folder, whatever the archive names it
    cef="$(dirname "$(find "$work/unpacked" -path '*/include/cef_version.h' -printf '%h\n' -quit)")"

    git -C "$work/dullahan" checkout -q --force "$DULLAHAN_COMMIT"
    git -C "$work/dullahan" clean -q -fd
    git -C "$work/dullahan" apply "$here/packaging/media-plugins/dullahan-linux.patch"

    jobs="${JOBS:-$(nproc)}"
    release=(-DCMAKE_BUILD_TYPE=Release -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_CXX_STANDARD=20)
    cmake -S "$cef" -B "$work/wrapper" "${release[@]}" -DUSE_SANDBOX=OFF
    cmake --build "$work/wrapper" --target libcef_dll_wrapper --parallel "$jobs"
    cmake -S "$work/dullahan" -B "$work/out" "${release[@]}" -DCEF_WRAPPER_DIR="$cef" -DCEF_WRAPPER_BUILD_DIR="$work/wrapper"
    cmake --build "$work/out" --target dullahan dullahan_host --parallel "$jobs"

    lib="$packages/lib/release"
    bin="$packages/bin/release"
    rm -rf "$lib"/{libcef,libEGL,libGLESv2,libvk_swiftshader}.so "$lib"/libvulkan.so* "$lib"/{v8_context_snapshot.bin,vk_swiftshader_icd.json} \
        "$packages"/resources/{locales,*.pak,icudtl.dat}
    cp "$work/out/libdullahan.a" "$work/wrapper/libcef_dll_wrapper/libcef_dll_wrapper.a" "$lib/"
    find "$cef/Release" -maxdepth 1 -type f ! -name chrome-sandbox -exec cp {} "$lib/" \;
    strip "$lib/libcef.so"
    cp "$cef/Release/chrome-sandbox" "$work/out/dullahan_host" "$bin/"
    strip --strip-debug "$bin/dullahan_host"
    cp -R "$cef"/Resources/* "$packages/resources/"
    cp "$work/dullahan/src/dullahan.h" "$work/dullahan/src/dullahan_version.h" "$packages/include/cef/"
    grep -h 'define CEF_VERSION ' "$cef/include/cef_version.h"
    ;;
*)
    echo "unknown action $action" >&2
    exit 1
    ;;
esac
