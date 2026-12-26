# Aurora Tools: what the development environment needs, what is missing or
# out of date, and how to fix it (dot-sourced by aurora-tools.ps1).

$RepoUrl = 'https://github.com/Aurora-Viewer/Aurora-Viewer'

# The reference viewers' sources, read-only copies in the project folder
# (AGENTS.md section 2). Ref 'default': the release tag of the Second Life
# viewer's Default release, the one Linden Lab ships to every user and whose
# protocol the grid expects. Linden Lab marks every release of
# secondlife/viewer a prerelease on GitHub, so GitHub's "latest" is not it:
# the Default version is read from releasenotes.secondlife.com and its
# release found by the build number in its downloads. 'newest': the tag of
# the newest published release, prereleases included (Alchemy currently
# publishes only project prereleases: what it released, never its
# unreleased work); 'head': the latest commit of the default branch.
$ReferenceSources = @(
    @{ Id = 'slviewer'; Name = 'Second Life viewer sources'; Folder = 'secondlife-viewer'; Repo = 'secondlife/viewer'; Ref = 'default' }
    @{ Id = 'firestorm'; Name = 'Firestorm sources'; Folder = 'phoenix-firestorm'; Repo = 'FirestormViewer/phoenix-firestorm'; Ref = 'head' }
    @{ Id = 'alchemy'; Name = 'Alchemy sources'; Folder = 'alchemy-viewer'; Repo = 'AlchemyViewer/Alchemy'; Ref = 'newest' }
)

# The command-line tools the agents search with (AGENTS.md section 5,
# "Tools"): winget package, program that must answer, name shown. Optional:
# nothing else depends on them, and the agents work without them.
$SearchTools = @(
    @{ Id = 'BurntSushi.ripgrep.MSVC'; Exe = 'rg'; Name = 'ripgrep (rg)' }
    @{ Id = 'sharkdp.fd'; Exe = 'fd'; Name = 'fd' }
    @{ Id = 'jqlang.jq'; Exe = 'jq'; Name = 'jq' }
    @{ Id = 'ast-grep.ast-grep'; Exe = 'ast-grep'; Name = 'ast-grep' }
)

function Get-Paths([string]$Root) {
    [pscustomobject]@{
        Root = $Root
        Repo = Join-Path $Root 'aurora-viewer'
        Work = Join-Path $Root 'work'
        Release = Join-Path $Root 'RELEASE'
    }
}

# One row of the table. State: ok, todo (missing), stale (out of date),
# info (nothing to fix), always (done on every repair).
function New-Check([string]$Id, [string]$Item, [string]$Found, [string]$State, [string]$Action) {
    [pscustomobject]@{ Id = $Id; Item = $Item; Found = $Found; State = $State; Action = $Action }
}

# scripts/common.ps1 next to these tools, or the repository's when the tools
# run alone from %TEMP% (first installation); $null before the clone
function Get-CommonScript($P) {
    foreach ($c in (Join-Path (Split-Path $PSScriptRoot -Parent) 'common.ps1'), (Join-Path $P.Repo 'scripts\common.ps1')) {
        if (Test-Path $c) { return $c }
    }
}

# Folder of a reference viewer's sources, in the project folder.
function Get-ReferencePath($P, $Src) { Join-Path $P.Root $Src.Folder }

# What a reference source follows: 'HEAD', or the tag of a release; $null
# when it cannot be found, with the reason in $script:ReferenceMisses. The
# release list is newest first. The REST API without a login allows 60 calls
# an hour per address: gh (logged in) is asked when it refuses. A tag found is
# kept for the run (the state table and the repair both need it); a failure
# is asked again.
$script:ReferenceTargets = @{}
$script:ReferenceMisses = @{}

# A GitHub API path, without a login first, then through gh; $null when
# neither answers.
function Invoke-GitHubApi([string]$Path) {
    try { return Invoke-RestMethod "https://api.github.com/$Path" -TimeoutSec 20 } catch { }
    if (Get-Command gh -ErrorAction SilentlyContinue) {
        $json = gh api $Path 2>$null
        if ($LASTEXITCODE -eq 0 -and $json) { return ($json | Out-String | ConvertFrom-Json) }
    }
    $null
}

# The build number of the Second Life viewer's Default release, from the
# list of current viewer releases on releasenotes.secondlife.com
# ("26.5.0.42122621216 - Default"); $null when the page does not answer or
# no longer reads that way.
function Get-SecondLifeDefaultBuild {
    try {
        $page = (Invoke-WebRequest 'https://releasenotes.secondlife.com/viewer.html' -UseBasicParsing -TimeoutSec 20).Content
    } catch { return $null }
    if ($page -match '>\d+\.\d+\.\d+\.(\d+)</a>\s*-\s*Default<') { return $Matches[1] }
    $null
}

function Get-ReferenceTarget($Src) {
    if ($Src.Ref -eq 'head') { return 'HEAD' }
    if ($script:ReferenceTargets.ContainsKey($Src.Repo)) { return $script:ReferenceTargets[$Src.Repo] }
    $tag = $null
    $script:ReferenceMisses[$Src.Repo] = 'GitHub did not answer'
    if ($Src.Ref -eq 'default') {
        $build = Get-SecondLifeDefaultBuild
        if (-not $build) {
            $script:ReferenceMisses[$Src.Repo] = 'the Second Life release notes did not give the Default release'
        } else {
            # Its installers carry the build number (Second_Life_26_5_0_<build>_…).
            # Linden Lab publishes several builds a week, so a Default release
            # can sit months back: pages of 30 (each about 2 MB, the release
            # notes included), at most 12 (about a year).
            for ($page = 1; $page -le 12 -and -not $tag; $page++) {
                $list = @(Invoke-GitHubApi "repos/$($Src.Repo)/releases?per_page=30&page=$page") | ForEach-Object { $_ }
                if (-not $list) { break }
                $tag = $list | Where-Object { -not $_.draft -and @($_.assets | Where-Object { $_.name -match "[_-]$build[_-]" }).Count } |
                    Select-Object -First 1 -ExpandProperty tag_name
                if (-not $tag) { $script:ReferenceMisses[$Src.Repo] = "no release of $($Src.Repo) has the Default build $build" }
                if ($list.Count -lt 30) { break }
            }
        }
    } else {
        $tag = @(Invoke-GitHubApi "repos/$($Src.Repo)/releases?per_page=1") | ForEach-Object { $_ } |
            Select-Object -First 1 -ExpandProperty tag_name
    }
    if ($tag) {
        $tag = "$tag".Trim()
        $script:ReferenceTargets[$Src.Repo] = $tag
    }
    $tag
}

# Commit the remote has for HEAD or for a tag; an annotated tag is listed
# twice, its peeled line (^{}, the commit) last.
function Get-ReferenceRemoteCommit([string]$Dir, [string]$Target) {
    $ref = if ($Target -eq 'HEAD') { 'HEAD' } else { "refs/tags/$Target" }
    $lines = @(git -C $Dir ls-remote origin $ref "$ref^{}" 2>$null)
    if ($lines.Count) { ($lines[-1] -split '\s+')[0] }
}

# Release tag a copy is at, for the state table: the tag of HEAD the
# repair fetched (it deletes the others).
function Get-ReferenceTag([string]$Dir) {
    $tag = @(git -C $Dir tag --points-at HEAD 2>$null) | Select-Object -First 1
    if ($tag) { "$tag".Trim() } else { 'not at a release' }
}

# Why a folder is not ours to reset, or $null: another remote (a person's own
# checkout or fork) or local changes are left as they are.
function Get-ReferenceForeign([string]$Dir, $Src) {
    $url = "$(git -C $Dir remote get-url origin 2>$null)".Trim() -replace '\.git$', '' -replace '/$', ''
    if ($url -ne "https://github.com/$($Src.Repo)") { return "its remote is $url, not $($Src.Repo)" }
    if (git -C $Dir status --porcelain 2>$null) { return 'it has local changes' }
}

# Clones or updates one reference copy, read-only and never edited: it is
# reset to its target as is. A reference tree is not needed to build, so a
# failure is reported and the repair goes on.
function Update-ReferenceSource($P, $Src) {
    $dir = Get-ReferencePath $P $Src
    $cloned = Test-Path (Join-Path $dir '.git')
    if ($cloned) {
        $foreign = Get-ReferenceForeign $dir $Src
        if ($foreign) { Write-Color "  $($dir): $foreign; left as is." warn; return }
    }
    $target = Get-ReferenceTarget $Src
    if (-not $target) { Write-Color "  Release of $($Src.Repo) unknown ($($script:ReferenceMisses[$Src.Repo])): left as is." warn; return }
    $at = if ($target -ne 'HEAD') { " ($target)" } else { '' }
    if ($cloned) {
        if ($target -eq 'HEAD') { git -C $dir fetch --depth 1 --quiet origin HEAD }
        # forced: a tag upstream moved replaces ours
        else { git -C $dir fetch --depth 1 --quiet origin "+refs/tags/$($target):refs/tags/$target" }
        if ($LASTEXITCODE -eq 0) { git -C $dir reset --hard --quiet FETCH_HEAD }
        if ($LASTEXITCODE -ne 0) { Write-Color '  Not updated: left as is.' warn; return }
        # the earlier releases' tags would keep their commits
        @(git -C $dir tag 2>$null) | Where-Object { $_ -and $_ -ne $target } | ForEach-Object { git -C $dir tag -d $_ *> $null }
        Write-Color "  $($dir): up to date$at." success
    } else {
        # one commit only; long paths: some files of these trees go past 260 characters
        $clone = @('clone', '--depth', '1', '-c', 'core.longpaths=true', '-c', 'advice.detachedHead=false')
        if ($target -ne 'HEAD') { $clone += @('--branch', $target) }
        git @clone "https://github.com/$($Src.Repo)" $dir
        if ($LASTEXITCODE -ne 0) { Write-Color "  Cloning the $($Src.Name) failed: run the repair again later." warn }
    }
}

# The program of a search tool: in PATH, or just installed by winget (its
# folder then reaches the PATH of the windows opened afterwards only).
function Find-SearchTool($Tool) {
    # Debian and Ubuntu name fd's program fdfind (package fd-find)
    $names = if ($IsLinux -and $Tool.Exe -eq 'fd') { 'fd', 'fdfind' } else { $Tool.Exe }
    $cmd = Get-Command $names -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }
    if (-not $env:LOCALAPPDATA) { return }
    Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\$($Tool.Id)_*" -Recurse -Filter "$($Tool.Exe).exe" -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
}

# What Linux package manager this machine has, among those docs/LINUX.md covers.
function Get-LinuxPackageManager {
    foreach ($m in 'pacman', 'apt') { if (Get-Command $m -CommandType Application -ErrorAction SilentlyContinue) { return $m } }
}

# Linux: the build tools of docs/LINUX.md ("Building from source") not on PATH.
function Get-MissingBuildTools {
    @('cc', 'cmake', 'clang', 'pkg-config' | Where-Object { -not (Get-Command $_ -CommandType Application -ErrorAction SilentlyContinue) })
}

# Linux: what the tools use from the desktop and Windows always has (open a
# folder or a link, notify, copy). On a machine without a display, nothing.
function Get-MissingDesktopTools {
    if (-not ($env:WAYLAND_DISPLAY -or $env:DISPLAY)) { return @() }
    $has = { param($c) [bool](Get-Command $c -CommandType Application -ErrorAction SilentlyContinue) }
    @(
        if (-not (& $has 'xdg-open')) { 'xdg-open' }
        if (-not (& $has 'notify-send')) { 'notify-send' }
        if ($env:WAYLAND_DISPLAY) { if (-not (& $has 'wl-copy')) { 'wl-copy' } }
        elseif (-not ((& $has 'xclip') -or (& $has 'xsel'))) { 'xclip' }
    )
}

# The packages of a tool on Linux, named by its winget id (see Install-Tool);
# the build packages are those of docs/LINUX.md. $null: the package manager has
# no such package, or there is no package manager the tools know.
function Get-LinuxPackages([string]$Id) {
    $packages = @{
        pacman = @{
            'Git.Git' = 'git'; 'GitHub.cli' = 'github-cli'; 'Rustlang.Rustup' = 'rustup'; 'Mozilla.sccache' = 'sccache'
            'xdg-open' = 'xdg-utils'; 'notify-send' = 'libnotify'; 'wl-copy' = 'wl-clipboard'; 'xclip' = 'xclip'
            'BuildTools' = 'base-devel', 'cmake', 'clang', 'pkgconf', 'alsa-lib', 'libxkbcommon', 'wayland', 'libx11', 'libxcursor', 'libxrandr', 'libxi', 'vulkan-icd-loader'
            'BurntSushi.ripgrep.MSVC' = 'ripgrep'; 'sharkdp.fd' = 'fd'; 'jqlang.jq' = 'jq'; 'ast-grep.ast-grep' = 'ast-grep'
        }
        apt = @{
            'Git.Git' = 'git'; 'GitHub.cli' = 'gh'; 'Mozilla.sccache' = 'sccache'
            'xdg-open' = 'xdg-utils'; 'notify-send' = 'libnotify-bin'; 'wl-copy' = 'wl-clipboard'; 'xclip' = 'xclip'
            'BuildTools' = 'build-essential', 'cmake', 'clang', 'pkg-config', 'libasound2-dev', 'libudev-dev', 'libxkbcommon-dev', 'libwayland-dev'
            # fd-find installs fdfind (Find-SearchTool accepts it); no ast-grep package
            'BurntSushi.ripgrep.MSVC' = 'ripgrep'; 'sharkdp.fd' = 'fd-find'; 'jqlang.jq' = 'jq'
        }
    }
    $manager = Get-LinuxPackageManager
    if (-not $manager) { return }
    if ($Id -eq 'DesktopTools') { Get-MissingDesktopTools | ForEach-Object { $packages[$manager][$_] } }
    else { $packages[$manager][$Id] }
}

# macOS: Homebrew's program, in PATH or where its installer puts it (Apple
# silicon, then Intel), which a terminal opened before the installation
# does not have in its PATH yet.
function Find-Brew {
    $cmd = Get-Command brew -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }
    foreach ($b in '/opt/homebrew/bin/brew', '/usr/local/bin/brew') { if (Test-Path -LiteralPath $b) { return $b } }
}

# macOS: Homebrew's folders at the front of this session's PATH, as its
# installer asks a shell's profile to do (brew shellenv).
function Add-BrewPath {
    $brew = Find-Brew
    if (-not $brew) { return }
    $bin = Split-Path $brew -Parent
    $sbin = Join-Path (Split-Path $bin -Parent) 'sbin'
    if (($env:PATH -split ':') -notcontains $bin) { $env:PATH = "${bin}:${sbin}:$env:PATH" }
}

# macOS: the Homebrew formula of a tool, named by its winget id (see
# Install-Tool); $null when Homebrew has none the tools use (Rust comes from
# rustup.rs, as docs/MACOS.md says).
function Get-BrewPackage([string]$Id) {
    @{
        'Git.Git' = 'git'; 'GitHub.cli' = 'gh'; 'Mozilla.sccache' = 'sccache'
        'BurntSushi.ripgrep.MSVC' = 'ripgrep'; 'sharkdp.fd' = 'fd'; 'jqlang.jq' = 'jq'; 'ast-grep.ast-grep' = 'ast-grep'
    }[$Id]
}

# macOS: whether Apple's command line tools (the compiler and linker Rust
# needs, and Git) are installed.
function Test-XcodeTools {
    $dir = xcode-select -p 2>$null
    $LASTEXITCODE -eq 0 -and $dir -and (Test-Path -LiteralPath "$dir".Trim())
}

# Asks Apple for the installer of the command line tools, and stops the
# repair either way: the installer is a window of its own, which this script
# cannot wait for. Refused, xcode-select says why itself (the tools are
# installed, and the folder it names is not there): its words are passed on,
# where "the installer is open" sent the user round again.
function Request-XcodeTools {
    $said = (xcode-select --install 2>&1 | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "Apple's installer of the command line tools did not open ($said). Check the folder 'xcode-select -p' names, then run the repair again."
    }
    throw "Apple's installer of the command line tools is open: finish it, then run the repair again."
}

# rustup from rustup.rs, for the user's account (Linux without a package, and
# macOS). Its installer is downloaded to a file first: piped into sh, a
# download that fails is an empty script that succeeds, and the repair then
# asks for a new window instead of naming the download.
function Install-Rustup([string]$What) {
    $installer = Join-Path ([IO.Path]::GetTempPath()) "rustup-init-$([guid]::NewGuid().ToString('N')).sh"
    try {
        curl --proto '=https' --tlsv1.2 -sSf -o $installer https://sh.rustup.rs
        if ($LASTEXITCODE -ne 0) { throw "downloading the installer of $What (curl code $LASTEXITCODE)." }
        sh $installer -y
        if ($LASTEXITCODE -ne 0) { throw "installing $What (code $LASTEXITCODE)." }
    } finally { Remove-Item -LiteralPath $installer -Force -ErrorAction SilentlyContinue }
}

# macOS side of Install-Tool: Homebrew's packages, rustup from rustup.rs.
# Homebrew itself is never installed from here: its installer is the head of
# its repository, not a fixed version, and asks for the password; the user
# runs it from brew.sh, as for Apple's command line tools.
function Install-MacTool([string]$Id, [string]$What) {
    if ($Id -eq 'Rustlang.Rustup') {
        Write-Color "  Installing $What…" muted
        Install-Rustup $What
        return
    }
    $package = Get-BrewPackage $Id
    if (-not $package) { throw "$What has no Homebrew package the tools know: install it by hand." }
    if (-not (Find-Brew)) {
        throw "$What comes from Homebrew, which is not installed: install it with the command of https://brew.sh (it asks for your password), then run the repair again."
    }
    Add-BrewPath
    Write-Color "  Installing $What (Homebrew)…" muted
    & (Find-Brew) install $package
    if ($LASTEXITCODE -ne 0) { throw "installing $What (code $LASTEXITCODE)." }
}

# The "What I do" column for a missing tool.
function Get-InstallText([string]$Id, [string]$What, [string]$Windows) {
    if ($OnWindows) { return $Windows }
    if ($IsMacOS) {
        if ($Id -eq 'Rustlang.Rustup') { return 'installed with rustup.rs (for your account)' }
        if (Find-Brew) { return 'installed with Homebrew' }
        return 'installed with Homebrew, once you install it (brew.sh)'
    }
    if ($Id -eq 'Rustlang.Rustup' -and -not (Get-LinuxPackages $Id)) { return 'installed with rustup.rs (for your account)' }
    $manager = Get-LinuxPackageManager
    if ($manager) { "installed with $manager (sudo)" } else { "$What to install by hand" }
}

# Linux side of Install-Tool: the machine's package manager, through sudo where
# Windows shows its permission window. rustup is per user without a package.
function Install-LinuxTool([string]$Id, [string]$What) {
    $packages = @(Get-LinuxPackages $Id)
    if ($Id -eq 'Rustlang.Rustup' -and -not $packages) {
        Write-Color "  Installing $What…" muted
        Install-Rustup $What
    } elseif (-not $packages) {
        $manager = Get-LinuxPackageManager
        if ($manager) { throw "$What has no $manager package the tools know: install it by hand." }
        throw "$What is missing, and this machine has neither pacman nor apt: install it by hand."
    } else {
        Write-Color "  Installing $What (sudo may ask for your password)…" muted
        switch (Get-LinuxPackageManager) {
            'pacman' { sudo pacman -S --needed --noconfirm @packages }
            'apt' {
                sudo apt-get update
                if ($LASTEXITCODE -eq 0) { sudo apt-get install -y @packages }
            }
        }
    }
    if ($LASTEXITCODE -ne 0) { throw "installing $What (code $LASTEXITCODE)." }
}

function Get-MsvcName {
    if (-not $OnWindows) { return }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path $vswhere) {
        & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property displayName | Select-Object -First 1
    }
}

# Everything the environment needs. -Offline skips the network checks (are
# main or the reference viewers' sources behind?), which take a few seconds.
function Get-Checks($P, [switch]$Offline) {
    $rows = New-Object System.Collections.ArrayList
    $add = { param($r) [void]$rows.Add($r) }

    $git = if (Get-Command git -ErrorAction SilentlyContinue) { (git --version) -replace '^git version\s+', '' -replace '\.windows.*$', '' }
    & $add (New-Check git 'Git' $git $(if ($git) { 'ok' } else { 'todo' }) $(if ($git) { 'nothing to do' } else { Get-InstallText 'Git.Git' 'Git' 'installed with winget, for the whole machine' }))
    $gh = if (Get-Command gh -ErrorAction SilentlyContinue) { (gh --version | Select-Object -First 1) -replace '^gh version\s+(\S+).*$', '$1' }
    & $add (New-Check gh 'GitHub CLI' $gh $(if ($gh) { 'ok' } else { 'todo' }) $(if ($gh) { 'nothing to do' } else { Get-InstallText 'GitHub.cli' 'GitHub CLI' 'installed with winget, for the whole machine' }))
    if ($IsLinux) {
        $missing = Get-MissingBuildTools
        if ($missing) { & $add (New-Check build 'Build tools' "without $($missing -join ', ')" stale (Get-InstallText 'BuildTools' 'the build tools' '')) }
        else { & $add (New-Check build 'Build tools' 'cc, cmake, clang, pkg-config' ok 'nothing to do') }
        $missing = Get-MissingDesktopTools
        if ($missing) { & $add (New-Check desktop 'Desktop tools' "without $($missing -join ', ')" stale (Get-InstallText 'DesktopTools' 'the desktop tools' '')) }
        else { & $add (New-Check desktop 'Desktop tools' 'links, notifications, clipboard' ok 'nothing to do') }
    } elseif ($IsMacOS) {
        $xcode = Test-XcodeTools
        & $add (New-Check xcode 'Xcode command line tools' $(if ($xcode) { 'installed' }) $(if ($xcode) { 'ok' } else { 'todo' }) $(if ($xcode) { 'nothing to do' } else { "Apple's installer window opened (xcode-select --install)" }))
        $brew = Find-Brew
        $brewVersion = if ($brew) { "$(& $brew --version 2>$null | Select-Object -First 1)".Trim() }
        & $add (New-Check brew 'Homebrew' $brewVersion $(if ($brew) { 'ok' } else { 'info' }) $(if ($brew) { 'nothing to do' } else { 'to install yourself (brew.sh) when a tool needs it' }))
    } else {
        $msvc = Get-MsvcName
        & $add (New-Check msvc 'Visual Studio C++ tools' $msvc $(if ($msvc) { 'ok' } else { 'todo' }) $(if ($msvc) { 'nothing to do' } else { 'installed with winget (several GB)' }))
    }

    $rustup = if (Get-Command rustup -ErrorAction SilentlyContinue) { (rustup --version 2>$null) -replace '^rustup\s+(\S+).*$', 'rustup $1' }
    # the Rust version the repository names (rust-toolchain.toml)
    $pinned = $null
    $toolchainFile = Join-Path $P.Repo 'rust-toolchain.toml'
    if ((Test-Path -LiteralPath $toolchainFile) -and ((Get-Content -LiteralPath $toolchainFile -Raw) -match '(?m)^channel\s*=\s*"(\d+\.\d+(?:\.\d+)?)"')) { $pinned = $Matches[1] }
    if (-not $rustup) {
        & $add (New-Check rust 'Rust' $null todo (Get-InstallText 'Rustlang.Rustup' 'rustup' 'installed with winget (rustup, for your account)'))
    } elseif ($pinned -and -not ((rustup toolchain list 2>$null) -match "^$([regex]::Escape($pinned))-")) {
        # rustup would install it at the first build; the repair does it now
        & $add (New-Check rust 'Rust' "$rustup, Rust $pinned missing" stale "Rust $pinned installed (rust-toolchain.toml)")
    } else {
        & $add (New-Check rust 'Rust' $rustup ok 'nothing to do')
    }

    $hasRepo = Test-Path (Join-Path $P.Repo '.git')
    if (-not $hasRepo) {
        & $add (New-Check repo 'aurora-viewer repository' $null todo 'cloned from GitHub')
    } else {
        $branch = (git -C $P.Repo rev-parse --abbrev-ref HEAD).Trim()
        $behind = 0
        if (-not $Offline) {
            git -C $P.Repo fetch origin --quiet 2>$null
            $behind = [int](git -C $P.Repo rev-list --count 'HEAD..origin/main' 2>$null)
        }
        $dirty = [bool](git -C $P.Repo status --porcelain --untracked-files=no)
        if ($branch -ne 'main' -or $dirty) {
            & $add (New-Check repo 'aurora-viewer repository' "on $branch$(if ($dirty) { ', local changes' })" info 'left as is (your changes)')
        } elseif ($behind -gt 0) {
            & $add (New-Check repo 'aurora-viewer repository' "main, $behind commit(s) behind" stale 'updated (git pull)')
        } else {
            & $add (New-Check repo 'aurora-viewer repository' 'main, up to date' ok 'nothing to do')
        }
    }

    foreach ($src in $ReferenceSources) {
        $dir = Get-ReferencePath $P $src
        $what = switch ($src.Ref) { 'default' { 'Default release only' } 'newest' { 'newest release only' } default { 'latest commit only' } }
        if (-not (Test-Path (Join-Path $dir '.git'))) {
            & $add (New-Check $src.Id $src.Name $null todo "cloned ($what)")
            continue
        }
        $date = (git -C $dir log -1 --format=%cs 2>$null)
        $found = if ($src.Ref -ne 'head') { "$(Get-ReferenceTag $dir), from $date" } else { "from $date" }
        $foreign = Get-ReferenceForeign $dir $src
        if ($foreign) { & $add (New-Check $src.Id $src.Name $foreign info 'left as is (not a reference copy)'); continue }
        if ($Offline) { & $add (New-Check $src.Id $src.Name $found ok 'nothing to do'); continue }
        $target = Get-ReferenceTarget $src
        $remote = if ($target) { Get-ReferenceRemoteCommit $dir $target }
        if (-not $remote) {
            $why = if ($target) { 'GitHub did not answer' } else { $script:ReferenceMisses[$src.Repo] }
            & $add (New-Check $src.Id $src.Name "$found, not checked ($why)" info 'updated once it can be found')
        }
        elseif ($remote -ne (git -C $dir rev-parse HEAD).Trim()) { & $add (New-Check $src.Id $src.Name "$found, not at $(if ($target -eq 'HEAD') { 'the latest commit' } else { $target })" stale 'updated') }
        else { & $add (New-Check $src.Id $src.Name $found ok 'nothing to do') }
    }

    $work = Test-Path $P.Work
    & $add (New-Check work "work$DirSep folder (tasks)" $(if ($work) { 'present' }) $(if ($work) { 'ok' } else { 'todo' }) $(if ($work) { 'nothing to do' } else { 'created' }))
    & $add (New-Check crates 'Rust toolchain and crates' $null always 'installed or updated (cargo fetch)')

    # shared compiler cache of the worktrees (scripts/common.ps1)
    $common = Get-CommonScript $P
    if ($common) {
        . $common
        $sccache = Find-Sccache
        $wired = Test-Path (Join-Path $P.Root '.cargo\config.toml')
        if (-not $sccache) {
            & $add (New-Check sccache 'Compiler cache (sccache)' $null todo (Get-InstallText 'Mozilla.sccache' 'sccache' 'installed with winget (for your account), shared by the tasks'))
        } elseif (-not $wired) {
            & $add (New-Check sccache 'Compiler cache (sccache)' 'installed, not used by Cargo' stale 'set up for the repository and the tasks')
        } else {
            $version = (& $sccache --version 2>$null) -replace '^sccache\s+', ''
            & $add (New-Check sccache 'Compiler cache (sccache)' $version ok 'nothing to do')
        }
    }

    # search tools of the agents: one row, the missing ones named
    $all = @($SearchTools | ForEach-Object { $_.Exe }) -join ', '
    $missing = @($SearchTools | Where-Object { -not (Find-SearchTool $_) } | ForEach-Object { $_.Exe })
    if (-not $missing) {
        & $add (New-Check search 'Search tools of the agents' $all ok 'nothing to do')
    } elseif ($missing.Count -eq $SearchTools.Count) {
        & $add (New-Check search 'Search tools of the agents' $null todo "$(Get-InstallText 'SearchTools' 'the search tools' 'installed with winget (for your account)'): $all")
    } else {
        & $add (New-Check search 'Search tools of the agents' "missing: $($missing -join ', ')" stale (Get-InstallText 'SearchTools' 'the search tools' 'installed with winget (for your account)'))
    }

    $login = $null
    if ($gh) {
        gh auth status *> $null
        if ($LASTEXITCODE -eq 0) { $login = "logged in: $(gh api user --jq .login 2>$null)" }
    }
    & $add (New-Check github 'GitHub login' $login $(if ($login) { 'ok' } else { 'todo' }) $(if ($login) { 'nothing to do' } else { 'gh auth login, in the browser' }))
    $email = if ($git) { if ($hasRepo) { git -C $P.Repo config user.email } else { git config --global user.email } }
    & $add (New-Check identity 'Git identity' $email $(if ($email) { 'ok' } else { 'todo' }) $(if ($email) { 'nothing to do' } else { 'your GitHub username + noreply address' }))

    # the --release viewer of RELEASE/ (menu "Release viewer"): information only
    $version = Join-Path $P.Release 'Aurora-Viewer\version.txt'
    if ($hasRepo -and (Test-Path $version)) {
        # the line after the reported version: "main: <short sha> <subject> (<date>)",
        # or "PR #42: …" (files written before the switch to English: "main : …")
        $built = if (((Get-Content $version -Encoding UTF8) -join "`n") -match '(?m)^(?:main|PR #\d+) ?: ([0-9a-f]{7,}) ') { $Matches[1] }
        $main = (git -C $P.Repo rev-parse --short origin/main 2>$null)
        $same = $built -and $main -and ($main.StartsWith($built) -or $built.StartsWith($main))
        & $add (New-Check release "Release viewer (RELEASE$DirSep)" $(if ($same) { 'up to date with main' } else { "commit $built, main is ahead" }) info $(if ($same) { 'nothing to do' } else { 'menu "Release viewer" to rebuild it' }))
    }
    , $rows.ToArray()
}

function Get-Problems($Checks) { @($Checks | Where-Object { $_.State -in 'todo', 'stale' }) }

# --- Repair -------------------------------------------------------------------

# Tools installed by winget land in PATH for new sessions only: reload it here.
function Update-SessionPath {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
        [Environment]::GetEnvironmentVariable('Path', 'User')
}

function Install-Tool([string]$Id, [string]$What, [string[]]$Extra = @()) {
    if ($IsLinux) { Install-LinuxTool $Id $What; return }
    if ($IsMacOS) { Install-MacTool $Id $What; return }
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        throw "$What is missing, and winget (the Windows package manager) is not available: install it by hand."
    }
    Write-Color "  Installing $What (a Windows permission window may open)…" muted
    winget install --id $Id --exact --source winget --accept-package-agreements --accept-source-agreements @Extra
    if ($LASTEXITCODE -ne 0) { throw "installing $What (code $LASTEXITCODE)." }
    Update-SessionPath
}

# ripgrep, fd, jq and ast-grep, for the searches of the agents. Optional: one
# that does not install is reported and stops nothing (the agents then keep
# their own search tools, and the hook of .claude/hooks leaves grep alone).
function Install-SearchTools {
    foreach ($t in $SearchTools) {
        if (Find-SearchTool $t) { continue }
        try { Install-Tool $t.Id $t.Name } catch { Write-Color "  $($t.Name) not installed ($($_.Exception.Message)): the agents work without it." warn }
    }
    $found = @($SearchTools | Where-Object { Find-SearchTool $_ } | ForEach-Object { $_.Exe })
    if ($found) { Write-Color "  In place: $($found -join ', '). An agent or a terminal opened before finds them once reopened." success }
}

# Installs what is missing and updates what is behind; throws on failure.
# Everything already there is kept: running it again is safe.
function Invoke-Repair($P) {
    Write-Title 'Tools'
    # Apple's command line tools first: Git comes with them, and Rust links
    # with their linker. Their installer is a window of its own, which this
    # script cannot wait for.
    if ($IsMacOS) {
        Add-BrewPath
        if (-not (Test-XcodeTools)) { Request-XcodeTools }
    }
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) { Install-Tool 'Git.Git' 'Git' @('--scope', 'machine') }
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { Install-Tool 'GitHub.cli' 'GitHub CLI' @('--scope', 'machine') }
    # Rust on Windows links with the Visual Studio C++ tools (MSVC and the
    # Windows SDK): install them before Rust.
    if ($IsLinux) {
        if (Get-MissingBuildTools) { Install-Tool 'BuildTools' 'the build tools' }
        if (Get-MissingDesktopTools) { Install-Tool 'DesktopTools' 'the desktop tools' }
    } elseif ($OnWindows -and -not (Get-MsvcName)) {
        Install-Tool 'Microsoft.VisualStudio.BuildTools' 'the Visual Studio C++ tools' @(
            '--override', '--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
    }
    # rustup is per user by design: it updates itself and the toolchains
    # without admin rights (%USERPROFILE%\.cargo and .rustup).
    if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
        Install-Tool 'Rustlang.Rustup' 'Rust (rustup)'
        if ($OnWindows) { $env:Path += ";$env:USERPROFILE\.cargo\bin" } else { $env:PATH += ":$HOME/.cargo/bin" }
        if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
            throw 'rustup not found after its installation: open a new window and run it again.'
        }
    }
    Write-Color "  Git, GitHub CLI, $(if ($IsLinux) { 'build tools' } elseif ($IsMacOS) { 'Xcode tools' } else { 'C++ tools' }) and Rust: OK." success

    Write-Title 'Aurora Viewer repository'
    New-Item -ItemType Directory -Force -Path $P.Root -ErrorAction Stop | Out-Null
    if (Test-Path (Join-Path $P.Repo '.git')) {
        $branch = (git -C $P.Repo rev-parse --abbrev-ref HEAD).Trim()
        if ($branch -eq 'main' -and -not (git -C $P.Repo status --porcelain --untracked-files=no)) {
            git -C $P.Repo pull --ff-only --quiet
            if ($LASTEXITCODE -ne 0) { Write-Color '  main not updated (git pull failed): left as is.' warn }
            else { Write-Color "  $($P.Repo): up to date." success }
        } else {
            Write-Color "  On '$branch' or with local changes: left as is." warn
        }
    } else {
        git clone $RepoUrl $P.Repo
        if ($LASTEXITCODE -ne 0) { throw 'cloning the repository.' }
    }
    New-Item -ItemType Directory -Force -Path $P.Work | Out-Null

    foreach ($src in $ReferenceSources) {
        Write-Title "$($src.Name) (reference for the agents)"
        Update-ReferenceSource $P $src
    }

    Write-Title 'Rust toolchain and crates'
    . (Get-CommonScript $P)
    # rust-toolchain.toml: the project's Rust version, with rustfmt and clippy.
    # One install at a time for the PC: an agent's build may be installing it
    # at this very moment (Install-RustVersion, scripts/common.ps1)
    Install-RustVersion $P.Repo
    Push-Location $P.Repo
    try {
        rustup show active-toolchain
        if ($LASTEXITCODE -ne 0) { rustup show }
        cargo fetch --locked
        if ($LASTEXITCODE -ne 0) { throw 'downloading the crates (cargo fetch).' }
    } finally {
        Pop-Location
    }

    Write-Title 'Compiler cache (sccache)'
    # the tasks take the dependencies already built by another one from it
    if (-not (Find-Sccache)) {
        try { Install-Tool 'Mozilla.sccache' 'sccache' } catch { Write-Color "  Not installed ($($_.Exception.Message)): the builds work without it." warn }
    } elseif ($IsMacOS) {
        # silent like winget's, and only when Homebrew installed it
        $brew = Find-Brew
        if ($brew) {
            & $brew list --formula sccache *> $null
            if ($LASTEXITCODE -eq 0) { & $brew upgrade sccache *> $null }
        }
    } elseif ($IsLinux) {
        # silent like winget's: only when sudo needs no password right now
        switch (Get-LinuxPackageManager) {
            'pacman' { sudo -n pacman -S --needed --noconfirm sccache *> $null }
            'apt' { sudo -n apt-get install -y --only-upgrade sccache *> $null }
        }
    } elseif (Get-Command winget -ErrorAction SilentlyContinue) {
        # nothing to do when it is up to date; refused while a build uses it
        winget upgrade --id Mozilla.sccache --exact --source winget --accept-package-agreements --accept-source-agreements *> $null
        Update-SessionPath
    }
    Sync-BuildCache $P.Root
    if (Find-Sccache) { Write-Color "  Shared by the tasks: $(Join-Path $P.Root '.sccache')." success }

    Write-Title 'Search tools of the agents (rg, fd, jq, ast-grep)'
    Install-SearchTools

    Write-Title 'GitHub'
    gh auth status *> $null
    if ($LASTEXITCODE -ne 0) {
        Write-Color '  GitHub login (for the PRs of the agents): follow the instructions.' ink
        gh auth login --web --git-protocol https
    }
    gh auth status *> $null
    if ($LASTEXITCODE -eq 0) {
        # commits need an identity: GitHub's "noreply" address keeps the e-mail private
        if (-not (git -C $P.Repo config user.email)) {
            $user = gh api user | ConvertFrom-Json
            git -C $P.Repo config user.name $user.login
            git -C $P.Repo config user.email "$($user.id)+$($user.login)@users.noreply.github.com"
        }
        Write-Color "  Git identity: $(git -C $P.Repo config user.name) <$(git -C $P.Repo config user.email)>" success
    } else {
        Write-Color '  Not logged in to GitHub: run the repair again later (needed for the PRs).' warn
    }
}
