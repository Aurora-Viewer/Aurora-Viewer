# Shared helpers for the scripts (dot-sourced: . "$PSScriptRoot\common.ps1").

# Native tools (cargo, git, gh) write progress to stderr: Windows PowerShell 5.1
# turns it into errors when the output is redirected. They are judged on their
# exit code instead (Invoke-Checked / $LASTEXITCODE); cmdlets that must not
# fail silently use -ErrorAction Stop.
$ErrorActionPreference = 'Continue'

# Main repository (also when called from a worktree) and its parent folder,
# which holds work\ and the reference viewers' sources. Found from the scripts' own
# folder, so a script works whatever the current folder (double-click…).
function Get-AuroraPaths {
    $common = (git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $common) { throw "Not in an Aurora Viewer git repository." }
    $main = Split-Path $common -Parent
    $root = Split-Path $main -Parent
    [pscustomobject]@{ Main = $main; Root = $root; Work = (Join-Path $root 'work') }
}

# Task name -> folder / branch name: lowercase letters, digits and dashes.
function Get-TaskSlug([string]$Name) {
    $slug = ($Name.ToLowerInvariant() -replace '[^a-z0-9]+', '-').Trim('-')
    if (-not $slug) { throw "Invalid task name: '$Name'." }
    $slug
}

# A build or a viewer is running from $Dir: compiler command lines name
# their output folder, the viewer runs from its own exe.
function Test-InUse([string]$Dir) {
    $sep = [IO.Path]::DirectorySeparatorChar
    $full = [IO.Path]::GetFullPath($Dir).TrimEnd($sep) + $sep
    if ($IsLinux) {
        # no CIM here. A cargo that has not started rustc yet names no folder
        # on its command line, but it runs from one.
        return [bool](Get-Process cargo, rustc, clippy-driver, aurora-viewer -ErrorAction SilentlyContinue | Where-Object {
            $cwd = (Get-Item -LiteralPath "/proc/$($_.Id)/cwd" -Force -ErrorAction SilentlyContinue).LinkTarget
            ($_.Path -and $_.Path.StartsWith($full)) -or ($_.CommandLine -and $_.CommandLine.Contains($full)) -or
            ($cwd -and "$($cwd.TrimEnd($sep))$sep".StartsWith($full))
        })
    }
    if ($IsMacOS) {
        # no /proc and no command line from Get-Process: ps and lsof give them.
        # lsof names the real folder (/private/var for /var): both are tried.
        $real = "$(realpath -- $Dir 2>$null)".TrimEnd($sep)
        $names = @($full) + @(if ($real) { "$real$sep" })
        return [bool](Get-Process cargo, rustc, clippy-driver, aurora-viewer -ErrorAction SilentlyContinue | Where-Object {
            $line = "$(ps -o args= -p $_.Id 2>$null)"
            $cwd = "$(lsof -a -d cwd -p $_.Id -Fn 2>$null | Where-Object { $_ -like 'n*' } | Select-Object -First 1)" -replace '^n', ''
            $proc = $_
            [bool]($names | Where-Object {
                ($proc.Path -and $proc.Path.StartsWith($_)) -or $line.Contains($_) -or
                ($cwd -and "$($cwd.TrimEnd($sep))$sep".StartsWith($_))
            })
        })
    }
    $procs = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue -Filter (
        "Name='cargo.exe' OR Name='rustc.exe' OR Name='clippy-driver.exe' OR Name='aurora-viewer.exe'")
    [bool]($procs | Where-Object {
        ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($full, [StringComparison]::OrdinalIgnoreCase)) -or
        ($_.CommandLine -and $_.CommandLine.IndexOf($full, [StringComparison]::OrdinalIgnoreCase) -ge 0)
    })
}

# The incremental\ folders of a Cargo target directory (one per profile:
# debug, ci, debugging…), when it holds the CACHEDIR.TAG Cargo creates. They
# are three quarters of a task's target\ and only speed up its next small
# rebuild; the compiled dependencies are in deps\ next to them.
function Get-IncrementalDirs([string]$Target) {
    if (-not (Test-Path -LiteralPath (Join-Path $Target 'CACHEDIR.TAG'))) { return }
    Get-ChildItem -LiteralPath $Target -Directory -Force -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'incremental' } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Container }
}

# The file new-task.ps1 leaves in a target\ before it frees its incremental
# caches: its date is the last build, which the trim would otherwise erase.
$LastBuildMarker = 'aurora-last-build'

# When Cargo last built into the target directory $Target, or $null when
# nothing tells. Cargo 1.100 keeps no deps\ folder any more (its artefacts
# are in build\<crate>\<hash>\): incremental\ was the only date left, and
# once new-task.ps1 freed it the next run took the task for infinitely idle
# and deleted its whole target\. So the date is the newest of, per profile
# folder (debug, ci, release…): deps\ and .fingerprint\ (older Cargo),
# incremental\, build\ and its per-crate folders, the files Cargo puts in the
# profile folder itself (exe, .d, .pdb); and the marker above.
function Get-LastBuildTime([string]$Target) {
    if (-not (Test-Path -LiteralPath $Target -PathType Container)) { return }
    $dates = @(Get-Item -LiteralPath (Join-Path $Target $LastBuildMarker) -Force -ErrorAction SilentlyContinue |
            ForEach-Object { $_.LastWriteTime })
    foreach ($prof in Get-ChildItem -LiteralPath $Target -Directory -Force -ErrorAction SilentlyContinue) {
        foreach ($c in Get-ChildItem -LiteralPath $prof.FullName -Force -ErrorAction SilentlyContinue) {
            if (-not $c.PSIsContainer) { $dates += $c.LastWriteTime; continue }
            if ($c.Name -in 'deps', '.fingerprint', 'incremental') { $dates += $c.LastWriteTime }
            if ($c.Name -eq 'build') {
                $dates += $c.LastWriteTime
                $dates += @(Get-ChildItem -LiteralPath $c.FullName -Directory -Force -ErrorAction SilentlyContinue |
                        ForEach-Object { $_.LastWriteTime })
            }
        }
    }
    if ($dates) { ($dates | Sort-Object -Descending)[0] }
}

# Writes the marker of Get-LastBuildTime: $When, the last build of $Target.
function Set-LastBuildMarker([string]$Target, [datetime]$When) {
    $marker = Join-Path $Target $LastBuildMarker
    [IO.File]::WriteAllText($marker, "Last Cargo build into this folder, kept by scripts/new-task.ps1.`n")
    [IO.File]::SetLastWriteTime($marker, $When)
}

# --- Shared Cargo configuration: build gate and compiler cache -----------------
# <root>\.cargo\config.toml covers the main repository and every task of
# work\, whatever the command (check, demo, tests). The scripts write it with
# what they find:
#
# - the build gate (crates/aurora-build-gate): Cargo runs every compiler
#   through it, and a heavy crate waits there for a build slot. A cargo
#   command typed by hand cannot go around it, unlike the slot of check.ps1
#   (below). It is built here with rustc alone and kept in <root>\.cargo\.
# - sccache, when it is installed (the Aurora tools install it): every
#   worktree builds the same dependencies, and their compiled crates are kept
#   in one folder next to the repository (<root>\.sccache), where a new
#   worktree takes them. The gate hands the compiler over to it.
#
# With neither, the file is deleted: Cargo builds as before.

# The marker names the generation of the gate. A script of an older worktree
# does not know a newer file as its own and leaves it alone, instead of
# writing its own gate back at each of its runs: the file names the gate
# built by the last script that wrote it. A change to the gate that every
# worktree of the PC must get takes the next number here and moves the
# marker it replaces to the older ones. 1 came with the gate; 2 runs the
# compiler alone when sccache cannot be started (a command line just under
# Windows' limit).
$BuildCacheMarker = '# Written by the Aurora Viewer scripts (Sync-BuildCache, build gate 2).'
# Files of older scripts: this one's to replace.
$BuildCacheOlderMarkers = @(
    '# Written by the Aurora Viewer scripts (Sync-BuildCache).',
    '# Written by the Aurora Viewer scripts (Sync-BuildCache, build gate).'
)

function Find-Sccache {
    $cmd = Get-Command sccache -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }
    # installed by winget after this window was opened: not in its PATH yet
    Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\Mozilla.sccache_*\*\sccache.exe" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
}

# The build gate of this checkout: <root>\.cargo\aurora-build-gate-<hash>,
# built at its first use. The name follows the source: a changed gate is a
# new file, and a build started with the old one keeps it. Returns nothing
# when it cannot be built (no rustc, compile error): the builds then run
# without a gate.
function Get-BuildGate([string]$Root) {
    $repo = Split-Path $PSScriptRoot -Parent
    $source = Join-Path $repo 'crates/aurora-build-gate/src/main.rs'
    if (-not (Test-Path -LiteralPath $source)) { return }
    $rustc = Get-Command rustc -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $rustc) { return }
    # line endings aside: git may check the file out with CRLF
    $text = [IO.File]::ReadAllText($source) -replace "`r`n", "`n"
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $hash = -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text))[0..5] | ForEach-Object { $_.ToString('x2') })
    } finally {
        $sha.Dispose()
    }
    # $IsWindows is unset on Windows PowerShell 5.1; that edition is Windows.
    $ext = ''
    if (($PSVersionTable.PSEdition -eq 'Desktop') -or $IsWindows) { $ext = '.exe' }
    $dir = Join-Path $Root '.cargo'
    $gate = Join-Path $dir "aurora-build-gate-$hash$ext"
    if (-not (Test-Path -LiteralPath $gate)) {
        # built apart: on Windows rustc leaves a .pdb next to the exe
        $build = Join-Path ([IO.Path]::GetTempPath()) "aurora-build-gate-$PID"
        New-Item -ItemType Directory -Force -Path $build, $dir | Out-Null
        try {
            $built = Join-Path $build "gate$ext"
            # from the repository: rustup takes the toolchain of rust-toolchain.toml
            Push-Location -LiteralPath $repo
            try {
                & $rustc.Source --edition 2024 -C opt-level=2 -C debuginfo=0 -o $built $source
            } finally {
                Pop-Location
            }
            if ($LASTEXITCODE -ne 0) {
                Write-Host "Build gate not built (rustc, code $LASTEXITCODE): the builds run without it." -ForegroundColor Yellow
                # not the result of the calling script
                $global:LASTEXITCODE = 0
                return
            }
            # another script may have built it in the meantime: keep that one
            Move-Item -LiteralPath $built -Destination $gate -ErrorAction SilentlyContinue
        } finally {
            Remove-Item -LiteralPath $build -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (-not (Test-Path -LiteralPath $gate)) { return }
    }
    # A gate's date says when a script last chose it. One that none has
    # chosen for a week is no longer the gate of a running build: delete it.
    $now = Get-Date
    $item = Get-Item -LiteralPath $gate
    if ($item.LastWriteTime -lt $now.AddDays(-1)) { try { $item.LastWriteTime = $now } catch { } }
    Get-ChildItem -LiteralPath $dir -File -Filter 'aurora-build-gate-*' -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -ne $item.FullName -and $_.LastWriteTime -lt $now.AddDays(-7) } |
        Remove-Item -Force -ErrorAction SilentlyContinue
    $gate
}

# Writes or deletes <root>\.cargo\config.toml to match the build gate and the
# installed sccache. A file there that these scripts did not write is left
# alone. Size of the cache: AURORA_BUILD_CACHE_SIZE (sccache format, 10G by
# default).
function Sync-BuildCache([string]$Root) {
    if (-not $Root) { $Root = (Get-AuroraPaths).Root }
    $file = Join-Path $Root '.cargo\config.toml'
    if ((Test-Path -LiteralPath $file) -and
        -not (Select-String -LiteralPath $file -Pattern (@($BuildCacheMarker) + $BuildCacheOlderMarkers) -SimpleMatch -Quiet)) { return }
    $sccache = Find-Sccache
    $gate = Get-BuildGate $Root
    if (-not $sccache -and -not $gate) {
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue }
        return
    }
    $wrapper = $sccache
    if ($gate) { $wrapper = $gate }
    # TOML literal strings ('…'): the backslashes of the paths stay as they are
    $lines = @(
        $BuildCacheMarker,
        '# Deleted by them when neither the build gate nor sccache is there; see scripts/common.ps1.',
        '[build]',
        "rustc-wrapper = '$wrapper'"
    )
    if ($sccache) {
        $size = if ($env:AURORA_BUILD_CACHE_SIZE) { $env:AURORA_BUILD_CACHE_SIZE } else { '10G' }
        $lines += '', '[env]'
        if ($gate) { $lines += '# the build gate hands the compiler over to sccache', "AURORA_GATE_NEXT = '$sccache'" }
        $lines += @(
            "SCCACHE_DIR = '$(Join-Path $Root '.sccache')'",
            "SCCACHE_CACHE_SIZE = '$size'",
            '# cache server unreachable: compile without it',
            "SCCACHE_IGNORE_SERVER_IO_ERROR = '1'"
        )
    }
    $text = ($lines + '') -join "`n"
    if ((Test-Path -LiteralPath $file) -and ([IO.File]::ReadAllText($file) -eq $text)) { return }
    New-Item -ItemType Directory -Force -Path (Split-Path $file) | Out-Null
    [IO.File]::WriteAllText($file, $text, (New-Object Text.UTF8Encoding $false))
}

# --- The Rust version of rust-toolchain.toml ------------------------------------
# rustup installs the named version by itself at the first Cargo command. Two
# installs of one version at the same moment break each other: they share
# rustup's download folder, and the one that fails takes back what it wrote
# (on a Mac of the CI, the other's whole toolchain: rustc was gone under a
# build that had just started). Several agents share a PC, so the scripts
# install it first, one at a time. The lock is a named mutex: the OS frees
# it if the script dies.

# The version <Repo>\rust-toolchain.toml names, or $null: a channel such as
# "stable" is not a version.
function Get-RustVersion([string]$Repo) {
    $file = Join-Path $Repo 'rust-toolchain.toml'
    if (-not (Test-Path -LiteralPath $file)) { return $null }
    if ((Get-Content -LiteralPath $file -Raw) -match '(?m)^channel\s*=\s*"(\d+\.\d+(?:\.\d+)?)"') { return $Matches[1] }
    $null
}

# rustup has this version installed.
function Test-RustVersion([string]$Version) {
    [bool](@(rustup toolchain list 2>$null) -match "^$([regex]::Escape($Version))-")
}

# Installs the version <Repo> names when rustup lacks it. Nothing to do
# without rustup or without a named version: Cargo then says what is missing.
function Install-RustVersion([string]$Repo) {
    $version = Get-RustVersion $Repo
    if (-not $version -or -not (Get-Command rustup -ErrorAction SilentlyContinue)) { return }
    if (Test-RustVersion $version) { return }
    $lock = New-Object Threading.Mutex($false, 'Local\AuroraViewerRustInstall')
    $held = $false
    try {
        try {
            $held = $lock.WaitOne()
        } catch {
            # the holder died during its install: the lock is now ours
            $e = $_.Exception
            while ($e -and -not ($e -is [Threading.AbandonedMutexException])) { $e = $e.InnerException }
            if (-not $e) { throw }
            $held = $true
        }
        # another script may have installed it while this one waited
        if (-not (Test-RustVersion $version)) {
            Write-Host "Installing Rust $version (rust-toolchain.toml)…" -ForegroundColor Cyan
            Push-Location -LiteralPath $Repo
            try {
                # no version argument: rustup takes the file's, with its components
                rustup toolchain install --profile minimal --no-self-update
            } finally {
                Pop-Location
            }
        }
    } finally {
        if ($held) { $lock.ReleaseMutex() }
        $lock.Dispose()
    }
}

# --- One heavy build at a time --------------------------------------------------
# Several agents running check.ps1 at once each take every core, and all of
# them end up slower than one after the other. A heavy build takes one of
# AURORA_BUILD_SLOTS slots (2 by default) and waits for a free one. A slot is
# a named mutex: the OS frees it if the script dies.
#
# These slots hold a whole run of check.ps1 (clippy, then the tests). The
# build gate (above) has slots of its own for each compile of the viewer
# crate, whatever the command that started it.
#
# Windows waits on every slot at once. PowerShell 7 on Linux and macOS cannot:
# WaitAny of several named mutexes throws PlatformNotSupportedException.
# Each slot is waited on its own there (WaitOne), with the same names.

function Enter-BuildSlot {
    $count = 2
    if ($env:AURORA_BUILD_SLOTS -match '^\d+$' -and [int]$env:AURORA_BUILD_SLOTS -ge 1) { $count = [int]$env:AURORA_BUILD_SLOTS }
    $slots = [Threading.Mutex[]](1..$count | ForEach-Object { New-Object Threading.Mutex($false, "Local\AuroraViewerBuildSlot$_") })
    # $IsWindows is unset on Windows PowerShell 5.1; that edition is Windows.
    $waitAny = ($PSVersionTable.PSEdition -eq 'Desktop') -or $IsWindows
    $waited = [Diagnostics.Stopwatch]::StartNew()
    $taken = -1
    $timeout = 0
    while ($taken -lt 0) {
        try {
            if ($waitAny) {
                # short waits: Ctrl+C still stops the script between two
                $i = [Threading.WaitHandle]::WaitAny($slots, $timeout)
                if ($i -ne [Threading.WaitHandle]::WaitTimeout) { $taken = $i }
            } else {
                $slice = 0
                if ($timeout -gt 0) { $slice = [Math]::Max(1, [int][Math]::Floor($timeout / $slots.Count)) }
                for ($i = 0; $i -lt $slots.Count; $i++) {
                    try {
                        if ($slots[$i].WaitOne($slice)) { $taken = $i; break }
                    } catch {
                        # this slot's holder died: it is now ours
                        $e = $_.Exception
                        while ($e -and -not ($e -is [Threading.AbandonedMutexException])) { $e = $e.InnerException }
                        if (-not $e) { throw }
                        $taken = $i
                        break
                    }
                }
            }
        } catch {
            # a slot whose holder died during WaitAny: it is now ours
            $e = $_.Exception
            while ($e -and -not ($e -is [Threading.AbandonedMutexException])) { $e = $e.InnerException }
            if (-not $e) { throw }
            $taken = $e.MutexIndex
        }
        if ($taken -lt 0 -and $timeout -eq 0) {
            Write-Host "Waiting for a build slot: $count heavy build(s) already running on this PC (AURORA_BUILD_SLOTS)…" -ForegroundColor Yellow
            $timeout = 1000
        }
    }
    if ($waited.Elapsed.TotalSeconds -ge 1) { Write-Host ("Build slot free after {0:N0} s." -f $waited.Elapsed.TotalSeconds) -ForegroundColor DarkGray }
    for ($k = 0; $k -lt $slots.Count; $k++) { if ($k -ne $taken) { $slots[$k].Dispose() } }
    $slots[$taken]
}

function Exit-BuildSlot([Threading.Mutex]$Slot) {
    if ($Slot) { $Slot.ReleaseMutex(); $Slot.Dispose() }
}

# Run a native command and stop on failure.
function Invoke-Checked([string]$What, [scriptblock]$Command) {
    # A command that is not installed sets no exit code: the last command's
    # stood for it (0 after a git command), or, inside a caller's try, its
    # error ended that block alone and the script went on. Both stop here.
    $global:LASTEXITCODE = $null
    try {
        & $Command
    } catch [System.Management.Automation.CommandNotFoundException] {
        throw "Failed: $What ($($_.Exception.Message))"
    }
    if ($LASTEXITCODE -ne 0) { throw "Failed: $What (code $LASTEXITCODE)." }
}

# owner/name of a GitHub remote URL (https or ssh), nothing for another host.
function Get-GitHubSlug([string]$Url) {
    if ($Url -and $Url.Trim() -match 'github\.com[:/](?<owner>[^/]+)/(?<name>[^/]+?)(\.git)?/?$') {
        "$($Matches.owner)/$($Matches.name)"
    }
}

# owner/name of the main repository on GitHub, the one that holds the PRs,
# issues, project board and merge queue, or nothing. In a clone whose origin
# is a personal fork, it is another remote: the one `gh repo set-default`
# chose, else the one named upstream (as `gh repo fork --clone` names it);
# otherwise origin. A remote that is not on GitHub is skipped. gh marks its
# choice on a remote's gh-resolved: "base" when the chosen repository is that
# remote, its owner/name when it is none of them (a fork clone with only
# origin, where gh writes it on origin).
function Get-MainRepo([string]$Dir) {
    $remotes = @(git -C $Dir remote 2>$null)
    $chosen = @()
    foreach ($r in $remotes) {
        $resolved = "$(git -C $Dir config "remote.$r.gh-resolved" 2>$null)".Trim()
        if ($resolved -match '^[\w.-]+/[\w.-]+$') { return $resolved }
        if ($resolved -eq 'base') { $chosen += $r }
    }
    foreach ($r in $chosen + @('upstream', 'origin')) {
        if ($remotes -notcontains $r) { continue }
        $slug = Get-GitHubSlug (git -C $Dir remote get-url $r 2>$null)
        if ($slug) { return $slug }
    }
}

# Why PR $Number may not be built on this PC (build-release.ps1 -Pr), or
# nothing when it may. Building a PR runs its code here (its build scripts,
# procedural macros, packaging script), so only the PR of a branch of the
# main repository, which only those with write access push to, or of the own
# fork of its author when they are the repository's owner, a member of its
# organisation or a collaborator. An outside contributor's fork is pushed to
# from outside the team: their PR is read on GitHub, where its CI runs once a
# maintainer approves it, never built here. $Info: the PR's head repository and its
# owner, its author and author_association, as GitHub's API gives them
# (repos/<main>/pulls/<n>); names are compared without case, like GitHub's,
# the association exactly. A field that is missing refuses the PR.
function Get-PrBuildRefusal([int]$Number, $Info, [string]$MainRepo) {
    $repo = [string]$Info.repo
    if (-not $repo) { return "PR #${Number}: its branch is gone (fork deleted), nothing to build." }
    if ($MainRepo -and $repo -ieq $MainRepo) { return }
    $owner = [string]$Info.owner
    $team = 'OWNER', 'MEMBER', 'COLLABORATOR'
    if ($owner -and $owner -ieq [string]$Info.author -and $team -ccontains [string]$Info.association) { return }
    "PR #${Number}: its branch is on $repo, neither $MainRepo nor the own fork of a team member, so someone outside the team may have pushed to it. Building it would run its code on this PC: read it on GitHub instead."
}

# GitHub owners whose copy of the repository may hold the head of a task
# branch's PR, surest first: the remotes the branch's settings push it to
# (branch push remote, remote.pushDefault, a tracked branch of the same
# name); else the remotes holding a ref of that name, left by a push or by
# a fetch (a contributor's fork added for a review may hold a branch of the
# same name: Get-BranchPr also checks the commits); else every GitHub
# remote's owner. A task branch tracks origin/main from new-task.ps1, which
# says nothing of where it was pushed.
function Get-BranchHeadOwners([string]$Dir, [string]$Branch) {
    $owners = @{}
    foreach ($r in @(git -C $Dir remote 2>$null)) {
        $slug = Get-GitHubSlug (git -C $Dir remote get-url --push $r 2>$null)
        if ($slug) { $owners[$r] = $slug.Split('/')[0] }
    }
    $configured = @()
    $configured += git -C $Dir config "branch.$Branch.pushRemote" 2>$null
    $configured += git -C $Dir config remote.pushDefault 2>$null
    if ((git -C $Dir config "branch.$Branch.merge" 2>$null) -eq "refs/heads/$Branch") {
        $configured += git -C $Dir config "branch.$Branch.remote" 2>$null
    }
    $withRef = @()
    foreach ($r in @($owners.Keys)) {
        git -C $Dir show-ref --verify --quiet "refs/remotes/$r/$Branch" 2>$null
        if ($LASTEXITCODE -eq 0) { $withRef += $r }
    }
    foreach ($remotes in @(, $configured) + @(, $withRef)) {
        $known = @($remotes | Where-Object { $_ -and $owners.ContainsKey($_) } | ForEach-Object { $owners[$_] } | Select-Object -Unique)
        if ($known) { return $known }
    }
    @($owners.Values | Select-Object -Unique)
}

# The newest of $Prs (gh pr list JSON, newest first) whose head is in the
# repository of one of $Owners: another contributor's PR from a branch of
# the same name (main, fix/...) is not ours. With $Tip, a commit of the
# repository in $Dir, only a PR whose head holds it (Test-CommitIn).
# The commit check is called here, not handed over as a script block: one
# made with GetNewClosure() only finds the functions of the global scope,
# not those a called script dot-sourced, so end-task.ps1 got "Test-CommitIn
# is not recognized" and no PR, merged or not.
function Select-BranchPr($Prs, [string[]]$Owners, [string]$Dir, [string]$Tip) {
    foreach ($pr in $Prs) {
        if (-not $pr.headRepositoryOwner -or $Owners -notcontains $pr.headRepositoryOwner.login) { continue }
        if ($Tip -and -not (Test-CommitIn $Dir $Tip $pr.headRefOid)) { continue }
        return $pr
    }
}

# $Commit is $Head or one of its ancestors. False for a commit missing
# here (a head pushed from elsewhere, not fetched): nothing is assumed.
# A missing object is caught by `cat-file -e` first, which writes nothing:
# merge-base would print "fatal: Not a valid commit name" on stderr, and a
# caller under $ErrorActionPreference = 'Stop' (check.ps1's steps) turns that
# into a terminating error in Windows PowerShell 5.1, `2>$null` or not. The
# local 'Continue' covers whatever else git may print. No `<oid>^{commit}`:
# when git is a .bat (depot_tools), cmd eats the `^`.
function Test-CommitIn([string]$Dir, [string]$Commit, [string]$Head) {
    if (-not $Commit -or -not $Head) { return $false }
    $ErrorActionPreference = 'Continue'
    foreach ($oid in $Commit, $Head) {
        git -C $Dir cat-file -e $oid 2>$null
        if ($LASTEXITCODE -ne 0) { return $false }
    }
    git -C $Dir merge-base --is-ancestor $Commit $Head 2>$null
    $LASTEXITCODE -eq 0
}

# Number and state of the PR of a task branch, into the main repository
# (Get-MainRepo), or nothing. The head may be on a fork (branches pushed to a
# personal fork, PRs opened cross-repo): a bare `gh pr view <branch>` only
# looks in the repository gh picks for the folder and, with a fork remote
# and no `gh repo set-default`, finds nothing.
# -AllCommits, before deleting anything: only a PR whose head holds every
# commit of the local branch. A same-named branch of someone else does not,
# nor does a PR merged before commits made since.
function Get-BranchPr([string]$Dir, [string]$Branch, [switch]$AllCommits) {
    if (-not $Branch) { return }
    $Branch = $Branch.Trim()
    $repo = Get-MainRepo $Dir
    if (-not $repo) { return }
    $json = gh pr list --repo $repo --head $Branch --state all --limit 30 --json number,state,headRepositoryOwner,headRefOid 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $json) { return }
    # assigned before use: Windows PowerShell 5.1 hands a JSON array to the
    # pipeline as one object
    $prs = ($json -join "`n") | ConvertFrom-Json
    if (-not $prs) { return }
    $tip = $null
    if ($AllCommits) {
        $tip = git -C $Dir rev-parse --verify --quiet "refs/heads/$Branch" 2>$null
        if (-not $tip) { return }
    }
    Select-BranchPr $prs (Get-BranchHeadOwners $Dir $Branch) $Dir $tip
}
