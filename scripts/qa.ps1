<#
.SYNOPSIS
    The QA routine: draws the same offline scenes with two versions of the
    viewer, checks each one, and writes a report with their pictures side by
    side (HUMANS.md, "The QA routine"). No login, no grid.
.DESCRIPTION
    `beta` compares the newest beta with the last stable version. Both are
    downloaded from the repository's releases, checked against their .sha256,
    and kept in the folder QA next to the repository: the installed viewer is
    not touched. The run stops if a viewer that starts is not the version
    asked for.

    Every scene starts with fresh settings of its own: your settings and your
    AURORA_* variables change nothing, and stay as they are.

    The rules (scenes, checks, report) are in scripts/tools/qa.ps1.
    Ends with 0 when no scene failed, 1 when one did, 2 when it could not run.
.EXAMPLE
    ./scripts/qa.ps1 beta -Plan
    Says what it would download and run, and does nothing else.
.EXAMPLE
    ./scripts/qa.ps1 beta
.EXAMPLE
    ./scripts/qa.ps1 beta -Scenes sea,fog
.EXAMPLE
    ./scripts/qa.ps1 beta -New target/debug/aurora-viewer -Old v0.9.15
    A viewer built here against a published version.
#>
param(
    # what to test: `beta` is the only round there is for now
    [Parameter(Position = 0)][ValidateSet('beta')][string]$Round = 'beta',
    # the new and the old version: a release's tag, or the path of a viewer.
    # -Old none: the new one alone
    [string]$New,
    [string]$Old,
    # only these scenes (names separated by commas); all of them by default
    [string[]]$Scenes,
    # say what would be downloaded and run, then stop
    [switch]$Plan,
    # where the versions and the results go (default: QA, next to the repository)
    [string]$Folder,
    # a folder of versions downloaded before, instead of downloading them:
    # <folder>/<tag>/ with the release's file and its .sha256
    [string]$Packages,
    # seconds a scene may take before it counts as stuck
    [ValidateRange(1, 7200)][int]$Limit = 300,
    # a program that starts the viewer: it gets the viewer's path, then its
    # arguments (a desktop's window rule, a debugger...)
    [string]$Launcher
)
. "$PSScriptRoot/common.ps1"
. "$PSScriptRoot/tools/nightly.ps1"
. "$PSScriptRoot/tools/qa.ps1"

# Always the official repository, whatever the clone's remotes are.
$QaRepo = 'Aurora-Viewer/Aurora-Viewer'
$system = Get-QaSystem
$utf8 = New-Object Text.UTF8Encoding $false
$homeFolder = [Environment]::GetFolderPath('UserProfile')
$user = [Environment]::UserName

function Write-Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }

# Sets an environment variable, or takes it away when $Value is null. Not with
# [Environment]::SetEnvironmentVariable($name, $null): PowerShell hands it an
# empty text, and since .NET 9 that leaves an empty variable behind, which is
# enough to turn a scene of the viewer on.
function Set-Env([string]$Name, $Value) {
    if ($null -eq $Value) { Remove-Item -LiteralPath "Env:$Name" -ErrorAction SilentlyContinue } else { [Environment]::SetEnvironmentVariable($Name, $Value) }
}
function Hide-Mine([string]$Text) { Hide-QaPersonal $Text $homeFolder $user }

# --- Which versions ---

# GitHub's answer. The releases are public: no account is needed.
function Get-GitHubJson([string]$Path) {
    try {
        Invoke-RestMethod -Uri "https://api.github.com/repos/$QaRepo/$Path" -Headers @{ Accept = 'application/vnd.github+json' } -TimeoutSec 60 -ErrorAction Stop
    } catch {
        throw "GitHub did not give the list of versions. Check the internet connection and try again in a few minutes. ($($_.Exception.Message))"
    }
}

# What $Asked stands for: a viewer on this computer, or a published version.
# $Default is the release taken when nothing is asked.
function Resolve-Side([string]$Asked, $Default) {
    if (-not $Asked) { return [pscustomobject]@{ Release = $Default; Exe = $null } }
    if (Test-Path -LiteralPath $Asked -PathType Leaf) { return [pscustomobject]@{ Release = $null; Exe = (Resolve-Path -LiteralPath $Asked).ProviderPath } }
    $tag = if ($Asked -match '^\d') { "v$Asked" } else { $Asked }
    if (-not (ConvertTo-ReleaseVersion $tag)) { throw "'$Asked' is neither a viewer on this computer nor a version such as v0.9.15." }
    $name = Get-QaPackageName $tag $system
    if ($Packages -and (Test-Path -LiteralPath (Join-Path $Packages "$tag/$name"))) {
        $size = (Get-Item -LiteralPath (Join-Path $Packages "$tag/$name")).Length
        return [pscustomobject]@{ Release = [pscustomobject]@{ Tag = $tag; Version = (ConvertTo-ReleaseVersion $tag); Package = $name; Size = $size; Ready = $true }; Exe = $null }
    }
    $release = ConvertTo-QaRelease (Get-GitHubJson "releases/tags/$tag") $system
    if (-not $release -or -not $release.Ready) { throw "Version $tag has no download for this system." }
    [pscustomobject]@{ Release = $release; Exe = $null }
}

function Format-Size([long]$Bytes) { '{0:0} MB' -f ($Bytes / 1e6) }

# --- Getting a version ---

# The viewer inside an unpacked version. On a Mac it stays in its app.
function Find-Viewer([string]$Dir) {
    $name = if ($system -eq 'windows') { 'aurora-viewer.exe' } else { 'aurora-viewer' }
    Get-ChildItem -LiteralPath $Dir -Recurse -File -Filter $name -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
}

function Expand-Package([string]$Package, [string]$Dir) {
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    if ($system -eq 'windows') { Expand-Archive -LiteralPath $Package -DestinationPath $Dir -ErrorAction Stop; return }
    if ($system -eq 'linux') { Invoke-Checked 'unpacking the download' { tar -xzf $Package -C $Dir }; return }
    $mount = Join-Path ([IO.Path]::GetTempPath()) "aurora-qa-$PID"
    try {
        Invoke-Checked 'opening the download' { hdiutil attach -nobrowse -readonly -quiet -mountpoint $mount $Package }
        Invoke-Checked 'copying the app' { ditto "$mount/Aurora Viewer.app" "$Dir/Aurora Viewer.app" }
    } finally { hdiutil detach -quiet $mount 2>$null | Out-Null }
}

# The folder this run downloads into, made when it is first asked for. It is this
# run's alone: another one can be downloading at the same time. A file next to it
# stays open while the run lives, and goes with it even when the run is killed.
function Get-Staging {
    if ($script:staging) { return $script:staging.Dir }
    New-Item -ItemType Directory -Force -Path $versions -ErrorAction Stop | Out-Null
    # what a killed run left; one whose file cannot be opened still runs
    foreach ($dir in @(Get-ChildItem -LiteralPath $versions -Directory -Filter 'part-*' -ErrorAction SilentlyContinue)) {
        try { $held = Open-Alone "$($dir.FullName).lock" } catch { continue }
        Remove-Item -LiteralPath $dir.FullName -Recurse -Force -ErrorAction SilentlyContinue
        $held.Dispose()
    }
    $dir = Join-Path $versions "part-$([Guid]::NewGuid().ToString('N').Substring(0, 12))"
    $script:staging = [pscustomobject]@{ Dir = $dir; Held = (Open-Alone "$dir.lock") }
    New-Item -ItemType Directory -Path $dir -ErrorAction Stop | Out-Null
    $dir
}
function Open-Alone([string]$Path) { New-Object IO.FileStream $Path, 'OpenOrCreate', 'ReadWrite', 'None', 1, ([IO.FileOptions]::DeleteOnClose) }
function Remove-Staging {
    if (-not $script:staging) { return }
    Remove-Item -LiteralPath $script:staging.Dir -Recurse -Force -ErrorAction SilentlyContinue
    $script:staging.Held.Dispose()
    $script:staging = $null
}

# The folder of a published version, downloaded unless it is there already. A
# folder has its final name only once it is whole and its hash was right.
function Get-Version($Release) {
    $dir = Join-Path $versions $Release.Tag
    if (Test-Path -LiteralPath $dir) { return $dir }
    $part = Join-Path (Get-Staging) $Release.Tag
    New-Item -ItemType Directory -Path $part -ErrorAction Stop | Out-Null
    $base = "https://github.com/$QaRepo/releases/download/$($Release.Tag)/$($Release.Package)"
    $package = Join-Path $part $Release.Package
    $here = if ($Packages) { Join-Path $Packages "$($Release.Tag)/$($Release.Package)" }
    $have = $here -and (Test-Path -LiteralPath $here)
    if ($have) { Write-Say "Unpacking $($Release.Tag)..." Cyan } else { Write-Say "Downloading $($Release.Tag) ($(Format-Size $Release.Size))..." Cyan }
    # Windows PowerShell 5.1 downloads many times slower while it draws its bar
    $ProgressPreference = 'SilentlyContinue'
    try {
        if ($have) { Copy-Item -LiteralPath $here, "$here.sha256" -Destination $part -ErrorAction Stop }
        else {
            Invoke-WebRequest -Uri "$base.sha256" -OutFile "$package.sha256" -UseBasicParsing -ErrorAction Stop
            Invoke-WebRequest -Uri $base -OutFile $package -UseBasicParsing -ErrorAction Stop
        }
    } catch {
        if ($have) { throw "The files of $($Release.Tag) in $Packages could not be read. ($($_.Exception.Message))" }
        throw "The download of $($Release.Tag) did not work. Check the internet connection and start again. ($($_.Exception.Message))"
    }
    $expected = Get-QaSum ([IO.File]::ReadAllText("$package.sha256")) $Release.Package
    $got = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    if (-not $expected -or $got -ne $expected) {
        throw "The download of $($Release.Tag) is not the file that was published, so it was deleted. Start again; if it happens twice, tell the team."
    }
    $unpacked = Join-Path $part 'viewer'
    Expand-Package $package $unpacked
    if (-not (Find-Viewer $unpacked)) { throw "There is no viewer in the download of $($Release.Tag). Tell the team." }
    # (not Move-Item: it moves into a folder that is there already) Another run
    # may have been first: its version was checked like this one
    try { [IO.Directory]::Move($unpacked, $dir) } catch { if (-not (Test-Path -LiteralPath $dir)) { throw } }
    $dir
}

# Each beta takes about 400 MB and there are two a day: those of earlier runs
# go. Only folders named after a beta, in the folder this script fills.
function Remove-OldBeta([string[]]$Keep) {
    foreach ($dir in @(Get-ChildItem -LiteralPath $versions -Directory -ErrorAction SilentlyContinue)) {
        $version = ConvertTo-ReleaseVersion $dir.Name
        if ($version -and (Test-BetaVersion $version) -and $Keep -notcontains $dir.Name) { Remove-Item -LiteralPath $dir.FullName -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

# --- A viewer with a place of its own ---

# The version an exe prints; it opens no window for that.
function Get-ExeVersion([string]$Exe) {
    try { $text = & $Exe --version 2>$null | Out-String } catch { return }
    if ($LASTEXITCODE -eq 0) { Get-QaPrintedVersion $text }
}

# Which of $Names are written in the viewer's file: a variable the viewer
# reads is there as plain text. Read a piece at a time (the file has hundreds
# of MB), each with the end of the one before.
function Find-Name([string]$Exe, [string[]]$Names) {
    $left = New-Object Collections.Generic.List[string] (, $Names)
    $latin = [Text.Encoding]::GetEncoding(28591)
    $buffer = New-Object byte[] (8MB); $end = ''
    $stream = [IO.File]::OpenRead($Exe)
    try {
        while ($left.Count -and ($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
            $text = $end + $latin.GetString($buffer, 0, $read)
            foreach ($name in @($left)) { if ($text.IndexOf($name, [StringComparison]::Ordinal) -ge 0) { [void]$left.Remove($name); $name } }
            $end = $text.Substring([Math]::Max(0, $text.Length - 100))
        }
    } finally { $stream.Dispose() }
}

# Puts the viewer in $Dir/install, where the variable AURORA_UPDATE_TEST_ROOT
# gives it settings, a cache and logs of its own under $Dir, and turns off the
# login and the password store (docs/TESTING.md, "Isolated real installation").
# It takes a marker that names an update feed on this computer: none runs, and
# the demo never looks for updates. A viewer that is not where the variable
# says refuses to start, so a run cannot fall back on the user's settings.
#
# On a Mac the viewer is taken out of its app for that. If macOS refuses to
# run it there, the run stops: the app itself would use the demo's lasting
# settings.
function New-Place([string]$Side, [string]$Exe, [string]$Expected) {
    $dir = Join-Path $work $Side
    $own = Join-Path $dir 'aurora-update-test.json'
    # -Folder can name a folder that has a "work" of its own
    if ((Test-Path -LiteralPath $dir) -and -not (Test-Path -LiteralPath $own)) { throw "The folder $dir is not one of this routine: it stays as it is, and nothing was tested. Choose another -Folder." }
    # all but the marker: should a file not go, the folder is still known as ours
    Get-ChildItem -LiteralPath $dir -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne 'aurora-update-test.json' } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path (Join-Path $dir 'install') -ErrorAction Stop | Out-Null
    $marker = @{ schema = 1; feed = 'http://127.0.0.1:9/releases.json'; public_key = '0' * 64 } | ConvertTo-Json
    [IO.File]::WriteAllText($own, $marker, $utf8)
    $copy = Join-Path $dir "install/aurora-viewer$([IO.Path]::GetExtension($Exe))"
    # a second name for the same file when the disk allows it: no copy to wait for
    try { New-Item -ItemType HardLink -Path $copy -Target $Exe -ErrorAction Stop | Out-Null }
    catch { Copy-Item -LiteralPath $Exe -Destination $copy -ErrorAction Stop }
    $place = [pscustomobject]@{ Side = $Side; Dir = $dir; Exe = $copy; Version = $Expected; Known = @() }
    $found = Get-ExeVersion $copy
    if (-not $found -and $system -eq 'macos' -and (Get-ExeVersion $Exe)) {
        throw "macOS runs the $Side version only inside its app, where it cannot get fresh settings of its own. Nothing was tested. Tell the team, with your version of macOS; until it is solved, use another computer for this test."
    }
    if (-not $found) { throw "The $Side version does not start on this computer: it could not even say its version." }
    if (-not $Expected) { $place.Version = $found }
    elseif ($found -cne $Expected) { throw "Wrong version: $Expected was asked for, but the viewer says it is $found. Nothing was tested." }
    # Without one of these the viewer would open on the tester's own settings,
    # or wait for a login.
    $needed = @((Get-QaVariables @{ Name = ''; Frames = 1; Set = @{} } '.' '.').Keys) + 'AURORA_UPDATE_TEST_ROOT'
    $place.Known = @(Find-Name $copy @($needed + @($list | ForEach-Object { $_.Set.Keys }) | Select-Object -Unique))
    $lacks = @($needed | Where-Object { $place.Known -notcontains $_ })
    if ($lacks.Count) { throw "Version $found is too old for this routine: it does not know $($lacks -join ', '). Choose a newer one." }
    $place
}

# --- One scene ---

# Every process that $Id started, and those these started.
function Get-Below([int]$Id) {
    $all = @(if ($system -eq 'windows') { Get-CimInstance Win32_Process | ForEach-Object { , [int[]]($_.ProcessId, $_.ParentProcessId) } }
        else { ps -A -o 'pid=,ppid=' | ForEach-Object { , [int[]]($_.Trim() -split '\s+') } })
    $found = @($Id)
    for ($i = 0; $i -lt $found.Count; $i++) { $found += @($all | Where-Object { $_[1] -eq $found[$i] -and $found -notcontains $_[0] } | ForEach-Object { $_[0] }) }
    $found | Select-Object -Skip 1 | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
}

# Stops a viewer that hangs, and what it started, and waits until all of it has
# ended. Outside Windows first a request to end, then for good. What is below
# is looked up before that: a launcher that ends without its viewer leaves it
# nobody's child.
function Stop-Tree($Process) {
    $all = @($Process) + @(Get-Below $Process.Id)
    if ($system -eq 'windows') { taskkill /T /F /PID $Process.Id 2>&1 | Out-Null } else { kill -TERM @($all | ForEach-Object { $_.Id }) 2>$null }
    for ($i = 0; $i -lt 80 -and @($all | Where-Object { -not $_.HasExited }).Count; $i++) { Start-Sleep -Milliseconds 100 }
    if ($system -ne 'windows') { foreach ($one in $all) { try { if (-not $one.HasExited) { $one.Kill() } } catch { } } }
}

# (also a file still open: Windows keeps the log of a viewer that was stopped
# locked for a moment after it has ended)
function Read-Text([string]$Path) {
    if (-not $Path -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
    $reader = New-Object IO.StreamReader ([IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite, Delete'))
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

# Draws $Scene with the viewer of $Place and returns what came of it.
function Invoke-Scene($Scene, $Place) {
    $dir = $Place.Dir
    foreach ($name in 'crash', 'photo', 'profile', 'logs') {
        Remove-Item -LiteralPath (Join-Path $dir $name) -Recurse -Force -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $dir 'crash'), (Join-Path $dir 'photo'), (Join-Path $results $Place.Side) | Out-Null
    $picture = Join-Path $results "$($Place.Side)/$($Scene.Name).png"
    $said = Join-Path $dir 'said.txt'; $complained = Join-Path $dir 'complained.txt'
    $set = Get-QaVariables $Scene $dir $picture
    $set.AURORA_UPDATE_TEST_ROOT = $dir
    foreach ($name in $set.Keys) { Set-Env $name $set[$name] }
    $program = $Place.Exe
    # one string, quoted here: Windows PowerShell 5.1 does not quote a list
    $arguments = "--language en --title `"Test QA $($Place.Side) $($Scene.Name) [AUTOMATION - DO NOT TOUCH]`""
    if ($Launcher) { $program = $Launcher; $arguments = "`"$($Place.Exe)`" $arguments" }
    $started = Get-Date
    $hung = $false; $code = -1; $process = $null
    try {
        $process = Start-Process -FilePath $program -ArgumentList $arguments -WorkingDirectory $dir -NoNewWindow -PassThru `
            -RedirectStandardOutput $said -RedirectStandardError $complained -ErrorAction Stop
        # Windows PowerShell 5.1 only keeps the exit code of a process whose
        # handle was asked for while it ran
        $null = $process.Handle
        # the yellow outline of an automated window (docs/TESTING.md); it ends with the viewer
        if ($program -like '*.exe' -and -not $Launcher) {
            $border = "-NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File `"$(Join-Path $PSScriptRoot 'automation-window-border.ps1')`" -ViewerProcessId $($process.Id)"
            Start-Process -FilePath powershell.exe -WindowStyle Hidden -ArgumentList $border -ErrorAction SilentlyContinue
        }
        # a short wait at a time: Ctrl+C is only seen between two
        while (-not $process.WaitForExit(250)) { if (((Get-Date) - $started).TotalSeconds -ge $Limit) { $hung = $true; Stop-Tree $process; break } }
        [void]$process.WaitForExit(10000)
        if ($process.HasExited) { $code = $process.ExitCode }
    } finally {
        foreach ($name in $set.Keys) { Set-Env $name $null }
        # still running only after Ctrl+C or an error
        if ($process -and -not $process.HasExited) { Stop-Tree $process }
    }
    $seconds = [int]((Get-Date) - $started).TotalSeconds

    if ($Scene.Name -eq 'mirror') {
        Remove-Item -LiteralPath $picture -Force -ErrorAction SilentlyContinue
        $photo = Get-ChildItem -LiteralPath (Join-Path $dir 'photo') -Recurse -File -Filter *.png -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($photo) { Move-Item -LiteralPath $photo.FullName -Destination $picture }
    }
    $taken = (Test-Path -LiteralPath $picture) -and (Get-Item -LiteralPath $picture).Length -gt 0
    $log = Get-ChildItem -LiteralPath (Join-Path $dir 'logs') -File -Filter 'aurora-demo-*.log' -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notlike '*.previous.log' -and $_.LastWriteTime -ge $started.AddSeconds(-2) } |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    $logText = if ($log) { Read-Text $log.FullName } else { '' }
    # what a viewer that died before its log said
    if (-not $logText) { $logText = "$(Read-Text $said)$(Read-Text $complained)" }
    $reports = @(Get-ChildItem -LiteralPath (Join-Path $dir 'crash') -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -in 'panic.txt', 'native.txt', 'oom.txt' -and $_.Length -gt 0 } | ForEach-Object { "== $($_.Name)`n$(Read-Text $_.FullName)" })

    $files = @{}
    foreach ($kind in @{ log = $logText; 'crash.txt' = ($reports -join "`n") }.GetEnumerator()) {
        if (-not $kind.Value) { continue }
        $files[$kind.Key] = "$($Place.Side)/$($Scene.Name).$($kind.Key)"
        [IO.File]::WriteAllText((Join-Path $results $files[$kind.Key]), (Hide-Mine $kind.Value), $utf8)
    }
    $why = @(Get-QaFailure $Scene ([pscustomobject]@{ Hung = $hung; Limit = $Limit; Code = $code; Crash = [bool]$reports.Count; Picture = $taken; Log = $logText }))
    [pscustomobject]@{
        Result = $(if ($why.Count) { 'failed' } else { 'ok' }); Why = $why; Seconds = $seconds; Log = $logText; LogVersion = (Get-QaLogVersion $logText)
        PictureFile = $(if ($taken) { "$($Place.Side)/$($Scene.Name).png" }); LogFile = $files['log']; CrashFile = $files['crash.txt']
    }
}

# --- Comparing ---

# A Python that runs, or nothing.
function Find-Python {
    foreach ($name in 'python3', 'python', 'py') {
        $found = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $found) { continue }
        try { & $found.Source --version 2>&1 | Out-Null } catch { continue }
        if ($LASTEXITCODE -eq 0) { return $found.Source }
    }
}

# How much each pair of pictures differs. With compare-demo-frames.py a few
# pairs at a time, each takes seconds; Windows counts by itself.
function Measure-Pair($Pairs) {
    $todo = New-Object Collections.Queue
    foreach ($pair in $Pairs) { if ($pair.New.PictureFile -and $pair.Old.PictureFile) { $todo.Enqueue($pair) } }
    if (-not $todo.Count) { return }
    if ($system -eq 'windows') {
        foreach ($pair in $todo) {
            try { $pair.Share = Measure-QaShare (Join-Path $results $pair.Old.PictureFile) (Join-Path $results $pair.New.PictureFile) }
            catch { $report.Notes += "The computer could not compare the pictures of '$($pair.Scene.Title)': $(Hide-Mine $_.Exception.Message)" }
        }
        return
    }
    $python = Find-Python
    if (-not $python) { $report.Notes += 'The pictures were not compared by the computer: Python is not installed. They are all in the report.'; return }
    $tool = Join-Path $PSScriptRoot 'compare-demo-frames.py'
    $busy = @(); $count = 0
    try {
        while ($todo.Count -or $busy.Count) {
            while ($todo.Count -and $busy.Count -lt [Math]::Max(1, [Math]::Min(8, [Environment]::ProcessorCount))) {
                $pair = $todo.Dequeue(); $count++
                $out = Join-Path $work "compare-$count.txt"
                $arguments = "`"$tool`" `"$(Join-Path $results $pair.Old.PictureFile)`" `"$(Join-Path $results $pair.New.PictureFile)`""
                $process = Start-Process -FilePath $python -ArgumentList $arguments -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err"
                $busy += [pscustomobject]@{ Pair = $pair; Process = $process; Out = $out }
            }
            Start-Sleep -Milliseconds 100
            # (asked once: one that ends between two questions would be lost)
            $ended = @($busy | Where-Object { $_.Process.HasExited })
            foreach ($job in $ended) { $job.Process.WaitForExit(); $job.Pair.Share = Get-QaShare (Read-Text $job.Out) }
            $busy = @($busy | Where-Object { $ended -notcontains $_ })
        }
    } finally { foreach ($job in $busy) { try { if (-not $job.Process.HasExited) { $job.Process.Kill() } } catch { } } }
}

# --- The computer ---

# Its processor, memory and system; never its name.
function Get-Computer {
    $cpu = ''; $os = [Environment]::OSVersion.VersionString; $memory = 0
    try {
        if ($system -eq 'windows') {
            $cpu = @(Get-CimInstance Win32_Processor -ErrorAction Stop)[0].Name
            $w = Get-CimInstance Win32_OperatingSystem -ErrorAction Stop
            $os = "$($w.Caption) $($w.Version)"; $memory = [double]$w.TotalVisibleMemorySize * 1KB
        } elseif ($system -eq 'macos') {
            $cpu = sysctl -n machdep.cpu.brand_string; $os = "macOS $(sw_vers -productVersion)"; $memory = [double](sysctl -n hw.memsize)
        } else {
            if ((Read-Text '/proc/cpuinfo') -match '(?m)^model name\s*:\s*(.+)$') { $cpu = $Matches[1] }
            if ((Read-Text '/etc/os-release') -match '(?m)^PRETTY_NAME="?([^"\r\n]+)') { $os = "$($Matches[1]), Linux $(uname -r)" }
            if ((Read-Text '/proc/meminfo') -match '(?m)^MemTotal:\s*(\d+)') { $memory = [double]$Matches[1] * 1KB }
        }
    } catch { }
    (@("$cpu".Trim(), $(if ($memory) { '{0:0} GB of memory' -f ($memory / 1GB) }), "$os".Trim()) | Where-Object { $_ }) -join ', '
}

# A screen that sleeps shows no window, and the scene then never ends. Until
# Disable-Awake: the PowerShell this runs in can stay open for days.
function Enable-Awake {
    if ($system -eq 'macos') { $script:awake = Start-Process caffeinate -ArgumentList "-d -i -w $PID" -PassThru }
    if ($system -eq 'windows') {
        try {
            $script:awake = Add-Type -PassThru -Name Awake -Namespace AuroraQa -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);'
            # from now on: system and display required
            [void]$awake::SetThreadExecutionState([uint32]2147483651)
        } catch { }
    }
}
function Disable-Awake {
    if (-not $awake) { return }
    try { if ($system -eq 'windows') { [void]$awake::SetThreadExecutionState([uint32]2147483648) } else { $awake.Kill() } } catch { }
}

function Write-Report {
    foreach ($side in 'New', 'Old') { Resolve-QaPreset $report.Pairs $side }
    foreach ($pair in $report.Pairs) { Resolve-QaTraced $pair }
    $cards = @($report.Pairs | ForEach-Object { $_.New; $_.Old } | Where-Object { $_ } | ForEach-Object { Get-QaCard $_.Log } | Where-Object { $_ } | Select-Object -Unique)
    $report.Cards = $cards
    # (the same card's line can differ in its memory alone)
    if (@($cards | ForEach-Object { ($_ -split ' \(')[0] } | Select-Object -Unique).Count -gt 1) { $report.Notes += 'The two versions did not use the same graphics card: the pictures cannot be compared fairly.' }
    foreach ($file in @{ 'summary.txt' = (Format-QaSummary $report); 'results.json' = (ConvertTo-QaJson $report); 'report.html' = (Format-QaPage $report) }.GetEnumerator()) {
        [IO.File]::WriteAllText((Join-Path $results $file.Key), (Hide-Mine $file.Value), $utf8)
    }
}

# --- The run ---

$saved = @{}
$report = $null
$awake = $null
$staging = $null
$code = 2
try {
    $list = @(Select-QaScene ($system -eq 'macos') $Scenes)
    if (-not $Folder) { $Folder = Join-Path (Get-AuroraPaths).Root 'QA' }
    # from PowerShell's folder, not the process's
    $Folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Folder)
    $versions = Join-Path $Folder 'versions'; $work = Join-Path $Folder 'work'

    $picked = $null
    if (-not $New -or -not $Old) {
        # the last stable version may be older than what one page of releases holds
        $all = @(Get-GitHubJson 'releases?per_page=50') + @(Get-GitHubJson 'releases/latest')
        $picked = Select-QaRelease @($all | ForEach-Object { $_ } | ForEach-Object { ConvertTo-QaRelease $_ $system })
        if (-not $New) {
            if (-not $picked.Beta) { throw 'There is no beta for this system on GitHub right now.' }
            if ($picked.Stable -and (Compare-ReleaseVersion $picked.Beta.Version $picked.Stable.Version) -lt 0) {
                throw "The last stable version ($($picked.Stable.Tag)) is newer than the newest beta ($($picked.Beta.Tag)): there is no beta to test. Try again after the next one."
            }
        }
        if (-not $Old -and -not $picked.Stable) { throw 'GitHub shows no stable version for this system.' }
    }
    $sides = [ordered]@{ new = (Resolve-Side $New $picked.Beta) }
    if ($Old -ne 'none') { $sides.old = (Resolve-Side $Old $picked.Stable) }
    # both, before the first of the two places is emptied
    foreach ($s in $sides.Values) {
        if ($s.Exe -and (Test-QaInside $s.Exe $work)) { throw "The viewer at $($s.Exe) is this routine's own copy, which each run replaces. Choose the one it was copied from." }
    }

    Write-Say 'Aurora Viewer QA: offline scenes, no login.' Cyan
    foreach ($side in $sides.Keys) {
        $s = $sides[$side]
        $what = if ($s.Exe) { "the viewer at $($s.Exe)" }
        elseif (Test-Path -LiteralPath (Join-Path $versions $s.Release.Tag)) { "$($s.Release.Tag), downloaded already" }
        elseif ($Packages -and (Test-Path -LiteralPath (Join-Path $Packages "$($s.Release.Tag)/$($s.Release.Package)"))) { "$($s.Release.Tag), from $Packages" }
        else { "$($s.Release.Tag), to download: $($s.Release.Package), $(Format-Size $s.Release.Size)" }
        Write-Say ('  {0} version: {1}' -f $side, $what)
    }
    if (-not $New -and $picked.Passed) { Write-Say "  ($($picked.Passed.Tag) is newer, but its download for this system is not there yet.)" }
    Write-Say "  $($list.Count) scene(s) each: $($list.Name -join ', ')"
    $minutes = [Math]::Max(1, [Math]::Ceiling($list.Count * $sides.Count * 22 / 60))
    Write-Say "  About $minutes minute(s) on a fast PC, longer on a slow one."
    Write-Say "  Everything goes in $Folder"
    if ($Plan) { exit 0 }

    foreach ($s in $sides.Values) { if (-not $s.Exe) { $s.Exe = Find-Viewer (Get-Version $s.Release) } }
    # not when a side is a viewer on this computer: it can be in one of them
    if (-not $New -and -not @($sides.Values | Where-Object { -not $_.Release }).Count) { Remove-OldBeta @($sides.Values | ForEach-Object { $_.Release.Tag }) }

    # No variable of the user's may change a scene: the viewer's own, its log's
    # and the graphics library's.
    foreach ($name in @([Environment]::GetEnvironmentVariables().Keys | Where-Object { $_ -match '^(AURORA_|WGPU_|RUST_LOG$)' })) {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name)
        Set-Env $name $null
    }
    $places = [ordered]@{}
    foreach ($side in $sides.Keys) {
        $expected = if ($sides[$side].Release) { $sides[$side].Release.Tag.Substring(1) }
        $places[$side] = New-Place $side $sides[$side].Exe $expected
        Write-Say "  The $side version is $($places[$side].Version): checked." Green
    }

    $results = Join-Path $Folder "results/$(Get-Date -Format 'yyyy-MM-dd-HHmmss')"
    # never into the results of another run
    for ($n = 2; Test-Path -LiteralPath $results; $n++) { $results = ($results -replace '_\d+$', '') + "_$n" }
    New-Item -ItemType Directory -Force -Path $results -ErrorAction Stop | Out-Null
    $report = [pscustomobject]@{
        Made = (Get-Date -Format 'yyyy-MM-dd HH:mm'); New = $places.new.Version; Old = $places.old.Version
        Computer = (Get-Computer); Cards = @(); Notes = @(); Pairs = @(); Stopped = ''
    }
    if ($report.New -ceq $report.Old) { $report.Notes += 'Both sides are the same version: a difference here is only what moves by itself.' }
    if (@(Get-Process aurora-viewer -ErrorAction SilentlyContinue).Count) {
        $report.Notes += 'Another Aurora Viewer was open during the run: it can slow the scenes down.'
        Write-Say 'Another Aurora Viewer is open. Better close it: it can slow the scenes down.' Yellow
    }
    Enable-Awake
    Write-Say ''
    Write-Say 'Viewer windows now open and close by themselves. Please leave them alone, and keep the screen on and unlocked.' Yellow

    # both versions of a scene one after the other: a run stopped halfway still
    # has whole pairs
    $count = 0
    foreach ($scene in $list) {
        $pair = [pscustomobject]@{ Scene = $scene; New = $null; Old = $null; Share = $null }
        $report.Pairs += $pair
        foreach ($side in @($places.Keys)) {
            $count++
            $run = if (@(Get-QaUnknown $scene $places[$side].Known).Count) { New-QaAbsent $places[$side].Version } else { Invoke-Scene $scene $places[$side] }
            if ($side -eq 'new') { $pair.New = $run } else { $pair.Old = $run }
            $color = if ($run.Result -eq 'failed') { 'Red' } else { 'Gray' }
            Write-Say ('{0,3} of {1}  {2,-14} {3,-3}  {4,3} s  {5}' -f $count, ($list.Count * $places.Count), $scene.Name, $side, $run.Seconds, (Format-QaRun $run)) $color
            if ($run.LogVersion -and $run.LogVersion -cne $places[$side].Version) {
                throw "Wrong version: the $side viewer should be $($places[$side].Version), but its log says $($run.LogVersion)."
            }
        }
    }
    if ($places.Count -gt 1) { Write-Say 'Comparing the pictures...'; Measure-Pair $report.Pairs }
    Write-Report
    $failed = @($report.Pairs | ForEach-Object { $_.New; $_.Old } | Where-Object { $_ -and $_.Result -eq 'failed' }).Count
    $code = if ($failed) { 1 } else { 0 }
    Write-Say ''
    Write-Say (Get-QaVerdict $report) $(if ($failed) { 'Yellow' } else { 'Green' })
    Write-Say 'Now look at the pictures: a wrong picture still counts as ok here.'
    Write-Say "The report: $(Join-Path $results 'report.html')" Cyan
} catch {
    $code = 2
    Write-Say "$($_.Exception.Message)" Red
    if ($report -and $report.Pairs.Count) {
        $report.Stopped = $_.Exception.Message
        Write-Report
        Write-Say "What was done before is in $(Join-Path $results 'report.html')"
    }
} finally {
    # also after Ctrl+C: nothing of a run stays behind but the files it is for
    foreach ($name in $saved.Keys) { Set-Env $name $saved[$name] }
    Disable-Awake
    Remove-Staging
}
exit $code
