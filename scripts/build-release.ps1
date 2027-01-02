<#
.SYNOPSIS
    Builds the latest main of GitHub (or a PR) in --release, next to the
    repository: ..\RELEASE\Aurora-Viewer\aurora-viewer.exe, ready to launch.

.DESCRIPTION
    The code built always comes from GitHub, never from the local
    repository: neither uncommitted changes nor unpushed commits go into it.
    ..\RELEASE\src is a reserved worktree, reset each time on the requested
    commit; its target\ is kept from one build to the next (only what
    changed is rebuilt). version.txt gives the version reported by the
    viewer and the commit built; the git tag is authoritative.
    The first run creates ..\RELEASE\build-release.bat (double-click).

    Building a PR runs its code on this PC: -Pr builds only the PR of a
    branch of the repository or of a team member's own fork, never an outside
    contributor's (Get-PrBuildRefusal, common.ps1), and puts src back on main
    once done, so that the launcher never runs a PR's copy of this script.

.EXAMPLE
    ./scripts/build-release.ps1          # latest main of GitHub
    ./scripts/build-release.ps1 -Pr 42   # PR 42
#>
param(
    [int]$Pr,
    # the commit the PR must be at: a newer one is not built (scripts/qa-pr.ps1)
    [ValidatePattern('^([0-9a-f]{40})?$')][string]$Commit,
    # another folder for the viewer than ..\RELEASE\Aurora-Viewer; it is replaced
    # when an earlier build made it
    [string]$Out
)
. "$PSScriptRoot\common.ps1"
if ($Commit -and -not $Pr) { throw '-Commit goes with -Pr.' }
# from PowerShell's folder, not the process's
if ($Out) { $Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out) }
if ($Out -and (Test-Path -LiteralPath $Out) -and -not (Test-Path -LiteralPath (Join-Path $Out 'version.txt'))) { throw "$Out is not a folder this script made: it stays as it is, and nothing was built." }

$p = Get-AuroraPaths
$rel = Join-Path $p.Root 'RELEASE'
$src = Join-Path $rel 'src'
if (-not $Out) { $Out = Join-Path $rel 'Aurora-Viewer' }
New-Item -ItemType Directory -Force -Path $rel -ErrorAction Stop | Out-Null

# Double-click launcher (build-release.bat 42 builds PR 42). It runs src's
# copy of this script, which is main's: a build of main leaves src on it, and
# a PR's build puts src back on main once done (below), never leaving a PR's
# scripts there to be run by the next double-click. When src lacks the script
# (an older commit), it first puts src back on GitHub's main, and only then
# falls back to the repository's copy, which it also runs when src is no
# longer a Git worktree (recreated below).
# Only written once: cmd reads a .bat from disk while running it.
# PSModulePath is emptied for Windows PowerShell to rebuild it: from PowerShell
# 7, cmd hands down that edition's module paths, which hide cmdlets from 5.1.
# On Linux the same launcher is build-release.sh; on macOS build-release.command,
# which Finder opens in Terminal.
# $IsWindows is unset in Windows PowerShell 5.1; that edition is Windows.
$onWindows = ($PSVersionTable.PSEdition -eq 'Desktop') -or $IsWindows
$bat = Join-Path $rel $(if ($IsMacOS) { 'build-release.command' } elseif ($IsLinux) { 'build-release.sh' } else { 'build-release.bat' })
if (-not $onWindows -and -not (Test-Path -LiteralPath $bat)) {
    @(
        '#!/bin/sh'
        '# opened by Finder (macOS), no shell profile may have been read: Homebrew has pwsh and git, rustup has cargo'
        'for b in /opt/homebrew/bin /usr/local/bin; do'
        '    [ -x "$b/brew" ] && case ":$PATH:" in *":$b:"*) ;; *) PATH="$b:$PATH" ;; esac'
        'done'
        '[ -x "$HOME/.cargo/bin/cargo" ] && case ":$PATH:" in *":$HOME/.cargo/bin:"*) ;; *) PATH="$HOME/.cargo/bin:$PATH" ;; esac'
        'export PATH'
        'self=$(readlink -f -- "$0")'
        '# double-clicked: open a terminal, as Windows opens a console for a .bat'
        'if [ ! -t 1 ] && [ -z "$AURORA_TOOLS_IN_TERMINAL" ] && { [ -n "$WAYLAND_DISPLAY" ] || [ -n "$DISPLAY" ]; }; then'
        '    export AURORA_TOOLS_IN_TERMINAL=1'
        '    for t in ${TERMINAL:+"$TERMINAL -e"} xdg-terminal-exec "konsole -e" "gnome-terminal --" "kgx --" "ptyxis --" kitty foot "alacritty -e" "wezterm start --" "ghostty -e" "xterm -e"; do'
        '        command -v "${t%% *}" >/dev/null 2>&1 && exec $t "$self" "$@"'
        '    done'
        'fi'
        'd=$(dirname -- "$self")'
        's=$d/src/scripts/build-release.ps1'
        '[ -f "$s" ] || { git -C "$d/src" fetch origin main --quiet && git -C "$d/src" checkout --detach --force --quiet origin/main; }'
        'git -C "$d/src" rev-parse --git-dir >/dev/null 2>&1 || s='
        "[ -f `"`$s`" ] || s='$((Join-Path $p.Main 'scripts/build-release.ps1') -replace "'", "'\''")'"
        'pwsh -NoProfile -File "$s" "$@"'
        'printf "Press Enter to close. "; read -r _'
    ) -join "`n" | Set-Content -LiteralPath $bat -NoNewline -ErrorAction Stop
    Add-Content -LiteralPath $bat -Value '' -ErrorAction Stop
    chmod +x $bat
}
if ($onWindows -and -not (Test-Path -LiteralPath $bat)) {
    @(
        '@echo off'
        'set "S=%~dp0src\scripts\build-release.ps1"'
        'if not exist "%S%" (git -C "%~dp0src" fetch origin main --quiet && git -C "%~dp0src" checkout --detach --force --quiet origin/main)'
        'git -C "%~dp0src" rev-parse --git-dir >nul 2>nul || set "S="'
        "if not exist `"%S%`" set `"S=$(Join-Path $p.Main 'scripts\build-release.ps1')`""
        'set "PSModulePath="'
        'powershell -NoProfile -ExecutionPolicy Bypass -File "%S%" %*'
        'pause'
    ) | Set-Content -LiteralPath $bat -Encoding ASCII -ErrorAction Stop
}

if (Test-InUse $out) { throw "The viewer in $out is open: close it, then run again." }

# the commit to build, straight from GitHub
if ($Pr) {
    # Whose branch it is, from GitHub, before anything of the PR reaches this
    # PC; then the commit GitHub named is the one built, not a later push.
    $mainRepo = Get-MainRepo $p.Main
    if (-not $mainRepo) { throw "No GitHub remote in $($p.Main): PR #$Pr cannot be checked before it is built." }
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "GitHub CLI (gh) not found: it checks PR #$Pr before it is built." }
    $json = gh api "repos/$mainRepo/pulls/$Pr" --jq '{sha: .head.sha, repo: .head.repo.full_name, owner: .head.repo.owner.login, author: .user.login, association: .author_association}' 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $json) { throw "PR #$Pr not found on $mainRepo (gh api failed: is gh logged in?)." }
    $info = ($json | Out-String) | ConvertFrom-Json
    $refusal = Get-PrBuildRefusal $Pr $info $mainRepo
    if ($refusal) { throw $refusal }
    Invoke-Checked 'git fetch' { git -C $p.Main fetch origin "pull/$Pr/head" --tags --quiet }
    $sha = (git -C $p.Main rev-parse FETCH_HEAD).Trim()
    if ($sha -ne [string]$info.sha) { throw "PR #$Pr changed while it was checked: run again." }
    if ($Commit -and $sha -ne $Commit) { throw "PR #$Pr is at commit $($sha.Substring(0, 9)) now, not $($Commit.Substring(0, 9)): nothing was built." }
    $what = "PR #$Pr"
} else {
    Invoke-Checked 'git fetch' { git -C $p.Main fetch origin main --tags --quiet }
    $sha = (git -C $p.Main rev-parse origin/main).Trim()
    $what = 'main'
}

# A src\ that is no longer a worktree of this repository (repository
# recloned or moved, worktree pruned: its .git points to metadata Git no
# longer has) is recreated; its target\ is set aside, then put back.
$kept = Join-Path $rel 'target.kept'
if (Test-Path -LiteralPath $src) {
    $common = $null
    if (Test-Path -LiteralPath (Join-Path $src '.git')) {
        $common = git -C $src rev-parse --path-format=absolute --git-common-dir 2>$null
        if ($LASTEXITCODE -ne 0) { $common = $null }
    }
    if (-not $common -or [IO.Path]::GetFullPath($common.Trim()) -ne [IO.Path]::GetFullPath((Join-Path $p.Main '.git'))) {
        Write-Host "$(Join-Path 'RELEASE' 'src') is no longer a worktree of this repository: recreating it (its build cache is kept)." -ForegroundColor Yellow
        $srcTarget = Join-Path $src 'target'
        if ((Test-Path -LiteralPath $srcTarget) -and -not (Test-Path -LiteralPath $kept)) {
            Move-Item -LiteralPath $srcTarget -Destination $kept -ErrorAction Stop
        }
        Remove-Item -LiteralPath $src -Recurse -Force -ErrorAction Stop
    }
}

# A PR's build puts src back on main once done, whatever happens (a failed
# build, Ctrl+C): the launcher runs src's copy of this script, so the next
# double-click, a build of main included, never runs the PR's scripts.
try {
    # reset the reserved worktree on it; target\ is ignored by git, so kept
    if (Test-Path -LiteralPath $src) {
        Invoke-Checked 'git checkout' { git -C $src checkout --detach --force --quiet $sha }
        Invoke-Checked 'git clean' { git -C $src clean -fd --quiet }
    } else {
        # forgets a src\ deleted by hand, whose registration would block the add
        Invoke-Checked 'git worktree prune' { git -C $p.Main worktree prune }
        Invoke-Checked 'git worktree add' { git -C $p.Main worktree add --detach $src $sha }
        if (Test-Path -LiteralPath $kept) { Move-Item -LiteralPath $kept -Destination (Join-Path $src 'target') -ErrorAction Stop }
    }

    Write-Host "Building $what ($($sha.Substring(0, 9))) in --release…" -ForegroundColor Cyan
    $sw = [Diagnostics.Stopwatch]::StartNew()
    Push-Location $src
    # A shell inherited from a release job must not stamp another commit with
    # its tag. The local build resolves the version from this checkout's Git.
    $previousVersionTag = [Environment]::GetEnvironmentVariable('AURORA_VERSION_TAG', 'Process')
    # The OpenXR loader built in, like the published exe (release.yml): without
    # it, VR depends on an openxr_loader.dll found on the PC, which a headset
    # software update can remove. Building it needs CMake (docs/VR_WINDOWS.md).
    # On Linux and macOS the published binary has neither (release.yml): no
    # static loader, and its debug info stripped (about 490 MB with it), as here.
    $features = @()
    $previousStrip = $env:CARGO_PROFILE_RELEASE_STRIP
    if (-not $onWindows) {
        $env:CARGO_PROFILE_RELEASE_STRIP = 'debuginfo'
    } elseif (Get-Command cmake -ErrorAction SilentlyContinue) {
        $features = '--features', 'xr-static-loader'
    } else {
        Write-Host 'CMake not found: the OpenXR loader is not built in, VR will need an openxr_loader.dll on this PC. Install CMake (winget install Kitware.CMake) to build it in.' -ForegroundColor Yellow
    }
    try {
        # Removed, not emptied: PowerShell 7 passes $null to a .NET string as
        # '', and an empty AURORA_VERSION_TAG is a tag the build refuses.
        Remove-Item -LiteralPath Env:AURORA_VERSION_TAG -ErrorAction SilentlyContinue
        # the Rust version this commit names, one install at a time for the PC
        Install-RustVersion $src
        Invoke-Checked 'cargo build' { cargo build --release --locked -p aurora-viewer @features }
    } finally {
        if ($null -ne $previousVersionTag) {
            [Environment]::SetEnvironmentVariable('AURORA_VERSION_TAG', $previousVersionTag, 'Process')
        }
        if (-not $onWindows) {
            if ($null -eq $previousStrip) { Remove-Item -LiteralPath Env:CARGO_PROFILE_RELEASE_STRIP -ErrorAction SilentlyContinue }
            else { $env:CARGO_PROFILE_RELEASE_STRIP = $previousStrip }
        }
        Pop-Location
    }

    # Use the built commit's verifier when available, just like package.ps1.
    # Older revisions do not understand --version: invoking it would open a
    # viewer, so keep their existing packaging path without querying the exe.
    $exeName = if ($onWindows) { 'aurora-viewer.exe' } else { 'aurora-viewer' }
    $builtExe = Join-Path $src "target\release\$exeName"
    $reportedVersion = $null
    $verifyVersion = Join-Path $src 'scripts\verify-version.ps1'
    if (Test-Path -LiteralPath $verifyVersion) {
        $reportedVersion = (& $builtExe --version | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or $reportedVersion -notmatch '^Aurora Viewer (\S+)$') {
            throw "The built viewer did not report a valid version: '$reportedVersion'."
        }
        $exactTag = git -C $src describe --tags --match 'v[0-9]*.[0-9]*.[0-9]*' --exact-match 2>$null
        if ($LASTEXITCODE -eq 0) { & $verifyVersion -Exe $builtExe -Tag $exactTag.Trim() }
    }

    # package.ps1 of the built commit when it has one (older PR branches do not)
    $package = Join-Path $src 'scripts\package.ps1'
    if (-not (Test-Path -LiteralPath $package)) { $package = Join-Path $PSScriptRoot 'package.ps1' }
    if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force -ErrorAction Stop }
    & $package -Exe $builtExe -Out $out -Source $src
    @(
        if ($reportedVersion) { $reportedVersion }
        "${what}: $((git -C $src log -1 --format='%h %s (%ci)').Trim())"
        "built on $(Get-Date -Format 'yyyy-MM-dd HH:mm')"
    ) | Set-Content -LiteralPath (Join-Path $out 'version.txt') -Encoding UTF8 -ErrorAction Stop
} finally {
    if ($Pr -and (Test-Path -LiteralPath (Join-Path $src '.git'))) {
        git -C $src checkout --detach --force --quiet origin/main
        if ($LASTEXITCODE -eq 0) { git -C $src clean -fd --quiet }
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "$src could not be put back on main (git, code $LASTEXITCODE): build main once before using the launcher, which would run this PR's copy of the script."
        }
    }
}

Write-Host ""
Write-Host "Ready in $([math]::Floor($sw.Elapsed.TotalMinutes)) min $($sw.Elapsed.Seconds) s: $(Join-Path $out $exeName)" -ForegroundColor Green
Write-Host "Double-click $bat to rebuild ($(Split-Path $bat -Leaf) 42: PR 42)."
