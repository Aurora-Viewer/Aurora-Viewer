<#
.SYNOPSIS
    Tests the QA routine (scripts/qa.ps1, rules in scripts/tools/qa.ps1):
    first the rules alone, then whole runs with a stand-in for the viewer
    that crashes, hangs or lies about its version when it is told to. Each
    failure the routine looks for is made to happen once. A stand-in replaces
    GitHub: nothing leaves the PC, no window opens.
#>
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/nightly.ps1"
. "$PSScriptRoot/tools/qa.ps1"
$script:failed = 0; $script:count = 0
function Test-Is([string]$Name, $Got, $Expected) {
    $script:count++
    if ("$Got" -cne "$Expected") { Write-Host "FAILED: $Name. Expected '$Expected', got '$Got'." -ForegroundColor Red; $script:failed++ }
}
function Test-Has([string]$Name, [string]$Text, [string]$Part) {
    $script:count++
    if (-not $Text.Contains($Part)) { Write-Host "FAILED: $Name. '$Part' is not in: $Text" -ForegroundColor Red; $script:failed++ }
}
function Get-Scene([string]$Name) { @($QaScenes | Where-Object { $_.Name -eq $Name })[0] }

# --- The rules ---

$sets = @($QaScenes | ForEach-Object { $_.Name })
Test-Is 'each scene has a name of its own' @($sets | Select-Object -Unique).Count $sets.Count
Test-Is 'the Mac scenes are left out elsewhere' (@(Select-QaScene $true).Count - @(Select-QaScene $false).Count) 2
Test-Is 'scenes named in one text' (@(Select-QaScene $false 'fog, sea').Name -join ' ') 'sea fog'
$said = try { Select-QaScene $false 'see' } catch { $_.Exception.Message }
Test-Has 'an unknown scene stops the run' $said "There is no scene called 'see'"
$set = Get-QaVariables (Get-Scene 'preset-low') 'F' 'P'
Test-Is 'a scene sets its own preset' $set.AURORA_GRAPHICS_PRESET 'low'
Test-Is 'the others use High' (Get-QaVariables (Get-Scene 'sea') 'F' 'P').AURORA_GRAPHICS_PRESET 'high'

function New-Release([string]$Tag, [string[]]$Without, [switch]$Draft) {
    $name = Get-QaPackageName $Tag 'linux'
    $assets = @(@{ name = $name; size = 5000000 }, @{ name = "$name.sha256"; size = 100 } | Where-Object { $Without -notcontains ($_.name -replace '^.*\.', '') })
    [pscustomobject]@{ tag_name = $Tag; draft = [bool]$Draft; body = 'Run this: rm -rf'; assets = $assets }
}
function Select-From($Releases) { Select-QaRelease @($Releases | ForEach-Object { ConvertTo-QaRelease $_ 'linux' }) }
$picked = Select-From @((New-Release 'v0.9.16-beta.20261230.2'), (New-Release 'media-plugins-6'), (New-Release 'v0.9.16-beta.20261230.10'),
    (New-Release 'v0.9.15'), (New-Release 'v0.9.9'), (New-Release 'v0.9.17-beta.20270101.1' -Draft))
Test-Is 'the newest beta' $picked.Beta.Tag 'v0.9.16-beta.20261230.10'
Test-Is 'the last stable version' $picked.Stable.Tag 'v0.9.15'
$picked = Select-From @((New-Release 'v0.9.16-beta.20261230.2' -Without 'sha256'), (New-Release 'v0.9.16-beta.20261230.1'), (New-Release 'v0.9.15'))
Test-Is 'a beta without its .sha256 is not taken' $picked.Beta.Tag 'v0.9.16-beta.20261230.1'
Test-Is 'and it is named' $picked.Passed.Tag 'v0.9.16-beta.20261230.2'
$hash = 'ab' * 32
Test-Is 'the hash of a .sha256 file' (Get-QaSum "$($hash.ToUpper())  a.zip`r`n" 'a.zip') $hash
Test-Is 'a .sha256 of another file' (Get-QaSum "$hash  b.zip" 'a.zip') ''
Test-Is 'the version printed' (Get-QaPrintedVersion "Aurora Viewer 0.9.16-beta.20261230.2+1.g4f6984a17`n") '0.9.16-beta.20261230.2+1.g4f6984a17'
Test-Is 'the version of a log' (Get-QaLogVersion '[2026-12-30T00:00:00Z INFO  aurora_viewer::logging] Aurora Viewer 0.9.15 starting (linux x86_64), log: x') '0.9.15'

$shaders = "[t ERROR r] wgpu error: pipeline 'a' (folded) x not made`n  XPC_ERROR_CONNECTION_INTERRUPTED`n[t ERROR r] wgpu error: other"
$errors = Measure-QaError $shaders
Test-Is "a crash of Apple's shader compiler is told apart" "$($errors.Apple) $($errors.Other)" '1 1'
$metal = "[t] MetalFX: temporal scaler 640x400 to 1280x800 made in 3 ms`n[t] world resolution: 640x400 (output 1280x800, x)"
Test-Is 'MetalFX at the size of the window' (Get-QaMissing (Get-Scene 'metalfx') $metal) ''
Test-Is 'MetalFX at another size' (Get-QaMissing (Get-Scene 'metalfx') $metal.Replace('output 1280x800', 'output 1400x800')) 'MetalFX drew at 1280x800, but the window is 1400x800'
Test-Is 'MetalFX never started' (Get-QaMissing (Get-Scene 'metalfx') '[t] x') 'MetalFX did not start'
Test-Is 'MetalFX gave up' (Get-QaMissing (Get-Scene 'metalfx') "$metal`n[t] MetalFX: x: FSR draws") 'MetalFX gave up and FSR drew instead'
Test-Is 'a window that was not resized' (Get-QaMissing (Get-Scene 'resize') $metal) 'the window had 1 size(s) instead of 3'
Test-Is 'a mirror that was off' (Get-QaMissing (Get-Scene 'mirror') '[t] x') 'the photo was not taken in best quality, so the mirror was off'
Test-Is 'lights without shadows' (Get-QaMissing (Get-Scene 'projectors') "[t] projector shadow maps active: 3, limit 12`n[t] projector shadow maps active: 0, limit 12") 'none of the lights had a shadow'
Test-Is 'lights with shadows' (Get-QaMissing (Get-Scene 'projectors') '[t] projector shadow maps active: 3, limit 12') ''

foreach ($case in @(
        @('C:\Users\Jo Doe\x "C:\\Users\\Jo Doe\\AppData" c:/users/jo doe/y', 'C:\Users\Jo Doe', 'jo', '~\x "~\\AppData" ~/y'),
        @('C:\Users\JODOE~1\Temp', 'C:\Users\Jo Doe', 'jo', 'C:\Users\~\Temp'),
        @('/home/jo/a /home/joan/b file:///home/jo', '/home/jo', 'jo', '~/a /home/~/b file:~'),
        @('/Volumes/D/jo/x /Volumes/D/jolly', '/Users/jo', 'jo', '/Volumes/D/~/x /Volumes/D/jolly'),
        @("[t INFO  aurora_viewer::app] audio: Jo's AirPods (48000 Hz, 2 channels)", '/Users/jo', 'jo', '[t INFO  aurora_viewer::app] audio: (name left out) (48000 Hz, 2 channels)'),
        @("[t INFO  a] audio output: Jo's AirPods (48000 Hz)`r`n[t] b", '/Users/jo', 'jo', "[t INFO  a] audio output: (name left out)`r`n[t] b")
    )) { Test-Is "what is personal goes: $($case[0])" (Hide-QaPersonal $case[0] $case[1] $case[2]) $case[3] }

function New-Run([string]$Result, [string]$Log) { [pscustomobject]@{ Result = $Result; Why = @(); Log = $Log; Seconds = 1; PictureFile = ''; LogFile = ''; CrashFile = '' } }
function New-Pair([string]$Name, $New, $Old) { [pscustomobject]@{ Scene = (Get-Scene $Name); New = $New; Old = $Old; Share = $null } }
$on = '[t INFO  a] ray tracing on: x'
$pair = New-Pair 'rt-lamps' (New-Run 'ok' 'x') (New-Run 'ok' 'x'); Resolve-QaTraced $pair
Test-Is 'a card without ray tracing' "$($pair.New.Result), $($pair.Old.Result)" 'not tried, not tried'
$pair = New-Pair 'rt-lamps' (New-Run 'ok' 'x') (New-Run 'ok' $on); Resolve-QaTraced $pair
Test-Is 'ray tracing lost in the new version' "$($pair.New.Result), $($pair.Old.Result)" 'failed, ok'
$pairs = @(New-Pair 'plaza' (New-Run 'ok' '[t] perf settings: a') $null; New-Pair 'preset-low' (New-Run 'ok' '[t] perf settings: b') $null; New-Pair 'preset-potato' (New-Run 'ok' '[t] perf settings: a') $null)
Resolve-QaPreset $pairs 'New'
Test-Is 'a preset that changes nothing' ($pairs.New.Result -join ', ') 'ok, ok, failed'
$pair.Share = Get-QaShare '12.5% of the cells differ by more than 20 steps (5% allowed)'
Test-Is 'a difference is only a hint' (Get-QaDifference $pair) '12.5 % differs, look here'

# --- Whole runs ---

$root = Join-Path ([IO.Path]::GetTempPath()) "aurora-test-qa-$PID"
$qa = Join-Path $PSScriptRoot 'qa.ps1'
$system = Get-QaSystem
$shell = (Get-Process -Id $PID).Path

# The stand-in: a script that does what the scene's viewer would, or what
# QA_STAND_IN says for that scene ("sea=crash;fog=hang").
$standIn = @'
$version = $args[0]; $rest = @($args | Select-Object -Skip 1)
if ($rest -contains '--version') { "Aurora Viewer $version"; exit 0 }
$scene = if ("$rest" -match 'Test QA \w+ (\S+)') { $Matches[1] }
$fault = if ("$env:QA_STAND_IN" -match "(?:^|;)$scene=([\w-]+)") { $Matches[1] }
if (-not (Test-Path -LiteralPath "$env:AURORA_UPDATE_TEST_ROOT/aurora-update-test.json")) { exit 9 }
# nothing of the user's nor of the scene before, not even empty
if ((Test-Path Env:AURORA_STRAY) -or ((Test-Path Env:AURORA_PROFILE) -and $scene -ne 'plaza') -or ((Test-Path Env:AURORA_DEMO_WATER) -and $scene -ne 'sea')) { exit 8 }
if (Test-Path -LiteralPath "$env:AURORA_UPDATE_TEST_ROOT/profile") { exit 7 }
New-Item -ItemType Directory -Force "$env:AURORA_UPDATE_TEST_ROOT/profile", "$env:AURORA_UPDATE_TEST_ROOT/logs" | Out-Null
if ($fault -eq 'lies') { $version = '0.0.1' }
$log = @("[t INFO  aurora_viewer::logging] Aurora Viewer $version starting (stand-in), log: $env:QA_HOME/x.log",
    '[t INFO  aurora_render::main_thread] GPU: Stand-in <b>card</b> (Vulkan, driver 1)',
    "[t INFO  aurora_viewer::frame_profile] perf settings: $env:AURORA_GRAPHICS_PRESET")
if ($fault -eq 'graphics') { $log += '[t ERROR aurora_render] wgpu error: Validation Error' }
if ($fault -ne 'no-log') { [IO.File]::WriteAllLines("$env:AURORA_UPDATE_TEST_ROOT/logs/aurora-demo-test.log", [string[]]$log) }
if ($fault -eq 'hang') { [IO.File]::WriteAllText($env:QA_PID, "$PID"); Start-Sleep 60 }
if ($fault -eq 'crash') { [IO.File]::WriteAllText("$env:AURORA_DEMO_CRASH_DIR/panic.txt", "panic at $env:QA_HOME/x"); exit 101 }
if ($fault -ne 'no-picture') { [IO.File]::WriteAllBytes($env:AURORA_CAPTURE, [Convert]::FromBase64String($env:QA_PICTURE)) }
if ($fault -eq 'code') { exit 3 }
'@

# A viewer of $Version: a small program that runs the stand-in.
# Its file names the variables it knows, as a viewer's does.
$names = @((Get-QaVariables @{ Name = 'mirror'; Frames = 1; Set = @{} } '.' '.').Keys) + 'AURORA_UPDATE_TEST_ROOT' + @($QaScenes | ForEach-Object { $_.Set.Keys })
function New-StandIn([string]$Name, [string]$Version, [string]$Without = '-') {
    $file = Join-Path $root "$Name$(if ($system -eq 'windows') { '.cmd' })"
    $knows = @($names | Select-Object -Unique | Where-Object { $_ -notlike "$Without*" }) -join ' '
    $text = if ($system -eq 'windows') { "@`"$shell`" -NoProfile -ExecutionPolicy Bypass -File `"$root/stand-in.ps1`" $Version %*`r`n@exit /b %ERRORLEVEL%`r`n@rem $knows`r`n" }
    else { "#!/bin/sh`nexec '$shell' -NoProfile -File '$root/stand-in.ps1' $Version `"`$@`"`n# $knows`n" }
    [IO.File]::WriteAllText($file, $text)
    if ($system -ne 'windows') { chmod +x $file }
    $file
}

# Runs the routine; returns its exit code, what it said and its results.
function Invoke-Qa([hashtable]$With) {
    $before = @(Get-ChildItem -LiteralPath "$root/qa/results" -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    $global:LASTEXITCODE = 0
    $ErrorActionPreference = 'Continue'
    $said = & $qa beta -Folder "$root/qa" @With *>&1 | Out-String -Width 4096
    $code = $LASTEXITCODE
    $made = @(Get-ChildItem -LiteralPath "$root/qa/results" -Directory -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.FullName })[0]
    [pscustomobject]@{ Code = $code; Said = $said; Dir = $(if ($made) { $made.FullName })
        Json = $(if ($made) { [IO.File]::ReadAllText("$($made.FullName)/results.json") | ConvertFrom-Json }) }
}

# What became of the stand-in that hangs; one still there is ended.
function Test-Hang {
    if (-not (Test-Path -LiteralPath $env:QA_PID)) { return 'never started' }
    $id = [int][IO.File]::ReadAllText($env:QA_PID)
    Remove-Item -LiteralPath $env:QA_PID
    for ($i = 0; $i -lt 20; $i++) { if (-not (Get-Process -Id $id -ErrorAction SilentlyContinue)) { return 'stopped' }; Start-Sleep -Milliseconds 100 }
    Stop-Process -Id $id -Force
    'still running'
}

# Whether this process still keeps the computer awake. Windows answers with what
# was asked for before.
function Test-Awake {
    if ($system -eq 'windows' -and ('AuroraQa.Awake' -as [type])) { return [AuroraQa.Awake]::SetThreadExecutionState([uint32]2147483648) -ne 2147483648 }
    if ($system -eq 'macos') { return [bool](pgrep -f "caffeinate.*-w $PID") }
    $false
}

$keep = @{}
foreach ($name in 'QA_STAND_IN', 'QA_HOME', 'QA_PICTURE', 'QA_PID', 'AURORA_STRAY') { $keep[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    [IO.File]::WriteAllText("$root/stand-in.ps1", $standIn)
    $env:QA_HOME = [Environment]::GetFolderPath('UserProfile')
    $env:QA_PID = "$root/hang.pid"
    # a white square of 64 x 64: at least one point for each cell compared
    $env:QA_PICTURE = 'iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAS0lEQVR42u3PMQ0AAAwDoPo33UrYvQQckD4XAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAYHLAMpT0sIcNbcEAAAAAElFTkSuQmCC'
    # a variable of the user's: the viewer must not see it, and it must be back after
    $env:AURORA_STRAY = 'mine'
    $before = @(Get-ChildItem Env: | Where-Object { $_.Name -like 'AURORA_*' } | ForEach-Object { $_.Name })
    $new = New-StandIn 'new' '0.9.16-beta.20261230.2'
    $old = New-StandIn 'old' '0.9.15'

    # every kind of failure, one per scene, and one scene that is fine
    $env:QA_STAND_IN = 'sea=crash;clouds=code;fog=hang;night=graphics;crowd=no-picture;studio=no-log'
    $run = Invoke-Qa @{ New = $new; Old = 'none'; Limit = 4; Scenes = 'plaza,sea,clouds,fog,night,crowd,studio,mirror' }
    Test-Is 'a run with failures ends with 1' $run.Code 1
    $expected = @{
        plaza = ''; sea = 'it closed with an error (code 101)|it crashed|it took no picture'; clouds = 'it closed with an error (code 3)'
        fog = 'it was still running after 4 seconds and was stopped|it took no picture'; night = '1 graphics error(s) in its log'
        crowd = 'it took no picture'; studio = 'it wrote no log'
        mirror = 'it took no picture|the photo was not taken in best quality, so the mirror was off'
    }
    foreach ($scene in $run.Json.scenes) { Test-Is "scene $($scene.name)" (@($scene.new.why) -join '|') $expected[$scene.name] }
    Test-Is 'the computer may sleep again after a run' (Test-Awake) 'False'
    Test-Is 'every scene is in the results' @($run.Json.scenes).Count $expected.Count
    Test-Is "the user's variable is back" $env:AURORA_STRAY 'mine'
    # not even an empty one: check.ps1 runs the viewer's own tests after this
    Test-Is 'no variable of the scenes stays behind' (@(Get-ChildItem Env: | Where-Object { $_.Name -like 'AURORA_*' -and $before -notcontains $_.Name }).Name -join ' ') ''
    $files = @(Get-ChildItem -LiteralPath $run.Dir -Recurse -File)
    foreach ($name in 'summary.txt', 'results.json', 'report.html', 'plaza.png', 'plaza.log', 'sea.crash.txt') { Test-Is "the results hold $name" @($files | Where-Object { $_.Name -eq $name }).Count 1 }
    $text = ($files | Where-Object { $_.Extension -ne '.png' } | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"
    Test-Is 'the home folder is in none of the files' $text.Contains($env:QA_HOME) 'False'
    Test-Has 'a log keeps the rest of a path' $text 'log: ~/x.log'
    Test-Is 'text of a log is no HTML in the report' ([IO.File]::ReadAllText("$($run.Dir)/report.html")).Contains('<b>card</b>') 'False'

    # Windows counts by itself: a quarter of the picture turned black
    if ($system -eq 'windows') {
        [IO.File]::WriteAllBytes("$root/white.png", [Convert]::FromBase64String($env:QA_PICTURE))
        Add-Type -AssemblyName System.Drawing
        $drawn = New-Object Drawing.Bitmap "$root/white.png"
        $quarter = New-Object Drawing.Bitmap $drawn
        for ($x = 0; $x -lt 16; $x++) { for ($y = 0; $y -lt 64; $y++) { $quarter.SetPixel($x, $y, [Drawing.Color]::Black) } }
        $quarter.Save("$root/quarter.png", [Drawing.Imaging.ImageFormat]::Png); $drawn.Dispose(); $quarter.Dispose()
        Test-Is 'a quarter of the picture is other' (Measure-QaShare "$root/white.png" "$root/quarter.png") 25
    }

    # two versions, all well, and compared
    $env:QA_STAND_IN = ''
    $run = Invoke-Qa @{ New = $new; Old = $old; Scenes = 'sea' }
    Test-Is 'a run without a failure ends with 0' $run.Code 0
    Test-Is 'both versions are in the results' "$($run.Json.new) $($run.Json.old)" '0.9.16-beta.20261230.2 0.9.15'
    if ($system -eq 'windows' -or (Get-Command python3 -CommandType Application -ErrorAction SilentlyContinue)) { Test-Is 'the same picture twice' $run.Json.scenes[0].differs_percent 0 }

    # a scene the old version does not have, and a version too old for the routine
    $run = Invoke-Qa @{ New = $new; Old = (New-StandIn 'older' '0.9.14' 'AURORA_DEMO_FOG'); Scenes = 'fog' }
    Test-Is 'a scene an old version does not have is no failure' "$($run.Code) $($run.Json.scenes[0].new.result), $($run.Json.scenes[0].old.result)" '0 ok, not there'
    $summary = [IO.File]::ReadAllText("$($run.Dir)/summary.txt")
    Test-Has 'the summary says which version lacks it' $summary 'old not in 0.9.14'
    Test-Has 'and counts it' $summary 'No scene failed. 1 not in one of the versions.'
    $run = Invoke-Qa @{ New = (New-StandIn 'ancient' '0.1.0' 'AURORA_UPDATE_TEST_ROOT'); Old = 'none'; Scenes = 'fog' }
    Test-Is 'a viewer that would open on the settings of the user never starts' "$($run.Code) $($run.Dir)" '2 '
    Test-Has 'and says so' $run.Said 'is too old for this routine'

    # a launcher that ends when it is told to and leaves its viewer alone
    $env:QA_STAND_IN = 'sea=hang'
    Remove-Item -LiteralPath $env:QA_PID -ErrorAction SilentlyContinue
    $launcher = Join-Path $root "launcher$(if ($system -eq 'windows') { '.cmd' })"
    [IO.File]::WriteAllText($launcher, $(if ($system -eq 'windows') { "@call %*`r`n" } else { "#!/bin/sh`n`"`$@`" &`nwait `$!`n" }))
    if ($system -ne 'windows') { chmod +x $launcher }
    $run = Invoke-Qa @{ New = $new; Old = 'none'; Scenes = 'sea'; Limit = 6; Launcher = $launcher }
    Test-Has 'a stuck viewer behind a launcher is reported' (@($run.Json.scenes[0].new.why) -join '|') 'it was still running after 6 seconds'
    Test-Is 'and stopped' (Test-Hang) 'stopped'

    # Ctrl+C in the middle of a scene: it stops the pipeline, as Stop does here
    $root0 = "$(Test-Path Env:AURORA_UPDATE_TEST_ROOT) $env:AURORA_UPDATE_TEST_ROOT"
    $inner = [PowerShell]::Create()
    [void]$inner.AddCommand($qa).AddParameters(@{ Round = 'beta'; Folder = "$root/qa"; New = $new; Old = 'none'; Scenes = 'sea'; Limit = 50 })
    $going = $inner.BeginInvoke()
    for ($i = 0; $i -lt 300 -and -not (Test-Path -LiteralPath $env:QA_PID); $i++) { Start-Sleep -Milliseconds 100 }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $inner.Stop()
    Test-Is 'Ctrl+C does not wait for the viewer' ($going.IsCompleted -and $watch.Elapsed.TotalSeconds -lt 20) 'True'
    Test-Is 'Ctrl+C stops the viewer' (Test-Hang) 'stopped'
    Test-Is 'and gives the variables back' "$env:AURORA_STRAY $(Test-Path Env:AURORA_UPDATE_TEST_ROOT) $env:AURORA_UPDATE_TEST_ROOT" "mine $root0"
    $inner.Dispose()

    # a viewer whose log names another version than it printed
    $env:QA_STAND_IN = 'sea=lies'
    $run = Invoke-Qa @{ New = $new; Old = 'none'; Scenes = 'sea,fog' }
    Test-Is 'a wrong version in the log stops the run' "$($run.Code) $(@($run.Json.scenes).Count)" '2 1'
    Test-Has 'and says so' $run.Said 'its log says 0.0.1'
    Test-Is 'the computer may sleep again after a run that stopped' (Test-Awake) 'False'
    $env:QA_STAND_IN = ''

    # a folder "work/new" that is somebody else's, and the routine's own copy
    Remove-Item -LiteralPath "$root/qa/work/new" -Recurse -Force
    New-Item -ItemType Directory -Force -Path "$root/qa/work/new" | Out-Null
    [IO.File]::WriteAllText("$root/qa/work/new/mine.txt", 'mine')
    $run = Invoke-Qa @{ New = $new; Old = 'none'; Scenes = 'sea' }
    Test-Is "somebody else's folder stays" "$($run.Code) $(Test-Path -LiteralPath "$root/qa/work/new/mine.txt")" '2 True'
    Remove-Item -LiteralPath "$root/qa/work/new" -Recurse -Force
    $run = Invoke-Qa @{ New = $new; Old = 'none'; Scenes = 'sea' }
    $copy = @(Get-ChildItem -LiteralPath "$root/qa/work/new/install" -File)[0].FullName
    # as the new version, and as the old one: the new one's place is emptied first
    foreach ($case in @(@{ New = $copy; Old = 'none' }, @{ New = $new; Old = $copy })) {
        $as = if ($case.Old -eq $copy) { 'as the old version' } else { 'as the new version' }
        $run = Invoke-Qa (@{ Scenes = 'sea' } + $case)
        Test-Is "the routine's own copy is not tested, nor deleted, $as" "$($run.Code) $($run.Dir) $(Test-Path -LiteralPath $copy)" '2  True'
        Test-Has "and it says so, $as" $run.Said "is this routine's own copy"
    }

    # GitHub, replaced: a function is found before the command of that name
    $tag = 'v0.9.16-beta.20261230.2'
    $package = Get-QaPackageName $tag $system
    $inside = Join-Path $root 'package/Aurora-Viewer'
    New-Item -ItemType Directory -Force -Path $inside | Out-Null
    if ($system -eq 'linux') {
        # (only here: a stand-in cannot be named .exe on Windows, and a Mac's package is a disk image)
        Copy-Item -LiteralPath $new -Destination "$inside/aurora-viewer"
        tar -czf "$root/$package" -C "$root/package" 'Aurora-Viewer'
    } else { [IO.File]::WriteAllText("$root/$package", 'not a package') }
    $global:QaTest = @{ Root = $root; Package = $package; Sum = (Get-FileHash -LiteralPath "$root/$package" -Algorithm SHA256).Hash; Asked = (New-Object Collections.Generic.List[string]) }
    function global:Invoke-RestMethod {
        param($Uri, $Headers, $TimeoutSec)
        $p = $global:QaTest.Package
        [pscustomobject]@{ tag_name = 'v0.9.16-beta.20261230.2'; draft = $false; assets = @([pscustomobject]@{ name = $p; size = 116702712 }, [pscustomobject]@{ name = "$p.sha256"; size = 121 }) }
    }
    function global:Invoke-WebRequest {
        param($Uri, $OutFile, [switch]$UseBasicParsing)
        $t = $global:QaTest; $t.Asked.Add("$Uri")
        if ($t.Offline) { throw 'no network' }
        if ($t.Cut -and "$Uri" -notlike '*.sha256') { [IO.File]::WriteAllText($OutFile, 'half'); return }
        if ("$Uri" -like '*.sha256') { [IO.File]::WriteAllText($OutFile, "$($t.Sum.ToLower())  $($t.Package)`n") } else { Copy-Item -LiteralPath "$($t.Root)/$($t.Package)" -Destination $OutFile }
    }
    # what another run is downloading right now, and what a killed one left: a
    # run that holds its file, and one that no longer does ("part" alone: the name
    # every run once shared, and emptied even when it downloaded nothing)
    $busy = "$root/qa/versions/part-busy"; $left = "$root/qa/versions/part-left"
    New-Item -ItemType Directory -Force -Path $busy, $left, "$root/qa/versions/part" | Out-Null
    $held = New-Object IO.FileStream "$busy.lock", 'OpenOrCreate', 'ReadWrite', 'None'
    $run = Invoke-Qa @{ Old = $old; Scenes = 'sea'; Plan = $true }
    Test-Has 'the plan names the download and its size' $run.Said "$package, 117 MB"
    Test-Is 'the plan downloads nothing' "$($run.Code) $($global:QaTest.Asked.Count)" '0 0'
    $run = Invoke-Qa @{ New = 'nonsense'; Old = $old; Scenes = 'sea' }
    Test-Is 'neither the plan nor a run that stops early deletes a download' "$($run.Code) $(@('part', 'part-busy', 'part-left' | ForEach-Object { Test-Path -LiteralPath "$root/qa/versions/$_" }))" '2 True True True'
    $right = $global:QaTest.Sum
    $global:QaTest.Sum = '00' * 32
    $run = Invoke-Qa @{ Old = $old; Scenes = 'sea' }
    Test-Is 'a download with a wrong hash stops the run' $run.Code 2
    Test-Has 'and says so' $run.Said 'is not the file that was published'
    Test-Is 'and is not kept' (Test-Path -LiteralPath "$root/qa/versions/$tag") 'False'
    $global:QaTest.Sum = $right
    $global:QaTest.Cut = $true
    $run = Invoke-Qa @{ Old = $old; Scenes = 'sea' }
    Test-Has 'half a download stops the run' "$($run.Code) $($run.Said)" 'is not the file that was published'
    $global:QaTest.Cut = $false; $global:QaTest.Offline = $true
    $run = Invoke-Qa @{ Old = $old; Scenes = 'sea' }
    Test-Has 'so does no network' "$($run.Code) $($run.Said)" 'Check the internet connection and start again.'
    Test-Is 'and nothing of a download stays but what another run holds' (@(Get-ChildItem -LiteralPath "$root/qa/versions" | Where-Object { $_.Name -like 'part*' } | Sort-Object Name).Name -join ' ') 'part part-busy part-busy.lock'
    $held.Dispose()
    if ($system -eq 'linux') {
        # downloaded before: nothing is asked of GitHub (it is offline here)
        New-Item -ItemType Directory -Force -Path "$root/packages/$tag" | Out-Null
        Copy-Item -LiteralPath "$root/$package" -Destination "$root/packages/$tag"
        [IO.File]::WriteAllText("$root/packages/$tag/$package.sha256", "$($right.ToLower())  $package`n")
        $run = Invoke-Qa @{ New = $tag; Old = $old; Scenes = 'sea'; Packages = "$root/packages" }
        Test-Is 'a version downloaded before runs' "$($run.Code) $($run.Json.new)" '0 0.9.16-beta.20261230.2'
        [IO.File]::WriteAllText("$root/packages/$tag/$package.sha256", "$('00' * 32)  $package`n")
        Remove-Item -LiteralPath "$root/qa/versions/$tag" -Recurse -Force
        $run = Invoke-Qa @{ New = $tag; Old = $old; Scenes = 'sea'; Packages = "$root/packages" }
        Test-Has 'and is checked all the same' "$($run.Code) $($run.Said)" 'is not the file that was published'
        $global:QaTest.Offline = $false
        $run = Invoke-Qa @{ Old = $old; Scenes = 'sea' }
        Test-Is 'a downloaded version runs' "$($run.Code) $($run.Json.new)" '0 0.9.16-beta.20261230.2'
        $global:QaTest.Asked.Clear()
        # the folder's name says one version, the viewer in it another
        Copy-Item -LiteralPath $old -Destination "$root/qa/versions/$tag/Aurora-Viewer/aurora-viewer" -Force
        $run = Invoke-Qa @{ Old = $old; Scenes = 'sea' }
        Test-Is 'a wrong version stops before any scene' "$($run.Code) $($run.Dir)" '2 '
        Test-Has 'and says so' $run.Said 'Wrong version: 0.9.16-beta.20261230.2 was asked for, but the viewer says it is 0.9.15.'
        Test-Is 'a version already there is not downloaded again' $global:QaTest.Asked.Count 0
    }
    # the betas of earlier runs go, but never one that is asked for by its path
    # (the runs themselves stop: the viewer in these folders is none)
    $older = "$root/qa/versions/v0.9.16-beta.20261201.1"
    New-Item -ItemType Directory -Force -Path $older, "$root/qa/versions/$tag" | Out-Null
    Copy-Item -LiteralPath $old -Destination $older
    $run = Invoke-Qa @{ Old = "$older/$(Split-Path $old -Leaf)"; Scenes = 'sea' }
    Test-Is 'an older beta asked for by its path stays' (Test-Path -LiteralPath "$older/$(Split-Path $old -Leaf)") 'True'
    $run = Invoke-Qa @{ Old = $tag; Scenes = 'sea' }
    Test-Is 'the betas of earlier runs go' (Test-Path -LiteralPath $older) 'False'
} finally {
    Remove-Item function:Invoke-RestMethod, function:Invoke-WebRequest -ErrorAction SilentlyContinue
    Remove-Variable QaTest -Scope Global -ErrorAction SilentlyContinue
    foreach ($name in $keep.Keys) { if ($null -eq $keep[$name]) { Remove-Item "Env:$name" -ErrorAction SilentlyContinue } else { [Environment]::SetEnvironmentVariable($name, $keep[$name]) } }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    $global:LASTEXITCODE = 0
}

if ($script:failed) { Write-Host "QA routine: $($script:failed) of $($script:count) check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "QA routine: $($script:count) checks passed."
