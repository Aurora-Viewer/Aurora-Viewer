# What the QA scripts share (scripts/qa.ps1, scripts/qa-pr.ps1): a viewer with a
# place of its own, started, watched and stopped, one offline scene, and the
# computer it runs on. Unlike the rules in scripts/tools/qa.ps1, which it needs,
# these start programs and write files.
#
# They read these variables of the script that loads this file: $work (where
# the viewers get their places), $results (where pictures and logs go), $list
# (the scenes of the run), $Limit (seconds a scene may take) and $Launcher.

$system = Get-QaSystem
$utf8 = New-Object Text.UTF8Encoding $false
$homeFolder = [Environment]::GetFolderPath('UserProfile')
$user = [Environment]::UserName
# Always the official repository, whatever the clone's remotes are.
$QaRepo = 'Aurora-Viewer/Aurora-Viewer'

function Write-Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }

# Sets an environment variable, or takes it away when $Value is null. Not with
# [Environment]::SetEnvironmentVariable($name, $null): PowerShell hands it an
# empty text, and since .NET 9 that leaves an empty variable behind, which is
# enough to turn a scene of the viewer on.
function Set-Env([string]$Name, $Value) {
    if ($null -eq $Value) { Remove-Item -LiteralPath "Env:$Name" -ErrorAction SilentlyContinue } else { [Environment]::SetEnvironmentVariable($Name, $Value) }
}

# Takes away the user's variables that could change a run: the viewer's own, its
# log's and the graphics library's. $Saved gets them.
function Clear-Variables([hashtable]$Saved) {
    foreach ($name in @([Environment]::GetEnvironmentVariables().Keys | Where-Object { $_ -match '^(AURORA_|WGPU_|RUST_LOG$)' })) {
        $Saved[$name] = [Environment]::GetEnvironmentVariable($name)
        Set-Env $name $null
    }
}

function Hide-Mine([string]$Text) { Hide-QaPersonal $Text $homeFolder $user }

# Opens a file that nobody else can open until this process closes it, which
# deletes it, or has ended. (Named types: Windows PowerShell 5.1 knows two ways
# to open a file that plain words would fit.)
function Open-Alone([string]$Path) { New-Object IO.FileStream $Path, ([IO.FileMode]::OpenOrCreate), ([IO.FileAccess]::ReadWrite), ([IO.FileShare]::None), 1, ([IO.FileOptions]::DeleteOnClose) }

# The viewer inside an unpacked version. On a Mac it stays in its app.
function Find-Viewer([string]$Dir) {
    $name = if ($system -eq 'windows') { 'aurora-viewer.exe' } else { 'aurora-viewer' }
    Get-ChildItem -LiteralPath $Dir -Recurse -File -Filter $name -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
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

# --- Starting and stopping it ---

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

# Starts the viewer $Exe in the folder $Dir, with the variables $Set on top of
# this process's own, and waits until it has closed; with $Seconds, no longer
# than that. $While runs all along, with the time of the start: when it throws,
# the viewer is stopped, as after Ctrl+C.
function Invoke-Viewer([string]$Exe, [string]$Arguments, [string]$Dir, $Set, [int]$Seconds, [switch]$Automatic, [scriptblock]$While) {
    $said = Join-Path $Dir 'said.txt'; $complained = Join-Path $Dir 'complained.txt'
    $program = $Exe
    # one string, quoted here: Windows PowerShell 5.1 does not quote a list
    if ($Launcher) { $program = $Launcher; $Arguments = "`"$Exe`" $Arguments" }
    $started = Get-Date
    $hung = $false; $code = -1; $process = $null; $own = @{}
    try {
        try {
            foreach ($name in $Set.Keys) { $own[$name] = [Environment]::GetEnvironmentVariable($name); Set-Env $name $Set[$name] }
            $process = Start-Process -FilePath $program -ArgumentList $Arguments -WorkingDirectory $Dir -NoNewWindow -PassThru `
                -RedirectStandardOutput $said -RedirectStandardError $complained -ErrorAction Stop
        } finally { foreach ($name in $own.Keys) { Set-Env $name $own[$name] } }
        # Windows PowerShell 5.1 only keeps the exit code of a process whose
        # handle was asked for while it ran
        $null = $process.Handle
        # the yellow outline of an automated window (docs/TESTING.md); it ends with the viewer
        if ($Automatic -and $program -like '*.exe' -and -not $Launcher) {
            $border = "-NoProfile -NonInteractive -STA -ExecutionPolicy Bypass -File `"$(Join-Path (Split-Path $PSScriptRoot -Parent) 'automation-window-border.ps1')`" -ViewerProcessId $($process.Id)"
            Start-Process -FilePath powershell.exe -WindowStyle Hidden -ArgumentList $border -ErrorAction SilentlyContinue
        }
        # a short wait at a time: Ctrl+C is only seen between two
        while (-not $process.WaitForExit(250)) {
            if ($Seconds -and ((Get-Date) - $started).TotalSeconds -ge $Seconds) { $hung = $true; Stop-Tree $process; break }
            if ($While) { & $While $started }
        }
        [void]$process.WaitForExit(10000)
        if ($process.HasExited) { $code = $process.ExitCode }
    } finally {
        # still running only after Ctrl+C or an error
        if ($process -and -not $process.HasExited) { Stop-Tree $process }
    }
    [pscustomobject]@{ Started = $started; Seconds = [int]((Get-Date) - $started).TotalSeconds; Hung = $hung; Code = $code; Said = "$(Read-Text $said)$(Read-Text $complained)" }
}

# Whether $File is the report of a crash. The viewer makes empty ones at its start.
function Test-CrashFile($File) { $File.Name -in 'panic.txt', 'native.txt', 'oom.txt' -and $File.Length -gt 0 }

# Draws $Scene with the viewer of $Place and returns what came of it.
function Invoke-Scene($Scene, $Place) {
    $dir = $Place.Dir
    foreach ($name in 'crash', 'photo', 'profile', 'logs') {
        Remove-Item -LiteralPath (Join-Path $dir $name) -Recurse -Force -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $dir 'crash'), (Join-Path $dir 'photo'), (Join-Path $results $Place.Side) | Out-Null
    $picture = Join-Path $results "$($Place.Side)/$($Scene.Name).png"
    # a run that was stopped may have left files of this name: they are not this one's
    foreach ($kind in 'png', 'log', 'crash.txt') {
        $file = Join-Path $results "$($Place.Side)/$($Scene.Name).$kind"
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force -ErrorAction Stop }
    }
    $set = Get-QaVariables $Scene $dir $picture
    $set.AURORA_UPDATE_TEST_ROOT = $dir
    $arguments = "--language en --title `"Test QA $($Place.Side) $($Scene.Name) [AUTOMATION - DO NOT TOUCH]`""
    $end = Invoke-Viewer $Place.Exe $arguments $dir $set $Limit -Automatic
    $started = $end.Started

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
    if (-not $logText) { $logText = $end.Said }
    $reports = @(Get-ChildItem -LiteralPath (Join-Path $dir 'crash') -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { Test-CrashFile $_ } | ForEach-Object { "== $($_.Name)`n$(Read-Text $_.FullName)" })

    $files = @{}
    foreach ($kind in @{ log = $logText; 'crash.txt' = ($reports -join "`n") }.GetEnumerator()) {
        if (-not $kind.Value) { continue }
        $files[$kind.Key] = "$($Place.Side)/$($Scene.Name).$($kind.Key)"
        [IO.File]::WriteAllText((Join-Path $results $files[$kind.Key]), (Hide-Mine $kind.Value), $utf8)
    }
    $why = @(Get-QaFailure $Scene ([pscustomobject]@{ Hung = $end.Hung; Limit = $Limit; Code = $end.Code; Crash = [bool]$reports.Count; Picture = $taken; Log = $logText }))
    [pscustomobject]@{
        Result = $(if ($why.Count) { 'failed' } else { 'ok' }); Why = $why; Seconds = $end.Seconds; Log = $logText; LogVersion = (Get-QaLogVersion $logText)
        PictureFile = $(if ($taken) { "$($Place.Side)/$($Scene.Name).png" }); LogFile = $files['log']; CrashFile = $files['crash.txt']
    }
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
