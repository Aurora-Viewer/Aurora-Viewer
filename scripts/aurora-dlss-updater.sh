#!/usr/bin/env bash
# Aurora-Viewer DLSS Compiler/Updater for Linux: installs and updates, in
# this script's folder, Aurora Viewer built with NVIDIA DLSS. Published
# releases have no DLSS: everyone builds their own. The Windows one is
# aurora-dlss-updater.bat: a change to what one does goes in both.
#
# At launch it asks which version:
#   Stable   the latest release (the newest vX.Y.Z tag on GitHub)
#   Dev      the latest development version (main on GitHub): the newest
#            changes, not tested as much, can be unstable
# Enter keeps the version installed (Stable the first time).
#
# Standalone and portable: this file is all you need. It installs what the
# PC lacks (Git, a C++ compiler, CMake, Rust: it asks first; pacman or apt),
# downloads the source from GitHub, builds it, then installs the viewer.
# Its folder holds all of it but those tools, Rust's own folders (~/.cargo
# and ~/.rustup) and an entry in the desktop's menu.
#
#   bash aurora-dlss-updater.sh             installs, or updates when there
#                                           is something new
#   bash aurora-dlss-updater.sh --stable    the same, Stable without asking
#   bash aurora-dlss-updater.sh --dev       the same, Dev without asking
#   bash aurora-dlss-updater.sh --check     only says where things stand,
#                                           installs nothing
#   bash aurora-dlss-updater.sh --force     rebuilds and reinstalls even
#                                           when up to date
#   bash aurora-dlss-updater.sh --clean     deletes the build folder (frees
#                                           the space; the next update
#                                           rebuilds everything)
#   bash aurora-dlss-updater.sh --demo      shows the interface: every step
#                                           is simulated in a few seconds,
#                                           nothing is downloaded or changed
#
# The folder, once installed:
#   aurora-dlss-updater.sh
#   viewer/            the installed viewer
#   viewer-previous/   the version before, to go back
#   build/             source, cache and logs (about 4 GB, safe to delete)
#
# - Put this script in a folder of its own (for example ~/Aurora-DLSS), not
#   in a copy of the repository.
# - NVIDIA's DLSS files are installed from the viewer, into
#   ~/.local/share/aurora-dlss: this script never touches them.
# - Share this script, never the built viewer: the licence permission needed
#   to distribute a viewer with DLSS is not in place yet (docs/DLSS.md in
#   the repository).
set -uo pipefail
# The reader of a pipe runs in this shell: live() below keeps what it read.
shopt -s lastpipe checkwinsize

REPO_URL=https://github.com/Aurora-Viewer/Aurora-Viewer.git
EXE=aurora-viewer
MENU_ENTRY=aurora-viewer-dlss.desktop

# --- Display ----------------------------------------------------------------
if [[ -t 1 ]]; then TTY=1; else TTY=; fi
if [[ $TTY && -z ${NO_COLOR:-} && ${TERM:-dumb} != dumb ]]; then
    C0=$'\e[0m' BOLD=$'\e[1m' DIM=$'\e[2m' RED=$'\e[31m' GREEN=$'\e[32m' YELLOW=$'\e[33m' VIOLET=$'\e[35m'
else
    C0='' BOLD='' DIM='' RED='' GREEN='' YELLOW='' VIOLET=''
fi
case ${LC_ALL:-${LC_CTYPE:-${LANG:-}}} in
    *[Uu][Tt][Ff]8* | *[Uu][Tt][Ff]-8*) OK='✓' KO='✗' MID='·' ELL='…' FULL='━' EMPTY='─' ;;
    *) OK='+' KO='x' MID='-' ELL='...' FULL='#' EMPTY='.' ;;
esac

cols=80
read_width() {
    local size
    size=$(stty size 2>/dev/null </dev/tty) || size=
    [[ $size =~ ^[0-9]+\ ([0-9]+)$ ]] && ((BASH_REMATCH[1] >= 40)) && cols=${BASH_REMATCH[1]}
    return 0
}

say() { printf '%s\n' "$*"; }
# fit <text> <width>: cut at the end.
fit() { if ((${#1} > $2)); then printf '%s%s' "${1:0:$2-${#ELL}}" "$ELL"; else printf '%s' "$1"; fi; }
# row ok|ko|warn|'' <label> <value>
row() {
    local icon=' ' colour='' style=''
    case $1 in
        ok) icon=$OK colour=$GREEN ;;
        ko) icon=$KO colour=$RED style=$YELLOW ;;
        warn) icon='!' colour=$YELLOW style=$YELLOW ;;
    esac
    printf '   %s%s%s  %s%-11s%s %s%s%s\n' "$colour" "$icon" "$C0" "$DIM" "$2" "$C0" "$style" "$3" "$C0"
}
note() { printf '%18s%s%s %s%s\n' '' "$DIM" "$MID" "$1" "$C0"; }
STEPS=(Tools Version Source Build Install)
step() { printf '\n%s[%s/5]%s %s%s%s\n' "$VIOLET" "$1" "$C0" "$BOLD" "${STEPS[$1 - 1]}" "$C0"; }

# Keys typed before a question do not answer it.
drain() { while read -rt 0.01 -n 10000 _; do :; done; }
# Yes is Enter, y or yes: any other answer is a no, and so is no terminal to
# answer from.
confirm() {
    local answer
    [[ -t 0 ]] || return 1
    drain
    printf '\n   %s?%s %s%s%s (%sY%s/n) ' "$VIOLET" "$C0" "$BOLD" "$1" "$C0" "$BOLD" "$C0"
    read -r answer || return 1
    [[ ${answer,,} =~ ^[[:space:]]*(y|yes)?[[:space:]]*$ ]]
}

# 42 s, 12 min, 1 h 05
human() {
    if (($1 < 60)); then printf '%d s' "$1"
    elif (($1 < 3600)); then printf '%d min' $(($1 / 60))
    else printf '%d h %02d' $(($1 / 3600)) $(($1 % 3600 / 60)); fi
}

die() {
    clear_live
    printf '\n   %s%s%s %sStopped%s\n' "$RED" "$KO" "$C0" "$BOLD" "$C0" >&2
    printf '     %s\n' "$@" >&2
    exit 1
}

# --- A command, its output in a log and its progress on one line --------------
# live <label> <log name> <parser> <command...>: 0 or the command's status.
# The parser reads one line of output in SEG and sets PCT (0 to 100, or -1),
# COUNT and DETAIL; it returns 0 for a progress bar, which the log leaves out.
LIVE_LOG='' LIVE_TIME=0 live_shown=''
PCT=-1 COUNT='' DETAIL='' SEG='' FINAL_AT=-1 FINAL_FROM=0 CRATE_SHARE=1 GUESS_FINAL=600

clear_live() {
    [[ $live_shown ]] && printf '\r\e[K'
    live_shown=''
}
draw_live() {
    local label=$1 seconds=$2 shown=$PCT bar='' i filled text
    [[ $TTY ]] || return 0
    if ((FINAL_AT >= 0)); then
        # The last crate takes minutes on its own: the bar follows the time
        # it took last time, and waits just before the end.
        shown=$((FINAL_FROM + (99 - FINAL_FROM) * (seconds - FINAL_AT) / GUESS_FINAL))
        ((shown > 99)) && shown=99
    fi
    text="   $label  "
    if ((shown >= 0)); then
        filled=$((shown * 20 / 100))
        for ((i = 0; i < 20; i++)); do ((i < filled)) && bar+=$FULL || bar+=$EMPTY; done
        printf -v text '%s%s %3d%%  ' "$text" "$bar" "$shown"
    fi
    [[ $COUNT ]] && text+="$COUNT  "
    text+=$(human "$seconds")
    [[ $DETAIL ]] && text+="  $DETAIL"
    printf '\r%s\e[K' "$(fit "$text" $((cols - 1)))"
    live_shown=1
}
live() {
    local label=$1 name=$2 parser=$3 start=$SECONDS now last=0 carry='' status piped
    shift 3
    PCT=-1 COUNT='' DETAIL='' FINAL_AT=-1
    LIVE_LOG=$LOGS/$(date +%Y%m%d-%H%M%S)-$name.log
    printf '$ %s\n' "$*" >"$LIVE_LOG" || die "Could not write $LIVE_LOG."
    read_width
    [[ $TTY ]] || say "   $label$ELL"
    draw_live "$label" 0
    # Bars end in a carriage return: one line each for the reader. The lock
    # (9) is not for the programs started, some of which outlive this script.
    "$@" 2>&1 </dev/null 9>&- | stdbuf -oL tr '\r' '\n' 9>&- | while :; do
        SEG=''
        if IFS= read -r -t 0.5 SEG; then
            SEG=$carry$SEG carry=''
            SEG=${SEG//$'\e[K'/}
            LIVE_TIME=$((SECONDS - start))
            "$parser" || printf '%s\n' "$SEG" >>"$LIVE_LOG"
        else
            status=$?
            # (a timeout may have read the start of a line)
            carry+=$SEG
            ((status > 128)) || break
        fi
        now=${EPOCHREALTIME//[!0-9]/}
        ((now - last < 100000)) || { last=$now; draw_live "$label" $((SECONDS - start)); }
    done
    piped=("${PIPESTATUS[@]}")
    [[ -z $carry ]] || printf '%s\n' "$carry" >>"$LIVE_LOG"
    LIVE_TIME=$((SECONDS - start))
    clear_live
    return "${piped[0]}"
}

# shellcheck disable=SC2329 # (live calls it by name)
parse_plain() { [[ ${SEG// /} ]] && DETAIL=$SEG; return 1; }
# shellcheck disable=SC2329 # (live calls it by name)
parse_git() {
    [[ $SEG =~ ^(remote:\ *)?([A-Za-z\ ]+):\ +([0-9]+)% ]] || return 1
    PCT=${BASH_REMATCH[3]}
    case ${BASH_REMATCH[2]} in
        Receiving*) DETAIL=receiving ;;
        Resolving*) DETAIL=checking ;;
        Updating*) DETAIL='writing files' ;;
        *) DETAIL=preparing ;;
    esac
}
# Cargo draws its bar (term.progress.when = always): N/M gives the crates'
# part. The last one, aurora-viewer, takes minutes on its own.
# shellcheck disable=SC2329 # (live calls it by name)
parse_cargo() {
    local n m crates others
    if [[ $SEG =~ Building\ \[[^]]*\]\ *([0-9]+)/([0-9]+)(:\ *(.*))?$ ]]; then
        n=${BASH_REMATCH[1]} m=${BASH_REMATCH[2]} crates=${BASH_REMATCH[4]:-}
        ((m > 0)) || m=1
        COUNT=$n/$m
        ((FINAL_AT >= 0)) && return 0
        PCT=$((CRATE_SHARE * n / m))
        others=${crates//aurora-viewer(bin)/}
        others=${others//aurora-viewer/}
        if [[ $crates && -z ${others//[, ]/} ]] && ((n >= m - 2)); then
            FINAL_AT=$LIVE_TIME FINAL_FROM=$PCT
            DETAIL='aurora-viewer, the last step'
        elif [[ $crates ]]; then
            DETAIL=$crates
        fi
        return 0
    fi
    [[ $FINAL_AT -lt 0 && $SEG =~ ^\ *Compiling\ ([^\ ]+)\ v ]] && DETAIL=${BASH_REMATCH[1]}
    return 1
}

# A step that failed: the errors of its log, then the end.
stop_step() {
    local lines
    lines=$(command grep -E '^(error|fatal|E:)' "$LIVE_LOG" | head -n 8)
    [[ $lines ]] || lines=$(tail -n 8 "$LIVE_LOG")
    printf '\n%s     %s%s\n' "$DIM" "${lines//$'\n'/$'\n     '}" "$C0"
    row '' Log "$LIVE_LOG"
    die "$1"
}

# Git's own background jobs must not keep the lock either. In English:
# parse_git and stop_step read what it says.
git() { LC_ALL=C GIT_TERMINAL_PROMPT=0 command git "$@" 9>&-; }

# --- Tools -------------------------------------------------------------------
# What the build needs, and dlss-setup.sh after it (sl-ngx): a program, a
# library pkg-config knows or a header; its packages on Arch and on Debian
# and Ubuntu, those of docs/LINUX.md ("Building from source").
NEEDS=(
    'cmd git                git                  git'
    'cmd make               base-devel           build-essential'
    'cmd g++                base-devel           build-essential'
    'cmd cmake              cmake                cmake'
    'cmd clang              clang                clang'
    'cmd pkg-config         pkgconf              pkg-config'
    'lib alsa               alsa-lib             libasound2-dev'
    'lib libudev            systemd-libs         libudev-dev'
    'lib xkbcommon          libxkbcommon         libxkbcommon-dev'
    'lib wayland-client     wayland              libwayland-dev'
    'inc vulkan/vulkan.h    vulkan-headers       libvulkan-dev'
    'so  libvulkan.so.1     vulkan-icd-loader    libvulkan1'
    'so  libX11.so.6        libx11               libx11-6'
    'so  libXcursor.so.1    libxcursor           libxcursor1'
    'so  libXrandr.so.2     libxrandr            libxrandr2'
    'so  libXi.so.6         libxi                libxi6'
)
MISSING=() PACKAGES=() MANAGER=''

# (a program, not the git function above)
has() { type -P "$1" >/dev/null; }
# A library the viewer opens when it runs: the loader's cache names it (not
# the 32-bit one, which Steam and Wine install).
has_so() {
    { ldconfig -p || /sbin/ldconfig -p; } 2>/dev/null \
        | awk -v so="$1" '$1 == so && /x86-64/ { found = 1 } END { exit !found }'
}
add_package() { [[ " ${PACKAGES[*]-} " == *" $1 "* ]] || PACKAGES+=("$1"); }
find_missing() {
    local need kind what arch debian found
    MISSING=() PACKAGES=()
    for need in "${NEEDS[@]}"; do
        read -r kind what arch debian <<<"$need"
        found=
        case $kind in
            cmd) has "$what" && found=1 ;;
            lib) pkg-config --exists "$what" 2>/dev/null && found=1 ;;
            inc) printf '#include <%s>\n' "$what" | g++ -x c++ -fsyntax-only - 2>/dev/null && found=1 ;;
            so) has_so "$what" && found=1 ;;
        esac
        [[ $found ]] && continue
        MISSING+=("$what")
        case $MANAGER in
            pacman) add_package "$arch" ;;
            apt) add_package "$debian" ;;
        esac
    done
}
# rustup's cargo comes before a distribution's, which can be older, also in
# a terminal opened before rustup was installed.
find_cargo() {
    local bin
    bin=$(type -P rustup) || bin=${CARGO_HOME:-$HOME/.cargo}/bin/rustup
    bin=${bin%/*}
    if [[ -x $bin/rustup && -x $bin/cargo && $(type -P cargo) != "$bin/cargo" ]]; then
        PATH=$bin:$PATH
        hash -r
    fi
    has cargo
}
rust_text() {
    if has rustup; then rustup --version 2>/dev/null | head -n 1 | cut -d' ' -f1,2
    else printf '%s, installed without rustup' "$(rustc --version 2>/dev/null | cut -d' ' -f1,2)"; fi
}
show_tools() {
    has git && row ok Git "$(git --version | cut -d' ' -f3)"
    has g++ && row ok 'C++ tools' "g++ $(g++ -dumpfullversion 2>/dev/null)"
    has cmake && row ok CMake "$(cmake --version | head -n 1 | cut -d' ' -f3)"
    find_cargo && row ok Rust "$(rust_text)"
    if ((${#MISSING[@]})); then
        local list
        printf -v list '%s, ' "${MISSING[@]}"
        row ko Missing "${list%, }"
    fi
    find_cargo || row ko Missing Rust
}
# install_packages <package...>: with the distribution's manager.
install_packages() {
    # (-y alone would also remove what is in the way)
    local command=(apt-get install -y --no-remove)
    [[ $MANAGER == pacman ]] && command=(pacman -S --needed --noconfirm)
    has sudo || die 'These packages are missing, and sudo, which would install them, is too.' \
        "As root: ${command[*]} $*" 'Then run this again, as yourself.'
    if [[ $MANAGER == pacman ]]; then
        sudo "${command[@]}" "$@" 9>&- \
            || die 'pacman could not install them (above).' \
                'If a package was not found, update the system (sudo pacman -Syu), then run this again.' \
                "If sudo refused you, as root: ${command[*]} $*"
    else
        # (one source that does not answer must not stop the others)
        sudo apt-get update 9>&- || row warn apt 'not every package list could be read (above)'
        sudo env DEBIAN_FRONTEND=noninteractive "${command[@]}" "$@" 9>&- \
            || die 'apt could not install them (above).' "If sudo refused you, as root: ${command[*]} $*"
    fi
    hash -r
}
# rustup from rustup.rs, for this account. Downloaded to a file first: piped
# into sh, a download that fails is an empty script that succeeds.
install_rustup() {
    local installer=$BUILD/rustup-init.sh
    if has curl; then live Rust rustup-download parse_plain curl --proto '=https' --tlsv1.2 -sSf -o "$installer" https://sh.rustup.rs
    else live Rust rustup-download parse_plain wget --https-only -q -O "$installer" https://sh.rustup.rs; fi \
        || stop_step 'Downloading Rust (rustup.rs) failed.'
    # (a distribution's older Rust stays, and first in your terminals;
    # rustup's comes first for this script)
    live Rust rustup parse_plain env RUSTUP_INIT_SKIP_PATH_CHECK=yes \
        sh "$installer" -y --no-modify-path --profile minimal --default-toolchain none || stop_step 'Installing Rust failed.'
    rm -f "$installer"
    PATH=${CARGO_HOME:-$HOME/.cargo}/bin:$PATH
    hash -r
}
install_tools() {
    local rustup_rs='' list=''
    if ! find_cargo; then
        if [[ $MANAGER == pacman ]]; then add_package rustup
        else
            rustup_rs=1
            [[ $MANAGER == apt ]] && ! has curl && ! has wget && add_package curl
        fi
    fi
    if [[ -z $MANAGER ]] && ((${#MISSING[@]})); then
        die 'This script installs tools with pacman or apt, and this PC has neither.' \
            "Install these with your distribution's packages, then run it again:" "${MISSING[*]}"
    fi
    if [[ $rustup_rs && -z $MANAGER ]] && ! has curl && ! has wget; then
        die 'Rust is missing: install it from https://rustup.rs, then run this again.'
    fi
    say
    ((${#PACKAGES[@]})) && list="from $MANAGER (sudo asks for your password): ${PACKAGES[*]}"
    [[ $rustup_rs ]] && list+="${list:+; }Rust from rustup.rs, for your account"
    note "To install: $list."
    confirm 'Install them now?' || die 'Nothing was installed: these tools are needed to build the viewer.'
    say
    ((${#PACKAGES[@]})) && install_packages "${PACKAGES[@]}"
    [[ $rustup_rs ]] && install_rustup
    find_missing
    find_cargo || MISSING+=(Rust)
    ((${#MISSING[@]} == 0)) || die "Still not found: ${MISSING[*]}. Install them by hand, then run this again."
    show_tools
}

# The Rust version the project asks for (rust-toolchain.toml). rustup
# installs it; a Rust of the distribution's own serves when it is that
# version or a later one.
set_up_rust() {
    local channel have components list
    channel=$(sed -nE 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "$SRC/rust-toolchain.toml" 2>/dev/null | head -n 1)
    # (those it names too, or cargo stops to download them)
    components=$(sed -nE 's/^[[:space:]]*components[[:space:]]*=[[:space:]]*\[([^]]*)\].*/\1/p' "$SRC/rust-toolchain.toml" 2>/dev/null | head -n 1)
    components=${components//[\" ]/}
    if ! has rustup; then
        have=$(rustc --version 2>/dev/null | cut -d' ' -f2)
        if [[ -z $channel || $(printf '%s\n' "$channel" "$have" | sort -V | head -n 1) == "$channel" ]]; then
            row ok Rust "$have (your distribution's; the project asks for ${channel:-none})"
            return
        fi
        row warn Rust "$have is older than the $channel the viewer needs"
        if ! has curl && ! has wget; then
            [[ $MANAGER ]] || die "Install Rust $channel from https://rustup.rs, then run this again."
            list="curl from $MANAGER (sudo asks for your password), then "
        fi
        note "To install: ${list:-}Rust $channel from rustup.rs, for your account."
        confirm "Install it now? Your distribution's Rust stays." \
            || die "Nothing was installed: the viewer needs Rust $channel."
        [[ ${list:-} ]] && install_packages curl
        install_rustup
    fi
    if [[ $channel ]] && ! rustup toolchain list 2>/dev/null | command grep -q "^${channel//./\\.}-"; then
        live "Rust $channel" rust parse_plain rustup toolchain install "$channel" --profile minimal ${components:+--component "$components"} --no-self-update \
            || { row warn Rust "$channel $MID cargo will install it itself"; return; }
    fi
    row ok Rust "${channel:-stable}"
}

# --- Version -----------------------------------------------------------------
# Is there a viewer in folder $1 that can be run? (-x alone is true of a folder)
has_viewer() { [[ -f $1/$EXE && -x $1/$EXE ]]; }
# What version.txt says of the installed viewer.
read_installed() {
    INSTALLED='' INSTALLED_SHA='' HAS_DLSS='' INSTALLED_CHANNEL=stable
    local line first=1 channel=''
    [[ -f $VIEWER/version.txt ]] || return 0
    while IFS= read -r line; do
        [[ $first ]] && INSTALLED=${line#Aurora Viewer } first=
        [[ $line =~ ^commit:\ ([0-9a-f]{40})$ ]] && INSTALLED_SHA=${BASH_REMATCH[1]}
        [[ $line =~ ^channel:\ (stable|dev)$ ]] && channel=${BASH_REMATCH[1]}
        [[ $line =~ ^features:.*dlss ]] && HAS_DLSS=1
    done <"$VIEWER/version.txt"
    INSTALLED_CHANNEL=${channel:-stable}
    # (without its program, nothing is installed)
    has_viewer "$VIEWER" || INSTALLED='' INSTALLED_SHA='' HAS_DLSS=''
}
ask_channel() {
    local default=$1 answer
    [[ -t 0 && -t 1 ]] || { CHANNEL=$default; return; }
    printf '\n   %s?%s %sWhich version?%s\n' "$VIOLET" "$C0" "$BOLD" "$C0"
    printf '     %s1  Stable%s   the latest release\n' "$BOLD" "$C0"
    printf '     %s2  Dev%s      main, the latest changes: can be unstable\n' "$BOLD" "$C0"
    while :; do
        printf '     1 or 2, Enter for %s: ' "${default^}"
        read -r answer || die 'Nothing was chosen.'
        case ${answer,,} in
            '') CHANNEL=$default; return ;;
            1 | s | stable) CHANNEL=stable; return ;;
            2 | d | dev) CHANNEL=dev; return ;;
        esac
    done
}
channel_text() { if [[ $CHANNEL == dev ]]; then printf 'Dev: main, can be unstable'; else printf 'Stable: the latest release'; fi; }
# The commit to build, in SHA, and its name, in REF.
read_github() {
    local refs tag
    if [[ $CHANNEL == dev ]]; then
        refs=$(git ls-remote "$REPO_URL" refs/heads/main 2>/dev/null)
        SHA=${refs%%[[:space:]]*}
        [[ $SHA =~ ^[0-9a-f]{40}$ ]] || die 'Could not read main on GitHub (internet connection?).'
        REF="main ${SHA:0:9}"
    else
        refs=$(git ls-remote --tags "$REPO_URL" 2>/dev/null)
        tag=$(sed -nE 's/.*refs\/tags\/(v[0-9]+\.[0-9]+\.[0-9]+)$/\1/p' <<<"$refs" | sort -V | tail -n 1)
        [[ $tag ]] || die 'Could not read the releases on GitHub (internet connection?).'
        # An annotated tag's commit is on its ^{} line.
        SHA=$(awk -v t="refs/tags/$tag" '$2 == t { a = $1 } $2 == t "^{}" { b = $1 } END { print b ? b : a }' <<<"$refs")
        [[ $SHA =~ ^[0-9a-f]{40}$ ]] || die 'Could not read the releases on GitHub (internet connection?).'
        REF=$tag
    fi
}
show_news() {
    ((NEW_COUNT > 0)) || return 0
    row '' New "$NEW_COUNT commit(s) since yours"
    local line shown=0
    while IFS= read -r line; do note "$(fit "$line" $((cols - 22)))"; shown=$((shown + 1)); done <<<"$NEWS"
    ((NEW_COUNT > shown)) && note "$ELL and $((NEW_COUNT - shown)) more"
    return 0
}

# --- Install -----------------------------------------------------------------
# The package: the same files as the published release (scripts/package.ps1
# -Dlss, which needs PowerShell: keep the two in step).
make_package() {
    local out=$1 version=$2 dir license assets=$SRC/crates/aurora-viewer/assets
    rm -rf "$out"
    mkdir -p "$out/assets/emoji" "$out/assets/dictionaries" || return 1
    install -m755 "$BUILT" "$out/" || return 1
    install -m755 "$SRC/scripts/dlss-setup.sh" "$out/" || return 1
    install -m644 "$SRC/assets/emoji/LICENSE-OFL.txt" "$out/assets/emoji/" || return 1
    install -m644 "$assets/dictionaries/README.md" "$out/assets/dictionaries/" || return 1
    for license in "$assets"/dictionaries/*/LICENSE.txt; do
        [[ -f $license ]] || continue
        dir=${license%/LICENSE.txt}
        install -m644 "$license" "$out/assets/dictionaries/${dir##*/}-LICENSE.txt" || return 1
    done
    # (a release before 0.9.15 ships none of the fonts' licences)
    for license in "$assets"/fonts/LICENSE-*.txt; do
        [[ -f $license ]] || continue
        install -Dm644 "$license" "$out/assets/fonts/${license##*/}" || return 1
    done
    install -m644 "$SRC/LICENSE" "$SRC/NOTICE.md" "$SRC/README.md" "$SRC/packaging/linux/aurora-viewer.desktop" "$out/" || return 1
    install -m644 "$SRC/assets/branding/aurora-logo.svg" "$out/aurora-viewer.svg" || return 1
    printf '{\n  "schema": 1,\n  "version": "%s"\n}\n' "$version" >"$out/aurora-install.json"
}
viewer_running() {
    local exe
    for exe in /proc/[0-9]*/exe; do
        exe=$(readlink "$exe" 2>/dev/null) || continue
        [[ ${exe% (deleted)} == "$VIEWER/$EXE" ]] && return 0
    done
    return 1
}
# Deletes a viewer folder, what check_owned knows it by last: one that could
# only be deleted in part is still this script's own at the next run.
delete_viewer() {
    if [[ -d $1 && ! -L $1 ]]; then
        find "$1" -mindepth 1 -maxdepth 1 ! -name "$EXE" ! -name aurora-install.json -exec rm -rf {} + || return 1
    fi
    rm -rf "$1"
}
# The version before, set aside as viewer-update-old, becomes the backup.
save_backup() {
    # (without an exe that can be run it is no version before: the backup stays)
    if [[ -e $PREVIOUS ]] && ! has_viewer "$OLD"; then delete_viewer "$OLD"; return; fi
    delete_viewer "$PREVIOUS" && mv -T "$OLD" "$PREVIOUS"
}
# An install cut short between two names is undone or finished.
SWAPPING=
complete_swap() {
    SWAPPING=
    [[ -e $OLD || -L $OLD ]] || return 0
    # (an empty folder is no version before: the backup stays)
    rmdir "$OLD" 2>/dev/null && return
    # (nor is an empty one the new version)
    [[ -L $VIEWER ]] || rmdir "$VIEWER" 2>/dev/null
    if [[ -e $VIEWER || -L $VIEWER ]]; then save_backup; else mv -T "$OLD" "$VIEWER"; fi
}
# The entry of the desktop's menu. Its own name, so that the entry of another
# install of the viewer stays, and the icon where the viewer is. Another
# folder's entry stays too, as long as its viewer is there.
set_menu_entry() {
    local apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications entry owner exe
    entry=$apps/$MENU_ENTRY
    if [[ -e $entry || -L $entry ]]; then
        owner=$(sed -n 's/^X-Aurora-Folder=//p' "$entry" 2>/dev/null)
        if [[ ! $owner ]]; then
            row warn Menu "$entry is not this script's: left as it is"
            return
        fi
        if [[ $owner != "$DEST" ]] && has_viewer "$owner/viewer"; then
            row warn Menu "the entry stays with $owner"
            return
        fi
    fi
    # (quoted and escaped as the desktop entry specification asks:
    # docs/LINUX.md)
    # shellcheck disable=SC2016 # the sed expression's own $ and `
    exe=$(printf '%s' "$VIEWER/$EXE" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
    { mkdir -p "$apps" && EXEC="\"$exe\"" ICON=$VIEWER/aurora-viewer.svg FOLDER=$DEST awk '
        /^Name=/ { print $0 " (DLSS)"; next }
        /^Exec=/ { print "Exec=" ENVIRON["EXEC"]; next }
        /^Icon=/ { print "Icon=" ENVIRON["ICON"]; next }
        { print }
        END { print "X-Aurora-Folder=" ENVIRON["FOLDER"] }
    ' "$VIEWER/aurora-viewer.desktop" >"$entry"; } 2>/dev/null \
        || { row warn Menu "no entry: $apps cannot be written"; return; }
    row ok Menu 'Aurora Viewer (DLSS)'
}
dlss_installed() {
    local dir=${AURORA_DLSS_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/aurora-dlss}
    compgen -G "$dir/libnvidia-ngx-dlss.so.*" >/dev/null && compgen -G "$dir/libsl_ngx*.so" >/dev/null
}
show_done() {
    local seconds=$1 version=$2 ref=$3 previous=$4 dlss=$5
    printf '\n   %s%s%s %sDone in %s%s\n' "$GREEN" "$OK" "$C0" "$BOLD" "$(human "$seconds")" "$C0"
    printf '     Aurora %s %s %s %s DLSS\n' "$version" "$MID" "$ref" "$MID"
    row '' Start "$VIEWER/$EXE"
    [[ $previous ]] && row '' Before "$PREVIOUS/$EXE"
    if [[ $dlss ]]; then
        row '' DLSS 'NVIDIA files already installed'
    else
        row '' DLSS 'install it from the viewer:'
        note 'Preferences > Graphics > Image > Anti-aliasing'
        note '= NVIDIA DLSS, then "Install NVIDIA DLSS"'
    fi
    printf '\n   %s!%s If the viewer offers an update: decline it (it has no DLSS).\n' "$YELLOW" "$C0"
    printf '     Run this script again instead.\n'
}
offer_start() {
    local key
    [[ -t 0 && -t 1 ]] && has_viewer "$VIEWER" || return 0
    printf '\n   %sEnter%s  Start Aurora      %sany other key%s  Close ' "$BOLD" "$C0" "$BOLD" "$C0"
    drain
    IFS= read -rsn1 key || key=x
    say
    [[ -z $key ]] || return 0
    (cd "$VIEWER" && exec setsid "./$EXE" </dev/null >/dev/null 2>&1 9>&-) &
}

# --- Demo ----------------------------------------------------------------------
# --demo plays every step with made-up values: nothing is read from GitHub,
# downloaded, built, installed or written.
fake() {
    local label=$1 ticks=$2 scale=$3 i
    PCT=0 COUNT='' DETAIL=$4 FINAL_AT=-1
    read_width
    [[ $TTY ]] || say "   $label$ELL"
    for ((i = 0; i <= ticks; i++)); do
        PCT=$((100 * i / ticks))
        [[ $label == Building ]] && {
            COUNT=$((1180 * i / ticks))/1180
            ((i * 10 > ticks * 6)) && DETAIL='aurora-viewer, the last step'
        }
        draw_live "$label" $((i * scale))
        sleep 0.1
    done
    clear_live
}
demo() {
    note 'Demo: every step is simulated with made-up values. Nothing is downloaded, built or installed.'
    if [[ $ASKED ]]; then CHANNEL=$ASKED; else ask_channel stable; fi
    local ref=v0.9.6 version=0.9.6
    [[ $CHANNEL == dev ]] && ref='main 5e6f7a8b9' version=0.9.6+48.g5e6f7a8b9
    NEW_COUNT=3 NEWS=$'feat(ui): an example of a commit subject\nfix(avatar): another one\nperf(render): and a third'
    step 1
    row '' Version "$(channel_text)"
    row ok Git 2.47.1
    row ok 'C++ tools' 'g++ 15.2.1'
    row ko Missing 'cmake, Rust'
    fake CMake 15 1 installing
    row ok CMake 3.31.2
    row ok Rust 'rustup 1.28.2'
    step 2
    row '' Installed 0.9.5
    note "1a2b3c4d5 $MID DLSS"
    row '' 'On GitHub' "$ref $MID 2026-01-01 12:00"
    show_news
    step 3
    fake Downloading 20 1 receiving
    row ok Source "$ref"
    step 4
    row ok Graphics 'NVIDIA GeForce RTX (demo)'
    row ok Memory '32 GB'
    row ok Disk '200 GB free'
    row ok Rust 1.100.0
    note 'about 12 min last time; the installed viewer stays usable.'
    fake Building 60 12 'syn, serde, wgpu'
    step 5
    row ok Built 'in 12 min'
    row ok Package "Aurora $version"
    row ok Viewer "Aurora $version"
    row ok Backup "viewer-previous $MID the version before"
    row ok Menu 'Aurora Viewer (DLSS)'
    show_done 745 "$version" "$ref" 1 ''
    say
    note 'Demo: nothing was changed.'
}

# --- The run ---------------------------------------------------------------------
check_folder() {
    local dir folder home
    # (it separates folders in lists: Cargo and Git would take it for two)
    [[ $DEST != *:* ]] || die "The folder's path has a : in it ($DEST)." \
        'Cargo cannot build there: rename the folder, or put this script in another, then run it from there.'
    home=$(realpath -m "$HOME")
    for dir in / "$HOME" "$HOME"/{Desktop,Documents,Downloads} DESKTOP DOCUMENTS DOWNLOAD; do
        folder=$dir
        # (the desktop's own names for them, translated)
        [[ $dir == /* ]] || folder=$(xdg-user-dir "$dir" 2>/dev/null) || continue
        if [[ $DEST == "$(realpath -m "$folder")" ]]; then
            die "This script is directly in $DEST." \
                'Put it in a folder of its own (for example ~/Aurora-DLSS), then run it from there.'
        fi
    done
    # (a home folder kept in Git for its settings is no copy of the repository)
    dir=$DEST
    while [[ $dir && $dir != "$home" ]]; do
        if [[ -e $dir/.git ]]; then
            die "This script is inside a Git repository ($dir)." \
                'Copy it into a folder of its own (for example ~/Aurora-DLSS), then run it from there.'
        fi
        dir=${dir%/*}
    done
}
# This script deletes and replaces these: one it does not know as its own is
# someone else's, and stops it.
check_owned() {
    local dir
    for dir in "$BUILD" "$VIEWER" "$PREVIOUS" "$NEW" "$OLD"; do
        [[ -e $dir ]] || continue
        [[ -d $dir && -r $dir && -z $(ls -A "$dir" 2>/dev/null) ]] && continue
        if [[ $dir == "$BUILD" ]]; then
            # (take_lock's, always empty: the first file made, the last deleted)
            [[ -f $dir/run.lock && ! -s $dir/run.lock ]] && continue
        else
            [[ -f $dir/$EXE || -f $dir/aurora-install.json ]] && continue
        fi
        die "$dir is there already, and this script does not know it as its own." \
            'If it is left from a run of this script that was cut short, delete it yourself.' \
            'Otherwise put this script in a new folder (for example ~/Aurora-DLSS), then run it from there.'
    done
}
take_lock() {
    mkdir -p "$BUILD" || die "$DEST cannot be written to."
    exec 9>>"$BUILD/run.lock" || die "$DEST cannot be written to."
    has flock || return 0
    flock -n 9 || die 'Another update of this folder is already running: wait for it to finish, then run this again.'
}
gpu_row() {
    local model vendor
    model=$(sed -n 's/^Model:[[:space:]]*//p' /proc/driver/nvidia/gpus/*/information 2>/dev/null | head -n 1)
    if [[ $model ]]; then row ok Graphics "$model"; return; fi
    for vendor in /sys/class/drm/card*/device/vendor; do
        if [[ $(cat "$vendor" 2>/dev/null) == 0x10de ]]; then
            row warn Graphics "NVIDIA card without NVIDIA's own driver $MID DLSS needs it"
            return
        fi
    done
    row warn Graphics "no NVIDIA card found $MID no DLSS, FSR instead"
}

main() {
    [[ -f $SELF ]] || die 'Save this script in a folder of its own (for example ~/Aurora-DLSS), then run it from there.'
    local arg check='' force='' clean='' demo='' start=$SECONDS
    ASKED=
    for arg in "$@"; do
        # (the .bat's spelling, -Stable, does too)
        case ${arg,,} in
            -stable | --stable) ASKED=stable ;;
            -dev | --dev) ASKED=dev ;;
            -check | --check) check=1 ;;
            -force | --force) force=1 ;;
            -clean | --clean) clean=1 ;;
            -demo | --demo) demo=1 ;;
            # (the comment block at the top, whatever its length)
            -h | -help | --help) awk 'NR == 1 { next } !/^#/ { exit } { sub(/^# ?/, ""); print }' "$SELF"; exit 0 ;;
            *) die "Unknown option: $arg (see --help)." ;;
        esac
    done

    # (not dirname: $() would cut a line end off the folder's name)
    DEST=${SELF%/*} DEST=${DEST:-/}
    VIEWER=$DEST/viewer PREVIOUS=$DEST/viewer-previous BUILD=$DEST/build
    # (the two sides of an install while it swaps them: complete_swap)
    NEW=$DEST/viewer-update-new OLD=$DEST/viewer-update-old
    SRC=$BUILD/source CACHE=$BUILD/cache LOGS=$BUILD/logs
    trap 'clear_live; [[ ! $SWAPPING ]] || complete_swap' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM HUP
    read_width
    trap read_width WINCH

    printf '\n   %sAurora Viewer%s %s %sNVIDIA DLSS%s\n\n' "$BOLD" "$C0" "$MID" "$GREEN" "$C0"
    row '' Folder "$DEST"
    if [[ $demo ]]; then demo; return; fi

    ((EUID != 0)) || die 'Run this as yourself, without sudo: it asks for your password when it needs it.'
    [[ $(uname -sm) == 'Linux x86_64' ]] || die 'DLSS is for Linux on x86-64 PCs (on Windows: aurora-dlss-updater.bat).'
    check_folder
    check_owned
    # Settings of this terminal that would change what is built, or where.
    unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE AURORA_VERSION_TAG CARGO_BUILD_TARGET RUSTUP_TOOLCHAIN
    # (nor does Git ever work in a repository further up)
    export GIT_CEILING_DIRECTORIES=$BUILD

    # --check in a folder where nothing was built writes nothing at all.
    [[ $check && ! -d $BUILD ]] || take_lock
    if [[ $clean ]]; then
        # (the lock last: a run started meanwhile waits for another time)
        find "$BUILD/" -mindepth 1 -maxdepth 1 ! -name run.lock -exec rm -rf {} + \
            || die "$BUILD could not be deleted entirely."
        rm -f "$BUILD/run.lock"
        rmdir "$BUILD" 2>/dev/null
        printf '\n   %s%s%s %sBuild folder deleted%s\n' "$GREEN" "$OK" "$C0" "$BOLD" "$C0"
        say '     The viewer is untouched; the next update rebuilds everything.'
        return
    fi
    [[ $check ]] || complete_swap || die "An install was cut short, and $OLD could not be moved to its place (above)."
    [[ -d $BUILD ]] && { mkdir -p "$LOGS" || die "$DEST cannot be written to."; }
    [[ $check ]] || cat >"$BUILD/README.txt" <<'EOF'
The DLSS Compiler/Updater's work folder: the viewer's source, the build
cache and the logs (about 4 GB).

It is safe to delete (or run "bash aurora-dlss-updater.sh --clean"): the installed
viewer does not use it. The next update then rebuilds everything.
EOF

    read_installed
    if [[ $ASKED ]]; then CHANNEL=$ASKED
    elif [[ $check ]]; then CHANNEL=$INSTALLED_CHANNEL
    else ask_channel "$INSTALLED_CHANNEL"; fi

    # --- 1. Tools
    step 1
    row '' Version "$(channel_text)"
    # (Debian and Ubuntu have a game, and a package, with a program of that name)
    if has pacman && [[ ! -e /etc/debian_version ]]; then MANAGER=pacman; elif has apt-get; then MANAGER=apt; fi
    find_missing
    show_tools
    if ((${#MISSING[@]})) || ! find_cargo; then
        if [[ $check ]]; then
            note 'Run this script without --check to install them.'
            has git || return 0
        else
            install_tools
        fi
    fi

    # --- 2. Version
    step 2
    read_github
    local have_source='' info='' subject='' target=$REF up_to_date=''
    NEW_COUNT=0 NEWS=''
    # (a download cut short, or half deleted, starts again, and a link to a
    # copy of yours is not touched)
    if [[ ! -L $SRC && -d $SRC/.git && $(git -C "$SRC" config --get remote.origin.url 2>/dev/null) == "$REPO_URL" ]]; then
        have_source=1
        live Checking git-fetch parse_git git -C "$SRC" fetch --progress --force --tags origin \
            '+refs/heads/main:refs/remotes/origin/main' || stop_step 'Reading GitHub failed. If the internet works, run this once with --clean.'
        info=$(git -C "$SRC" log -1 --date=format:'%Y-%m-%d %H:%M' --format='%cd' "$SHA" 2>/dev/null)
        subject=$(git -C "$SRC" log -1 --format='%s' "$SHA" 2>/dev/null)
    fi
    [[ $info ]] && target="$REF $MID $info"
    if [[ $INSTALLED ]]; then
        row '' Installed "$INSTALLED"
        note "${INSTALLED_SHA:0:9} $MID $([[ $HAS_DLSS ]] && echo DLSS || echo 'NO DLSS')"
    elif has_viewer "$VIEWER"; then
        row warn Installed 'unknown version'
    elif [[ -e $OLD ]]; then
        row warn Installed 'an install was cut short: an update puts the viewer back first'
    else
        row '' Installed 'nothing yet'
    fi
    row '' 'On GitHub' "$target"
    [[ $subject ]] && note "$(fit "$subject" $((cols - 22)))"
    if [[ $have_source && $INSTALLED_SHA && $INSTALLED_SHA != "$SHA" ]]; then
        NEW_COUNT=$(git -C "$SRC" rev-list --count "$INSTALLED_SHA..$SHA" 2>/dev/null) || NEW_COUNT=0
        if ((NEW_COUNT > 0)); then
            NEWS=$(git -C "$SRC" log --format='%s' -n 8 "$INSTALLED_SHA..$SHA" 2>/dev/null)
            show_news
        elif git -C "$SRC" merge-base --is-ancestor "$SHA" "$INSTALLED_SHA" 2>/dev/null; then
            # Dev to Stable: the release is older than the viewer installed.
            note 'Older than the version installed: back to the latest release.'
        fi
    fi
    [[ $INSTALLED_SHA == "$SHA" && $HAS_DLSS ]] && has_viewer "$VIEWER" && up_to_date=1
    # The same commit, from Dev to Stable: one built before its release was
    # tagged has not the release's version. From there on, the other channel.
    if [[ $up_to_date && $CHANNEL != "$INSTALLED_CHANNEL" ]]; then
        if [[ $CHANNEL == stable && $INSTALLED != "${REF#v}" ]]; then up_to_date=
        elif [[ ! $check && ! $force ]]; then sed -i "s/^channel: .*/channel: $CHANNEL/" "$VIEWER/version.txt"; fi
    fi
    if [[ $up_to_date && ! $force ]]; then
        printf '\n   %s%s%s %sUp to date%s  %s  nothing to do\n' "$GREEN" "$OK" "$C0" "$BOLD" "$C0" "$MID"
        # (the folder may have moved since)
        [[ $check ]] || { set_menu_entry >/dev/null; offer_start; }
        return
    fi
    if [[ $check ]]; then
        info='Not installed yet'
        [[ $INSTALLED || -e $OLD ]] && info='An update is available'
        printf '\n   %s!%s %s%s%s  %s  run this script without --check\n' "$YELLOW" "$C0" "$BOLD" "$info" "$C0" "$MID"
        return
    fi

    # --- 3. Source
    step 3
    if [[ ! $have_source ]]; then
        rm -rf "$SRC"
        # Without the old versions of the files, but with the history: the
        # viewer's version number comes from git describe.
        live Downloading git-clone parse_git git clone --progress --origin origin --filter=blob:none --no-checkout "$REPO_URL" "$SRC" \
            || stop_step 'Downloading the source failed.'
    fi
    # (left by a run that was killed: the lock above says none is going on)
    rm -f "$SRC/.git/index.lock"
    live Files git-checkout parse_git git -C "$SRC" checkout --progress --detach --force "$SHA" \
        || stop_step 'Setting up the source failed. If it fails again, run this once with --clean.'
    git -C "$SRC" clean -fdx --quiet 2>/dev/null
    row ok Source "$REF"

    # --- 4. Build
    step 4
    gpu_row
    local ram free first_build='' total=0 final=0 key value duration
    ram=$(awk '/^MemTotal:/ { printf "%d", $2 / 1048576 + 0.5 }' /proc/meminfo)
    if ((ram >= 16)); then row ok Memory "$ram GB"
    else row warn Memory "$ram GB $MID close games and browsers while it builds"; fi
    [[ -d $CACHE/release ]] || first_build=1
    free=$(df -Pk "$BUILD" | awk 'NR == 2 { printf "%d", $4 / 1048576 }')
    if [[ $first_build ]] && ((free < 10)); then
        row warn Disk "$free GB free $MID the first build takes about 4"
        confirm 'Carry on anyway?' || die 'Stopped: free some space, then run this again.'
    else
        row ok Disk "$free GB free"
    fi
    set_up_rust
    # How much of the bar the crates fill before aurora-viewer: from the last
    # build, else a guess (the other crates are cached after the first build).
    if [[ -f $BUILD/timings.txt ]]; then
        while IFS='=' read -r key value; do
            [[ $value =~ ^[0-9]+$ ]] || continue
            case $key in total) total=$value ;; final) final=$value ;; esac
        done <"$BUILD/timings.txt"
    fi
    if ((total > 0 && final > 0 && final <= total)); then
        CRATE_SHARE=$((100 * (total - final) / total)) GUESS_FINAL=$final
        ((CRATE_SHARE < 5)) && CRATE_SHARE=5
        ((CRATE_SHARE > 90)) && CRATE_SHARE=90
    elif [[ $first_build ]]; then CRATE_SHARE=50 GUESS_FINAL=900
    else CRATE_SHARE=10 GUESS_FINAL=600; fi
    if [[ $first_build ]]; then duration='20 min to 1 h the first time'
    elif ((total > 0)); then duration="about $(human "$total") last time"
    else duration='usually 10 to 20 min'; fi
    note "$duration; the installed viewer stays usable."
    # As the release's Linux build, plus DLSS. The version comes from this
    # checkout's Git (0.9.x on a release, 0.9.x+N.g<commit> on main).
    # (the build folder too: a Cargo configuration may put it elsewhere,
    # and --clean would not find it)
    cd "$SRC" || die "$SRC is gone."
    # A Cargo configuration that names a target puts the program one folder
    # deeper. The old ones go first: the one there afterwards is this build's.
    rm -f "$CACHE/release/$EXE" "$CACHE"/*/release/"$EXE"
    if ! live Building build parse_cargo env \
        CARGO_TARGET_DIR="$CACHE" CARGO_BUILD_BUILD_DIR="$CACHE" CARGO_PROFILE_RELEASE_STRIP=debuginfo \
        CARGO_TERM_PROGRESS_WHEN=always CARGO_TERM_PROGRESS_WIDTH=120 CARGO_TERM_COLOR=never \
        cargo build --release --locked -p aurora-viewer --features aurora-viewer/dlss; then
        stop_step 'The build failed: the installed viewer was not touched.'
    fi
    cd "$DEST" || die "$DEST is gone."
    total=$LIVE_TIME
    ((FINAL_AT >= 0)) && final=$((LIVE_TIME - FINAL_AT))
    # (a build cargo had nothing to do for says nothing of the next one)
    ((total < 30)) || printf 'total=%s\nfinal=%s\n' "$total" "$final" >"$BUILD/timings.txt"

    # --- 5. Install
    step 5
    row ok Built "in $(human "$total")"
    local reported version package=$BUILD/package had_viewer='' asked=''
    for BUILT in "$CACHE/release/$EXE" "$CACHE"/*/release/"$EXE"; do [[ -f $BUILT ]] && break; done
    # (in English, whatever the system's language)
    reported=$("$BUILT" --version --language=en 2>/dev/null)
    [[ $reported =~ ^Aurora\ Viewer\ ([0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.+-]+)?)$ ]] \
        || die "The built viewer gave no valid version ('$reported'): the installed viewer was not touched."
    version=${BASH_REMATCH[1]}
    make_package "$package" "$version" || die 'The viewer package could not be prepared: the installed viewer was not touched.'
    {
        say "Aurora Viewer $version"
        say "$([[ $CHANNEL == dev ]] && echo main || echo "$REF"): $(git -C "$SRC" log -1 --format='%h %s (%ci)')"
        say "channel: $CHANNEL"
        say "commit: $SHA"
        say 'features: dlss'
        say "built on $(date '+%Y-%m-%d %H:%M')"
    } >"$package/version.txt" || die 'The viewer package could not be prepared: the installed viewer was not touched.'
    row ok Package "Aurora $version"
    while viewer_running; do
        [[ $asked ]] || printf '\n   %s!%s %sThe viewer of this folder is open: close it, then press Enter.%s\n' "$YELLOW" "$C0" "$BOLD" "$C0"
        asked=1
        read -r _ || die 'The viewer of this folder is open: close it, then run this again (the build is kept).'
    done

    # The old viewer becomes viewer-previous; the new one takes its place.
    # A skins folder of yours follows the viewer.
    if [[ -d $VIEWER/skins ]]; then
        cp -a "$VIEWER/skins" "$package/" || die 'Your skins folder could not be copied: the installed viewer was not touched.'
    fi
    # The new one goes next to it first: after that, only names change, and
    # the old backup goes last.
    { delete_viewer "$NEW" && mv -T "$package" "$NEW"; } \
        || die 'The new viewer could not be put in place: the installed viewer was not touched.'
    SWAPPING=1
    if [[ -e $VIEWER || -L $VIEWER ]]; then
        has_viewer "$VIEWER" && had_viewer=1
        mv -T "$VIEWER" "$OLD" || die 'The installed version could not be set aside: it was not touched.'
    fi
    if ! mv -T "$NEW" "$VIEWER"; then
        complete_swap
        has_viewer "$VIEWER" && die 'The install failed: the version before is back in place.'
        die 'The install failed.'
    fi
    row ok Viewer "Aurora $version"
    if ! complete_swap; then
        # (what is left of an incomplete viewer goes at the next run)
        ! has_viewer "$OLD" || row warn Backup 'viewer-previous could not be replaced (above): delete it yourself. The version before is in viewer-update-old.'
        had_viewer=
    fi
    [[ $had_viewer ]] && row ok Backup "viewer-previous $MID the version before"
    set_menu_entry
    # The 30 newest logs are kept (their names start with the date).
    local logs=("$LOGS"/*.log)
    ((${#logs[@]} > 30)) && rm -f -- "${logs[@]:0:${#logs[@]}-30}"

    local dlss=''
    dlss_installed && dlss=1
    show_done $((SECONDS - start)) "$version" "$REF" "$had_viewer" "$dlss"
    offer_start
}

# (empty when the script is piped into bash: main says so)
SELF=$(realpath "${BASH_SOURCE[0]:-}" 2>/dev/null)
# (read whole before it runs: a new copy saved over this one changes nothing)
{ main "$@"; exit; }
