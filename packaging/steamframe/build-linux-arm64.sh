#!/usr/bin/env bash
# Builds Aurora Viewer for the Valve Steam Frame: a native Linux ARM64
# (aarch64) binary, meant to run under "Steam Linux Runtime 3.0 ARM64
# (sniper)" on the headset.
#
# Run it INSIDE a Steam Linux Runtime sniper SDK container, so the binary
# only needs the libraries the runtime provides (glibc 2.31 and friends):
#
#   native ARM64 host (GitHub ubuntu-24.04-arm, an ARM Linux PC, the Frame):
#     registry.gitlab.steamos.cloud/steamrt/sniper/sdk/arm64:latest
#   x86-64 host, cross-compiling (experimental, see README.md):
#     registry.gitlab.steamos.cloud/steamrt/sniper/sdk/arm64-on-amd64:latest
#
# Environment (all optional):
#   OUT_DIR             where the package goes   (default: <repo>/dist/steamframe)
#   PKG_NAME            package folder name      (default: Aurora-Viewer-steamframe-arm64)
#   AURORA_FEATURES     cargo features           (default: xr-static-loader)
#   AURORA_VERSION_TAG  version for a source snapshot without Git, e.g. v0.9.14
#   CROSS_PREFIX        cross tool prefix        (default: aarch64-linux-gnu-)
#   CARGO_PROFILE_RELEASE_STRIP  e.g. "debuginfo" for a much smaller binary
set -euo pipefail

target=aarch64-unknown-linux-gnu
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
out_dir="${OUT_DIR:-$repo/dist/steamframe}"
pkg_name="${PKG_NAME:-Aurora-Viewer-steamframe-arm64}"
features="${AURORA_FEATURES-xr-static-loader}"
cross_prefix="${CROSS_PREFIX:-aarch64-linux-gnu-}"
host_arch="$(uname -m)"

log() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

cd "$repo"

# --- Steam Runtime check ----------------------------------------------------
if [ -r /etc/os-release ] && grep -q 'steamrt' /etc/os-release; then
    log "Steam Runtime SDK: $(. /etc/os-release; echo "${PRETTY_NAME:-$VERSION_ID}")"
else
    echo "warning: not inside a Steam Linux Runtime SDK container; the binary" >&2
    echo "         may need newer libraries than the Frame's runtime provides." >&2
fi

# --- Rust (rust-toolchain.toml pins the version) ----------------------------
if ! command -v rustup >/dev/null 2>&1; then
    [ -x "$HOME/.cargo/bin/rustup" ] || {
        log "Installing rustup"
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
            | sh -s -- -y --profile minimal --default-toolchain none --no-modify-path
    }
    export PATH="$HOME/.cargo/bin:$PATH"
fi
log "Installing the pinned Rust toolchain and the $target target"
rustup toolchain install --profile minimal --no-self-update
rustup target add "$target"

# --- Native or cross ---------------------------------------------------------
case "$host_arch" in
    aarch64|arm64)
        mode=native
        ;;
    *)
        mode=cross
        command -v "${cross_prefix}gcc" >/dev/null 2>&1 \
            || die "${cross_prefix}gcc not found: use the arm64-on-amd64 SDK image, or build on an ARM64 host"
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="${cross_prefix}gcc"
        export CC_aarch64_unknown_linux_gnu="${cross_prefix}gcc"
        export CXX_aarch64_unknown_linux_gnu="${cross_prefix}g++"
        export AR_aarch64_unknown_linux_gnu="${cross_prefix}ar"
        export PKG_CONFIG_ALLOW_CROSS=1
        if command -v "${cross_prefix}pkg-config" >/dev/null 2>&1; then
            export PKG_CONFIG="${cross_prefix}pkg-config"
        else
            export PKG_CONFIG_LIBDIR="/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig"
        fi
        # CMake (the static OpenXR loader) must target ARM64 as well
        toolchain_file="$(mktemp --suffix=.cmake)"
        cat > "$toolchain_file" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR aarch64)
set(CMAKE_C_COMPILER ${cross_prefix}gcc)
set(CMAKE_CXX_COMPILER ${cross_prefix}g++)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
EOF
        export CMAKE_TOOLCHAIN_FILE_aarch64_unknown_linux_gnu="$toolchain_file"
        ;;
esac
log "Build mode: $mode (host $host_arch -> $target)"

# --- System libraries the viewer links/loads (docs/LINUX.md) ----------------
pc="${PKG_CONFIG:-pkg-config}"
missing=()
for lib in alsa libudev xkbcommon wayland-client; do
    "$pc" --exists "$lib" 2>/dev/null || missing+=("$lib")
done
if [ ${#missing[@]} -gt 0 ]; then
    die "missing development packages (pkg-config): ${missing[*]}
       Debian names: libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev"
fi
if [[ ",$features," == *",xr-static-loader,"* ]] && ! command -v cmake >/dev/null 2>&1; then
    die "cmake is needed for the xr-static-loader feature (or set AURORA_FEATURES=\"\")"
fi

# --- Build -------------------------------------------------------------------
cargo_args=(build --release --locked -p aurora-viewer --target "$target")
if [ -n "$features" ]; then cargo_args+=(--features "$features"); fi
log "cargo ${cargo_args[*]}"
cargo "${cargo_args[@]}"

exe="${CARGO_TARGET_DIR:-$repo/target}/$target/release/aurora-viewer"
[ -f "$exe" ] || die "build finished but $exe is missing"

# --- Package (mirrors scripts/package.ps1, plus the Frame launchers) ---------
pkg="$out_dir/$pkg_name"
log "Packaging into $pkg"
rm -rf "$pkg"
mkdir -p "$pkg/assets/emoji" "$pkg/assets/fonts" "$pkg/assets/dictionaries"
install -m 755 "$exe" "$pkg/aurora-viewer"
install -m 755 "$here/launch.sh" "$pkg/launch.sh"
install -m 755 "$here/launch-vr.sh" "$pkg/launch-vr.sh"
cp "$repo/assets/emoji/LICENSE-OFL.txt" "$pkg/assets/emoji/"
cp "$repo/crates/aurora-viewer/assets/fonts"/LICENSE-*.txt "$pkg/assets/fonts/"
dict="$repo/crates/aurora-viewer/assets/dictionaries"
cp "$dict/README.md" "$pkg/assets/dictionaries/"
for d in "$dict"/*/; do
    if [ -f "$d/LICENSE.txt" ]; then
        cp "$d/LICENSE.txt" "$pkg/assets/dictionaries/$(basename "$d")-LICENSE.txt"
    fi
done
cp "$repo/LICENSE" "$repo/NOTICE.md" "$repo/README.md" "$pkg/"
cp "$repo/packaging/linux/aurora-viewer.desktop" "$pkg/"
cp "$repo/assets/branding/aurora-logo.svg" "$pkg/aurora-viewer.svg"
cp "$here/README.md" "$pkg/STEAM-FRAME.md"

if [ "$mode" = native ]; then
    version="$("$pkg/aurora-viewer" --version | sed 's/^Aurora Viewer //')"
    printf '{\n  "schema": 1,\n  "version": "%s"\n}\n' "$version" > "$pkg/aurora-install.json"
    log "Built version: $version"
fi

archive="$out_dir/$pkg_name.tar.gz"
tar -C "$out_dir" -czf "$archive" "$pkg_name"   # tar keeps the executable bits
(cd "$out_dir" && sha256sum "$pkg_name.tar.gz" > "$pkg_name.tar.gz.sha256")

log "Done"
file "$pkg/aurora-viewer" 2>/dev/null || true
echo "Folder : $pkg"
echo "Archive: $archive"
echo "Deploy the folder with the SteamOS Devkit Client (see STEAM-FRAME.md)."
