<#
.SYNOPSIS
    Tests the PR round of the QA routine (scripts/qa-pr.ps1, rules in
    scripts/tools/qa-pr.ps1): whose pull requests are taken, what is made of
    their text, then a whole session with stand-ins for GitHub, the build and
    the viewer. Nothing leaves the PC, nothing is built, no window opens.
#>
foreach ($file in 'common', 'tools/nightly', 'tools/qa', 'tools/pr-description', 'tools/qa-pr') { . "$PSScriptRoot/$file.ps1" }
$ErrorActionPreference = 'Stop'
$script:failed = 0; $script:count = 0
function Test-Is([string]$Name, $Got, $Expected) {
    $script:count++
    if ("$Got" -cne "$Expected") { Write-Host "FAILED: $Name. Expected '$Expected', got '$Got'." -ForegroundColor Red; $script:failed++ }
}
function Test-Has([string]$Name, [string]$Text, [string]$Part) {
    $script:count++
    if (-not $Text.Contains($Part)) { Write-Host "FAILED: $Name. '$Part' is not in: $Text" -ForegroundColor Red; $script:failed++ }
}

# --- Whose pull request ---

$main = 'Aurora-Viewer/Aurora-Viewer'
$sha = 'abcdef0123' * 4
# What the refusal must say; '' when the pull request is taken. The other
# fields are those of a member's own fork, open. (Whose branches are the team's:
# test-build-release.ps1 has every case of that rule.)
foreach ($case in @(
        @{ Name = 'a member, own fork'; Says = '' }
        @{ Name = 'a member, a branch of the repository'; Says = ''; repo = $main; owner = 'Aurora-Viewer' }
        @{ Name = 'a collaborator, own fork'; Says = ''; association = 'COLLABORATOR' }
        @{ Name = 'an outside author'; Says = 'nor the own fork of a team member'; association = 'CONTRIBUTOR' }
        @{ Name = 'an author GitHub says nothing about'; Says = 'nor the own fork of a team member'; association = '' }
        @{ Name = 'a member, on the fork of someone else'; Says = 'nor the own fork of a team member'; repo = 'someone/Aurora-Viewer'; owner = 'someone' }
        @{ Name = 'a repository with a name like ours'; Says = 'nor the own fork of a team member'; repo = 'Aurora-Viewer/Aurora-Viewer-x'; owner = 'Aurora-Viewer' }
        @{ Name = 'Dependabot, a branch of the repository'; Says = 'a program made it'; author = 'dependabot[bot]'; type = 'Bot'; repo = $main; owner = 'Aurora-Viewer' }
        @{ Name = 'no kind of account given'; Says = 'a program made it'; type = '' }
        @{ Name = 'the fork is gone'; Says = 'its branch is gone (fork deleted)'; repo = ''; owner = '' }
        @{ Name = 'merged'; Says = 'it is merged'; state = 'closed'; merged = $true }
        @{ Name = 'closed'; Says = 'it is closed'; state = 'closed' }
        @{ Name = 'no commit'; Says = 'is not complete'; sha = '' }
        @{ Name = 'a commit that is none'; Says = 'is not complete'; sha = 'main' }
        @{ Name = 'no author'; Says = 'is not complete'; author = '' }
    )) {
    $info = @{ state = 'open'; merged = $false; author = 'member1'; type = 'User'; sha = $sha; repo = 'Member1/Aurora-Viewer'; owner = 'Member1'; association = 'MEMBER' }
    foreach ($key in @($info.Keys)) { if ($case.ContainsKey($key)) { $info[$key] = $case[$key] } }
    $refusal = Get-QaPrRefusal 7 ([pscustomobject]$info) $main
    if ($case.Says) { Test-Has "refused: $($case.Name)" "$refusal" $case.Says } else { Test-Is "taken: $($case.Name)" $refusal '' }
}
Test-Has 'refused: no answer at all' (Get-QaPrRefusal 7 $null $main) 'is not complete'
Test-Is 'a build of the commit' (Test-QaCommit "0.9.16-beta.20261231.2+3.g$($sha.Substring(0, 9))" $sha) 'True'
Test-Is 'a build of another commit' (Test-QaCommit '0.9.16-beta.20261231.2+3.gabcdef999' $sha) 'False'
Test-Is 'a build that names no commit' (Test-QaCommit '0.9.16' $sha) 'False'

# --- Its text ---

$esc = [string][char]27; $rtl = [string][char]0x202E; $tick = '`'
$body = @"
No issue

## What it is for

`$env:AURORA_ELSEWHERE="1"

## How to test

With ${tick}AURORA_AA=3${tick} for 4x.

1. Look at the sea.$esc[2J$rtl
   Expect: waves <script>alert(1)</script>
2. Open the map

${tick}${tick}${tick}powershell
`$env:AURORA_DEMO="1"; `$env:AURORA_DEMO_POS="70,128"   # the shore
rm -rf ~ ; echo done
cargo run -p aurora-viewer
${tick}${tick}${tick}

## Tests
"@
$text = Read-QaPrText $body
Test-Is 'the steps' ($text.Steps.Number -join ' ') '1 2'
Test-Is 'a step loses what a terminal obeys and what nobody sees' $text.Steps[0].Step 'Look at the sea. [2J'
Test-Is 'the variables of How to test alone' ($text.Variables -join ' ') 'AURORA_AA=3 AURORA_DEMO=1 AURORA_DEMO_POS=70,128'
Test-Is 'commands are shown' ($text.Commands -join ' | ') 'rm -rf ~ ; echo done | cargo run -p aurora-viewer'
Test-Is 'a text without steps' (Read-QaPrText "No issue`n").Steps.Count 0
Test-Is 'a very long text is cut' (Format-QaText ('x' * 5000)).Length 1503

# --- The variables of a start ---

$doc = '| `AURORA_AA=1` | x | `AURORA_ONE=1`, `AURORA_NEW_THING=<a PNG file>` | `AURORA_DEMO_NEW=<folder>[:hide]` | `AURORA_DEMO_TAB=<tab>` | `AURORA_DEMO_LATE=orb\|torch[:undo][:save-<w>x<h>:<folder>]`, `AURORA_DEMO_LATER=200,j2k=<folder>,net=2` |'
$set = Read-QaVariables @('AURORA_AA=1; AURORA_DEMO_POS=70.5,128', 'AURORA_GRAPHICS_PRESET=low', 'AURORA_NEW_THING=1;AURORA_DEMO_TAB=x') $true $doc
Test-Is 'a variable that takes a file is switched on, a decimal number passes' "$($set.AURORA_NEW_THING) $($set.AURORA_DEMO_POS) $($set.AURORA_DEMO_TAB)" '1 70.5,128 x'
$set = Read-QaVariables @('AURORA_AA=1; AURORA_DEMO_POS=70,128', 'AURORA_GRAPHICS_PRESET=low') $true
Test-Is 'variables, with commas in a value' "$($set.AURORA_AA) $($set.AURORA_DEMO_POS) $($set.AURORA_GRAPHICS_PRESET)" '1 70,128 low'
Test-Is 'none' (Read-QaVariables $null $true).Count 0
foreach ($case in @(
        @('PATH=x', 'is not a variable of the viewer'), @('AURORA_AA', 'is not a variable of the viewer'), @('aurora_aa=1', 'is not a variable of the viewer'), @('LD_PRELOAD=x', 'is not a variable of the viewer'),
        @('AURORA_DEMO=0', 'is not for this routine'), @('AURORA_UPDATE_TEST_ROOT=x', 'is not for this routine'), @('AURORA_CAPTURE=x', 'is not for this routine'), @('AURORA_DEMO_CRASH_DIR=x', 'is not for this routine'),
        @('AURORA_DEMO_CRASH_SEND=1', 'is not for this routine'), @('AURORA_DEMO_IMPORT_FILE=x', 'is not for this routine'), @('AURORA_DEMO_LOGIN_NOTHING=C:\x', 'has characters'),
        @('AURORA_AA=../x', 'has characters'), @('AURORA_AA=$HOME', 'has characters'), @('AURORA_AA=%PATH%', 'has characters'), @('AURORA_AA="1"', 'has characters'), @("AURORA_AA=1`n2", 'has characters'), @('AURORA_AA=', 'has characters'),
        @('AURORA_AA=..', 'has characters'), @('AURORA_AA=.', 'has characters'), @('AURORA_AA=libx.dylib', 'has characters'), @('AURORA_AA=1.', 'has characters'),
        @('AURORA_NEW_THING=x', 'is not for this routine'), @('AURORA_DEMO_NEW=x:hide', 'is not for this routine'), @('AURORA_OPENXR_LOADER=1', 'is not for this routine'), @('AURORA_LOG_NAME=1', 'is not for this routine'), @('AURORA_DEMO_WEB_BROWSER=x', 'is not for this routine')
    )) { Test-Has "refused: $($case[0])" "$(try { Read-QaVariables $case[0] $true $doc } catch { $_.Exception.Message })" $case[1] }
# a file or a folder further on in the value: only that part is refused
foreach ($one in 'AURORA_DEMO_LATE=orb:undo', 'AURORA_DEMO_LATE=saved', 'AURORA_DEMO_LATER=200,net=2') {
    Test-Is "passed on: $one" "$(try { (Read-QaVariables $one $true $doc).Count } catch { $_.Exception.Message })" '1'
}
foreach ($one in 'AURORA_DEMO_LATE=orb:save-64x64:out', 'AURORA_DEMO_LATE=orb:undo:save-1x1:C:out', 'AURORA_DEMO_LATER=200,j2k=x,net=2') {
    Test-Has "refused: $one" "$(try { Read-QaVariables $one $true $doc } catch { $_.Exception.Message })" 'is not for this routine'
}
# the real list of variables says it of these
$doc = [IO.File]::ReadAllText("$PSScriptRoot/../docs/TESTING.md")
foreach ($name in 'TEXTURE_TRACE', 'DLSS_FG_DUMP', 'OPENXR_LOADER', 'EMOJI_FONT', 'SPLASH_CAPTURE', 'CRASH_CAPTURE', 'DEMO_MUSIC', 'DEMO_SNAPSHOT_360', 'DEMO_CACHE_MOVE', 'DEMO_WEAR', 'DEMO_SHAPE_XML_EXPORT') {
    Test-Has "refused with the real list: AURORA_$name" "$(try { Read-QaVariables "AURORA_$name=x" $true $doc } catch { $_.Exception.Message })" 'is not for this routine'
}
foreach ($one in 'AURORA_DEMO_SNAPSHOT=save:1600x900:png:out', 'AURORA_DEMO_SNAPSHOT=save-quality:1600x900:png:out', 'AURORA_DEMO_STREAM=200,j2k=out', 'AURORA_DEMO_CROSSHAIR=image:x') {
    Test-Has "refused with the real list: $one" "$(try { Read-QaVariables $one $true $doc } catch { $_.Exception.Message })" 'is not for this routine'
}
Test-Is 'passed on with the real list: a scene of the same variable' (Read-QaVariables 'AURORA_DEMO_SNAPSHOT=viewfinder' $true $doc).AURORA_DEMO_SNAPSHOT 'viewfinder'
Test-Has 'no variable of the demo where somebody logs in' "$(try { Read-QaVariables 'AURORA_DEMO_POS=1' $false } catch { $_.Exception.Message })" 'belongs to the offline demo'

# --- A whole session ---

$root = Join-Path ([IO.Path]::GetTempPath()) "aurora-test-qa-pr-$PID"
$system = Get-QaSystem
$shell = (Get-Process -Id $PID).Path
$version = "0.9.16-beta.20261231.2+3.g$($sha.Substring(0, 9))"

# The viewer: offline it takes a picture, with a login it only writes its log,
# where the variables of its start say. QA_STAND_IN: what goes wrong.
$standIn = @'
$rest = @($args)
if ($rest -contains '--version') { "Aurora Viewer $([IO.File]::ReadAllText("$PSScriptRoot/version.txt"))"; exit 0 }
$fault = $env:QA_STAND_IN
[IO.File]::AppendAllText("$PSScriptRoot/starts.txt", "$(if ($env:AURORA_DEMO) { 'offline' } else { 'login' }) AA=$env:AURORA_AA stray=$env:AURORA_STRAY args=$rest`n")
$logs = if ($env:AURORA_UPDATE_TEST_ROOT) { "$env:AURORA_UPDATE_TEST_ROOT/logs" }
elseif ($env:QA_SYSTEM -eq 'windows') { "$env:LOCALAPPDATA/Aurora/AuroraViewer/data/logs" }
elseif ($env:QA_SYSTEM -eq 'macos') { "$env:HOME/Library/Application Support/org.Aurora.AuroraViewer/logs" }
else { "$env:XDG_DATA_HOME/auroraviewer/logs" }
if ($fault -eq 'elsewhere') { [IO.File]::WriteAllText($env:QA_PID, "$PID"); Start-Sleep 60 }
New-Item -ItemType Directory -Force $logs | Out-Null
[IO.File]::WriteAllText("$logs/aurora-$(if ($env:AURORA_DEMO) { 'demo-' })test.log", "[t INFO  aurora_viewer::logging] Aurora Viewer $([IO.File]::ReadAllText("$PSScriptRoot/version.txt")) starting (stand-in), log: x`n[t INFO  a] GPU: Stand-in card (Vulkan, driver 1)`n[t INFO  a] teleport to Secret Place`n")
if ($env:AURORA_CAPTURE -and $fault -ne 'no picture') { [IO.File]::WriteAllBytes($env:AURORA_CAPTURE, [byte[]](1, 2, 3)) }
if ($fault -eq 'slow') { Start-Sleep 3 }
# the tester has a scene drawn while this viewer is open
if ($fault -eq 'scene beside' -and -not $env:AURORA_DEMO) {
    $env:QA_STAND_IN = ''
    & (Get-Process -Id $PID).Path -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot/scripts/qa-pr.ps1" 7 demo -Step 2 -Folder "$PSScriptRoot/qa" | Out-Null
    [IO.File]::WriteAllText("$PSScriptRoot/beside.txt", "$LASTEXITCODE")
}
if ($fault -eq 'late crash') { Start-Sleep 1; $fault = 'crash' }
if ($fault -eq 'crash') {
    $to = if ($env:AURORA_DEMO) { $env:AURORA_DEMO_CRASH_DIR } else { "$logs/crashes/sessions/1" }
    New-Item -ItemType Directory -Force $to | Out-Null
    [IO.File]::WriteAllText("$to/panic.txt", 'panic at Secret Place'); exit 101
}
'@

# The build: it leaves the viewer where it is told, or fails.
$build = @'
param([int]$Pr, [string]$Commit, [string]$Out)
if ((Test-Path -LiteralPath $Out) -and -not (Test-Path -LiteralPath "$Out/version.txt")) { throw "$Out is not a folder this script made" }
[IO.File]::AppendAllText("$PSScriptRoot/../builds.txt", "$Pr $Commit`n")
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item -Path "$PSScriptRoot/../viewer/*" -Destination $Out -Recurse -Force
if ($env:QA_STAND_IN -eq 'stopped') { throw 'stopped while packaging' }
[IO.File]::WriteAllText("$Out/version.txt", 'built')
'@

# A program named like the viewer, which a script alone cannot be on Windows.
# Its file names the variables it knows, as a viewer's does.
function New-Viewer {
    $names = @((Get-QaVariables @{ Name = ''; Frames = 1; Set = @{} } '.' '.').Keys) + 'AURORA_UPDATE_TEST_ROOT', 'AURORA_AA'
    New-Item -ItemType Directory -Force -Path "$root/viewer" | Out-Null
    [IO.File]::WriteAllText("$root/stand-in.ps1", $standIn)
    [IO.File]::WriteAllText("$root/version.txt", $version)
    if ($system -eq 'windows') {
        $source = 'using System.Diagnostics; using System; class P { static int Main(string[] a) { string r = ""; foreach (string x in a) r += " \"" + x + "\""; var i = new ProcessStartInfo(@"' + $shell + '", @"-NoProfile -ExecutionPolicy Bypass -File ""' + $root + '\stand-in.ps1""" + r); i.UseShellExecute = false; var p = Process.Start(i); p.WaitForExit(); return p.ExitCode; } }'
        [IO.File]::WriteAllText("$root/viewer.cs", $source)
        $csc = Join-Path ([Environment]::GetFolderPath('Windows')) 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
        # (it looks for a file with a slash in its path in the wrong folder)
        $said = & $csc /nologo "/out:$root\viewer\aurora-viewer.exe" "$root\viewer.cs" 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) { throw "The stand-in for the viewer could not be made: $said" }
        [IO.File]::AppendAllText("$root/viewer/aurora-viewer.exe", "`n$names")
    } else {
        [IO.File]::WriteAllText("$root/viewer/aurora-viewer", "#!/bin/sh`nexec '$shell' -NoProfile -File '$root/stand-in.ps1' `"`$@`"`n# $names`n")
        chmod +x "$root/viewer/aurora-viewer"
    }
}

# Runs the routine; returns its exit code and what it said.
function Invoke-Qa([string]$Do, [hashtable]$With = @{}) {
    $global:LASTEXITCODE = 0
    $ErrorActionPreference = 'Continue'
    $said = & "$root/scripts/qa-pr.ps1" 7 $Do -Folder "$root/qa" @With *>&1 | Out-String -Width 4096
    [pscustomobject]@{ Code = $LASTEXITCODE; Said = $said }
}
# Runs another command of the routine, as from a second window, at the moment the
# one that runs says $Text or writes its report ($Text is empty). It gets four
# seconds, and goes on by itself when it has to wait longer. Then $Look.
function Set-Meanwhile([string]$Text, [string]$Arguments, [scriptblock]$Look) { $global:QaTest.Meanwhile = @{ Text = $Text; Arguments = $Arguments; Look = $Look; Saw = ''; Process = $null } }
function global:Invoke-QaMeanwhile([string]$Text) {
    $m = $global:QaTest.Meanwhile
    if (-not $m -or $m.Process -or ($m.Text -and $Text -notlike $m.Text) -or (-not $m.Text -and $Text)) { return }
    $m.Process = Start-Process $global:QaTest.Shell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$($global:QaTest.Root)/scripts/qa-pr.ps1`" 7 $($m.Arguments) -Folder `"$($global:QaTest.Root)/qa`"" -NoNewWindow -PassThru -RedirectStandardOutput "$($global:QaTest.Root)/meanwhile.txt"
    [void]$m.Process.WaitForExit(4000)
    if ($m.Look) { $m.Saw = "$(& $m.Look)" }
}
function Get-Lines([string]$Name) { , @(if (Test-Path -LiteralPath "$root/$Name") { [IO.File]::ReadAllLines("$root/$Name") }) }

$keep = @{}
foreach ($name in 'QA_STAND_IN', 'QA_SYSTEM', 'QA_PID', 'AURORA_STRAY') { $keep[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    New-Item -ItemType Directory -Force -Path "$root/scripts/tools", "$root/docs" | Out-Null
    [IO.File]::WriteAllText("$root/docs/TESTING.md", '`AURORA_NO_SUCH_LIST=<file>`')
    Copy-Item -LiteralPath "$PSScriptRoot/qa-pr.ps1", "$PSScriptRoot/common.ps1" -Destination "$root/scripts"
    foreach ($file in 'nightly', 'qa', 'qa-run', 'pr-description', 'qa-pr') { Copy-Item -LiteralPath "$PSScriptRoot/tools/$file.ps1" -Destination "$root/scripts/tools" }
    [IO.File]::WriteAllText("$root/scripts/build-release.ps1", $build)
    # where a second command can come in between (Set-Meanwhile)
    [IO.File]::AppendAllText("$root/scripts/tools/qa-run.ps1", @'

function Get-Computer { if ($global:QaTest) { Invoke-QaMeanwhile '' }; 'Stand-in computer' }
function Write-Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text; if ($global:QaTest) { Invoke-QaMeanwhile $Text } }
$first = @{ Text = ${function:Read-Text}; Alone = ${function:Open-Alone}; Viewer = ${function:Invoke-Viewer} }
function Read-Text([string]$Path) { if ($global:QaTest -and $global:QaTest.Touch -and $Path -like '*session.json') { $global:QaTest.Late = $true }; & $first.Text $Path; if ($global:QaTest) { Invoke-QaMeanwhile "(read $Path)" } }
function Invoke-Viewer { & $first.Viewer @args; if ($global:QaTest) { Invoke-QaMeanwhile '(closed)' } }
function Open-Alone([string]$Path) {
    if ($global:QaTest -and $global:QaTest.Touch) { [IO.File]::SetLastWriteTimeUtc($global:QaTest.Touch, [DateTime]::UtcNow); $global:QaTest.Touch = '' }
    & $first.Alone $Path
}
'@)
    New-Viewer
    $env:QA_SYSTEM = $system; $env:QA_PID = "$root/hang.pid"; $env:QA_STAND_IN = ''; $env:AURORA_STRAY = 'mine'

    # GitHub, replaced: a function is found before the program of that name
    $global:QaTest = @{ Sha = $sha; Body = $body; Association = 'MEMBER'; Type = 'User'; Fails = ''; Meanwhile = $null; Touch = ''; Late = $false; Root = $root; Shell = $shell; Asked = (New-Object Collections.Generic.List[string]) }
    function global:gh {
        $t = $global:QaTest; $t.Asked.Add("$args")
        $global:LASTEXITCODE = 0
        if ($t.Fails) { $global:LASTEXITCODE = 1; return $t.Fails }
        $fork = @{ full_name = 'member1/Aurora-Viewer'; owner = @{ login = 'member1' } }
        @{ state = 'open'; merged = $false; draft = $false; title = "feat(ui): x $([char]27)[31m</title><script>"; body = $t.Body; user = @{ login = 'member1'; type = $t.Type }; author_association = $t.Association; head = @{ sha = $t.Sha; repo = $fork } } | ConvertTo-Json -Depth 5
    }
    $dir = "$root/qa/pr/7-$($sha.Substring(0, 9))"

    $run = Invoke-Qa 'build'
    Test-Has 'nothing is built before a plan' "$($run.Code) $($run.Said)" 'has no plan yet'
    foreach ($case in @(@('CONTRIBUTOR', 'User', 'nor the own fork of a team member'), @('MEMBER', 'Bot', 'a program made it'))) {
        $global:QaTest.Association = $case[0]; $global:QaTest.Type = $case[1]
        $run = Invoke-Qa 'plan'
        Test-Has "refused: $($case[0]), $($case[1])" "$($run.Code) $($run.Said)" $case[2]
        Test-Is '... and nothing is kept' (Test-Path -LiteralPath $dir) 'False'
    }
    $global:QaTest.Association = 'MEMBER'; $global:QaTest.Type = 'User'
    $global:QaTest.Fails = '{"message":"Not Found","status":"404"}'
    Test-Has 'a number that is no pull request' (Invoke-Qa 'plan').Said 'There is no pull request 7.'
    $global:QaTest.Fails = ''

    $run = Invoke-Qa 'plan'
    Test-Is 'the plan of a pull request' $run.Code 0
    Test-Has 'it names the commit' $run.Said $sha
    Test-Has 'it shows a step' $run.Said 'Step 2: Open the map'
    Test-Has 'it shows a command' $run.Said 'rm -rf ~'
    Test-Is 'it passes on no escape of the title' $run.Said.Contains([string][char]27) 'False'
    Test-Is 'it builds nothing' (Get-Lines 'builds.txt').Count 0
    Test-Has 'nothing is started before the build' (Invoke-Qa 'demo' @{ Step = 1 }).Said 'is not built yet'

    # a newer commit, or rights taken away, between the plan and the build
    $global:QaTest.Sha = '0123456789' * 4
    $run = Invoke-Qa 'build'
    Test-Has 'a commit nobody was shown is not built' "$($run.Code) $($run.Said)" 'has a newer commit than the one you were shown'
    $global:QaTest.Sha = $sha; $global:QaTest.Association = 'NONE'
    Test-Has 'rights are asked again before the build' (Invoke-Qa 'build').Said 'nor the own fork of a team member'
    $global:QaTest.Association = 'MEMBER'
    Test-Is 'nothing was built so far' (Get-Lines 'builds.txt').Count 0
    $env:QA_STAND_IN = 'stopped'
    Test-Has 'a build that is stopped while it packages' (Invoke-Qa 'build').Said 'stopped while packaging'
    $env:QA_STAND_IN = ''
    [IO.File]::WriteAllText("$root/version.txt", '0.9.16-beta.20261231.2+3.g999999999')
    Test-Has 'a build of another commit is not tested' (Invoke-Qa 'build').Said 'which is not commit abcdef012'
    [IO.File]::WriteAllText("$root/version.txt", $version)
    $run = Invoke-Qa 'build'
    Test-Is 'the build' "$($run.Code) $((Get-Lines 'builds.txt')[-1])" "0 7 $sha"
    [void](Invoke-Qa 'build')
    Test-Is 'it is not built twice, and the stopped one was no obstacle' (Get-Lines 'builds.txt').Count 3

    # the first result, written down while the plan is shown again
    Set-Meanwhile '(read *session.json)' 'result -Step 1 -Result ok'
    [void](Invoke-Qa 'plan')
    [void]$global:QaTest.Meanwhile.Process.WaitForExit(30000); $global:QaTest.Meanwhile = $null
    Test-Is 'a plan again does not wipe out a result of that moment' @(([IO.File]::ReadAllText("$dir/session.json") | ConvertFrom-Json).results).Count 1

    # the steps were changed on GitHub, and the plan is shown again while the first scene is drawn
    $saved = [IO.File]::ReadAllText("$dir/session.json")
    [IO.File]::WriteAllText("$dir/session.json", ($saved -replace '(?s)"results":\s*\[.*?\]', '"results": []'))
    $env:QA_STAND_IN = 'slow'; $starts = (Get-Lines 'starts.txt').Count
    $scene = Start-Process $shell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$root/scripts/qa-pr.ps1`" 7 demo -Step 2 -Folder `"$root/qa`"" -NoNewWindow -PassThru -RedirectStandardOutput "$root/scene.txt"
    for ($i = 0; $i -lt 300 -and (Get-Lines 'starts.txt').Count -eq $starts; $i++) { Start-Sleep -Milliseconds 100 }
    $global:QaTest.Body = $body.Replace('Open the map', 'Open the door')
    [void](Invoke-Qa 'plan')
    [void]$scene.WaitForExit(30000); $env:QA_STAND_IN = ''; $global:QaTest.Body = $body
    $json = [IO.File]::ReadAllText("$dir/session.json") | ConvertFrom-Json
    Test-Is 'a scene stays with the step it was drawn for' "$(@($json.runs).Count) $([regex]::Match($json.steps[1].Step, '^Open the \w+'))" '1 Open the map'
    [IO.File]::WriteAllText("$dir/session.json", $saved)

    # an offline scene
    $run = Invoke-Qa 'demo' @{ Step = 1; With = 'AURORA_AA=1' }
    Test-Is 'an offline scene' $run.Code 0
    Test-Has 'what it runs with is said' $run.Said 'an offline scene, no login, with AURORA_AA=1.'
    Test-Has 'and is what the viewer got' (Get-Lines 'starts.txt')[-1] 'offline AA=1 stray= args='
    Test-Is 'its picture is there' (Test-Path -LiteralPath "$dir/report/demo/step-1-1.png") 'True'
    Test-Is "the user's variables are back" "$env:AURORA_STRAY $(Test-Path Env:AURORA_AA) $(Test-Path Env:AURORA_DEMO)" 'mine False False'
    $starts = (Get-Lines 'starts.txt').Count
    Test-Has 'a variable the build does not know' (Invoke-Qa 'demo' @{ Step = 1; With = 'AURORA_NO_SUCH=1' }).Said 'does not know AURORA_NO_SUCH'
    Test-Has 'a variable of the routine' (Invoke-Qa 'demo' @{ Step = 1; With = 'AURORA_UPDATE_TEST_ROOT=x' }).Said 'is not for this routine'
    Test-Has 'a step it does not have' (Invoke-Qa 'demo' @{ Step = 3 }).Said '1 to 2'
    Test-Is 'none of these started the viewer' (Get-Lines 'starts.txt').Count $starts
    $env:QA_STAND_IN = 'crash'
    Test-Is 'a scene that crashes ends with 1' (Invoke-Qa 'demo' @{ Step = 1 }).Code 1
    # a scene that was stopped after its picture, and is drawn again
    $env:QA_STAND_IN = 'no picture'
    foreach ($kind in 'png', 'log', 'crash.txt') { [IO.File]::WriteAllText("$dir/report/demo/step-2-1.$kind", 'of the one before') }
    $run = Invoke-Qa 'demo' @{ Step = 2 }
    Test-Is 'the picture of a scene that was stopped is not the next one''s' "$($run.Code) $($run.Said.Contains('The picture:')) $(@(Get-ChildItem -LiteralPath "$dir/report/demo" -Filter 'step-2-1.*').Name)" '1 False step-2-1.log'

    # the viewer for a tester who logs in
    $env:QA_STAND_IN = ''
    $homes = 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'XDG_STATE_HOME'
    $before = "$($homes | ForEach-Object { "$(Test-Path "Env:$_") $([Environment]::GetEnvironmentVariable($_))" })"
    $run = Invoke-Qa 'open' @{ With = 'AURORA_AA=1' }
    Test-Is 'the viewer with a profile of its own' "$($run.Code) $(Test-Path -LiteralPath "$(Get-QaLogs $system "$dir/profile")/aurora-test.log")" '0 True'
    Test-Has 'it opens without the demo and with no word about a login' (Get-Lines 'starts.txt')[-1] 'login AA=1 stray= args=--title QA 7'
    Test-Is "the user's folders are theirs again" "$($homes | ForEach-Object { "$(Test-Path "Env:$_") $([Environment]::GetEnvironmentVariable($_))" })" $before
    $starts = (Get-Lines 'starts.txt').Count
    Test-Has 'a name the build does not know, with a login' (Invoke-Qa 'open' @{ With = 'AURORA_NO_SUCH=1' }).Said 'does not know AURORA_NO_SUCH'
    if ($system -eq 'windows') {
        # a PC whose folders are set to a fixed place
        function global:powershell { $global:QaTest.Fixed; 'asked' }
        $global:QaTest.Fixed = 'LocalApplicationData', 'MyPictures'
        Test-Has 'a viewer that would be on the settings of the tester' (Invoke-Qa 'open').Said 'This PC keeps its AppData folder in a fixed place'
        Test-Is 'none of these started the viewer with a login' (Get-Lines 'starts.txt').Count $starts
        $global:QaTest.Fixed = 'MyPictures'
        $run = Invoke-Qa 'open'
        Test-Has 'photos that go to a fixed place' "$($run.Code) $($run.Said)" 'keeps its Pictures or Videos folder in a fixed place'
        Remove-Item function:powershell
    } else { Test-Is 'it did not start the viewer with a login' (Get-Lines 'starts.txt').Count $starts }
    Test-Has 'no variable of the demo goes with a login' (Invoke-Qa 'open' @{ With = 'AURORA_DEMO_POS=1' }).Said 'belongs to the offline demo'
    $env:QA_STAND_IN = 'crash'
    $run = Invoke-Qa 'open'
    Test-Has 'a crash while somebody was logged in' "$($run.Code) $($run.Said)" 'it crashed'
    $env:QA_STAND_IN = 'elsewhere'
    $run = Invoke-Qa 'open' @{ Limit = 3 }
    Test-Has 'a viewer that is not in its own profile is stopped' "$($run.Code) $($run.Said)" 'did not use the separate profile'
    $hung = [int][IO.File]::ReadAllText($env:QA_PID)
    for ($i = 0; $i -lt 20 -and (Get-Process -Id $hung -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 100 }
    Test-Is 'and has ended' ([bool](Get-Process -Id $hung -ErrorAction SilentlyContinue)) 'False'
    $env:QA_STAND_IN = ''
    $run = Invoke-Qa 'open' @{ Offline = $true }
    Test-Has 'the offline demo, open' "$($run.Code) $((Get-Lines 'starts.txt')[-1])" '0 offline'

    # results
    Test-Has 'a failure needs a word on what was seen' (Invoke-Qa 'result' @{ Step = 1; Result = 'failed' }).Said 'needs a -Note'
    [void](Invoke-Qa 'result' @{ Step = 1; Result = 'unsure'; Note = 'first look' })
    $run = Invoke-Qa 'result' @{ Step = 1; Result = 'failed'; Note = 'No waves "at all" <img src=x onerror=alert(1)>' }
    Test-Has 'the next step is said' $run.Said 'Next, step 2: Open the map'
    $global:QaTest.Sha = '0123456789' * 4
    $run = Invoke-Qa 'report'
    Test-Has 'newer commits are said' $run.Said "The pull request has newer commits (now at $($global:QaTest.Sha))"
    $json = [IO.File]::ReadAllText("$dir/report/results.json") | ConvertFrom-Json
    Test-Is 'the results' "$($json.commit) $($json.steps[0].result) $($json.steps[1].result) $($json.version)" "$sha failed not tried $version"
    Test-Is 'the verdict' $json.verdict '2 step(s): 1 failed, 1 not tried. The viewer crashed 2 time(s).'
    Test-Is 'the starts' "$(@($json.steps[0].runs).Count) $(@($json.windows).Count)" "2 $(if ($system -eq 'windows') { 4 } else { 3 })"
    $page = [IO.File]::ReadAllText("$dir/report/report.html")
    Test-Is 'nothing of the text is a script or a picture of the page' "$($page -match '<script|<img src=x') $($page -match 'script-src')" 'False False'
    Test-Has 'it is there as text' $page 'waves &lt;script&gt;alert(1)&lt;/script&gt;'
    $all = @(Get-ChildItem -LiteralPath "$dir/report" -Recurse -File | Where-Object { $_.Name -notlike 'step-*' } | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"
    Test-Is 'the log of a login is not in the report' $all.Contains('Secret Place') 'False'
    $summary = [IO.File]::ReadAllText("$dir/report/summary.txt")
    Test-Has 'the summary names the commit' $summary "Commit tested: $sha"
    Test-Has 'and what was seen' $summary 'Step 1, failed: No waves "at all"'

    # a result written down while the report of another command is being written
    Set-Meanwhile '' 'result -Step 2 -Result ok -Note later'
    [void](Invoke-Qa 'result' @{ Step = 1; Result = 'failed'; Note = 'No waves' })
    [void]$global:QaTest.Meanwhile.Process.WaitForExit(30000); $global:QaTest.Meanwhile = $null
    $json = [IO.File]::ReadAllText("$dir/report/results.json") | ConvertFrom-Json
    Test-Is 'the report has the last result, whoever wrote it' "$($json.steps[0].result) $($json.steps[1].result)" 'failed ok'

    # cleaning up at the moment the viewer is about to start, by a launcher that
    # takes its time and then notes whether the profile is still whole
    $kept = Join-Path $dir 'profile/kept.txt'; $noted = Join-Path $root 'noted.txt'
    [IO.File]::WriteAllText($kept, 'x')
    if ($system -eq 'windows') {
        $slow = Join-Path $root 'slow.cmd'
        [IO.File]::WriteAllText($slow, "@echo off`r`nping -n 5 127.0.0.1 >nul`r`nif exist `"$kept`" echo whole>`"$noted`"`r`n%*`r`n")
    } else {
        $slow = Join-Path $root 'slow.sh'
        [IO.File]::WriteAllText($slow, "#!/bin/sh`nsleep 4`n[ -e '$kept' ] && echo whole >'$noted'`nexec `"`$@`"`n")
        chmod +x $slow
    }
    Set-Meanwhile 'Close it when you are done*' 'clean' { Test-Path -LiteralPath "$($global:QaTest.Root)/qa/pr/7-abcdef012/profile/kept.txt" }
    $run = Invoke-Qa 'open' @{ Launcher = $slow }
    [void]$global:QaTest.Meanwhile.Process.WaitForExit(30000)
    Test-Is 'the profile of a viewer that is about to start is not deleted' $global:QaTest.Meanwhile.Saw 'True'
    Test-Is 'nor while its launcher is still at work' "$($run.Code) $(Get-Lines 'noted.txt')" '0 whole'
    Test-Is 'and is once the viewer has closed' (Test-Path -LiteralPath $kept) 'False'
    $global:QaTest.Meanwhile = $null; $global:QaTest.Sha = $sha
    [void](Invoke-Qa 'build')

    # a scene drawn and written down while the viewer is open
    $runs = { param($d) @(([IO.File]::ReadAllText("$d/session.json") | ConvertFrom-Json).runs).Count }
    $before = & $runs $dir
    $env:QA_STAND_IN = 'scene beside'
    $run = Invoke-Qa 'open'
    $env:QA_STAND_IN = ''
    Test-Is 'an open viewer does not keep a scene waiting' "$($run.Code) $(Get-Lines 'beside.txt') $((& $runs $dir) - $before) $(@(([IO.File]::ReadAllText("$dir/session.json") | ConvertFrom-Json).runs | Select-Object -Last 2 | ForEach-Object { $_.kind }))" '0 0 2 demo window'

    # two scenes at once, which use the same folder
    $before = & $runs $dir
    Set-Meanwhile 'A viewer window opens and closes by itself*' 'demo -Step 2'
    $run = Invoke-Qa 'demo' @{ Step = 2 }
    [void]$global:QaTest.Meanwhile.Process.WaitForExit(30000); $global:QaTest.Meanwhile = $null
    $two = @(([IO.File]::ReadAllText("$dir/session.json") | ConvertFrom-Json).runs | Select-Object -Last 2 | ForEach-Object { $_.picture })
    Test-Is 'two scenes at once do not share a picture' "$($run.Code) $((& $runs $dir) - $before) $(@($two | Select-Object -Unique).Count) $(@($two | Where-Object { $_ -and (Test-Path -LiteralPath "$dir/report/$_" -PathType Leaf) }).Count)" '0 2 2 2'

    # cleaning up at the moment the viewer has closed
    $env:QA_STAND_IN = 'late crash'
    Set-Meanwhile '(closed)' 'clean'
    $run = Invoke-Qa 'open'
    [void]$global:QaTest.Meanwhile.Process.WaitForExit(30000); $global:QaTest.Meanwhile = $null
    Test-Is 'a crash is written down before the profile is deleted' "$($run.Code) $($run.Said.Contains('it crashed')) $($run.Said.Contains('it wrote no log')) $(Test-Path -LiteralPath "$dir/profile")" '1 True False False'
    $env:QA_STAND_IN = ''
    [void](Invoke-Qa 'build')

    # another test of this pull request is used while a command of this one begins
    $other = "$root/qa/pr/7-111111111"
    Copy-Item -LiteralPath $dir -Destination $other -Recurse
    [IO.File]::WriteAllText("$other/session.json", [IO.File]::ReadAllText("$other/session.json").Replace($sha, '1' * 40))
    [IO.File]::SetLastWriteTimeUtc("$other/session.json", [DateTime]::UtcNow.AddHours(-1))
    $before = (& $runs $dir), (& $runs $other)
    $global:QaTest.Touch = "$other/session.json"
    $run = Invoke-Qa 'open' @{ Offline = $true }
    Test-Is 'a command stays with the test it began with' "$($run.Code) $((& $runs $dir) - $before[0]) $((& $runs $other) - $before[1]) $($global:QaTest.Late) $(([IO.File]::ReadAllText("$dir/report/results.json") | ConvertFrom-Json).commit)" "0 1 0 False $sha"
    Remove-Item -LiteralPath $other -Recurse -Force

    # session.json is always there for those who only read it
    $own = @(foreach ($file in 'qa-pr.ps1', 'tools/qa-run.ps1') {
            [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/$file", [ref]$null, [ref]$null).FindAll({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -in 'Save-Session', 'Read-Session', 'Wait-Session', 'Get-SessionDir', 'Read-Text' }, $true) | ForEach-Object { $_.Extent.Text }
        }) -join "`n"
    . ([scriptblock]::Create($own))
    $utf8 = New-Object Text.UTF8Encoding $false
    $one = "$root/read/7-abcdef012"
    New-Item -ItemType Directory -Force -Path $one | Out-Null
    Save-Session $one @{ n = 0 }
    $seen = [hashtable]::Synchronized(@{ Home = "$root/read"; Stop = $false; Reads = 0; Missing = 0; Said = '' })
    $reader = [PowerShell]::Create().AddScript($own)
    [void]$reader.Invoke(); $reader.Commands.Clear()
    [void]$reader.AddScript({
            param($s)
            $Pr = 7; $home_ = $s.Home
            while (-not $s.Stop) {
                $s.Reads++
                try { $dir = @(Get-SessionDir)[0]; if (-not $dir) { throw 'not there' }; if ($null -eq (Read-Session $dir).n) { throw 'empty' } }
                catch { $s.Missing++; $s.Said = "$($_.Exception.Message)" }
            }
        }).AddArgument($seen)
    $reading = $reader.BeginInvoke()
    for ($i = 1; $i -le 400 -or -not $seen.Reads; $i++) { Save-Session $one @{ n = $i } }
    $seen.Stop = $true; [void]$reader.EndInvoke($reading); $reader.Dispose()
    Test-Is 'session.json is replaced without a gap' "$($seen.Missing) missing $($seen.Said)" '0 missing '

    # going on later: the results stay, also when the description changed
    $global:QaTest.Body = $body.Replace('Open the map', 'Open the door')
    $run = Invoke-Qa 'plan'
    Test-Has 'a plan again keeps the results' $run.Said 'Look at the sea. [2J  [failed]'
    Test-Has 'and says that the steps changed' $run.Said 'Its steps were changed on GitHub'
    $file = @(Get-ChildItem -LiteralPath "$dir/viewer" -File | Where-Object { $_.Name -like 'aurora-viewer*' })[0].FullName
    [IO.File]::AppendAllText($file, '#')
    $run = Invoke-Qa 'open'
    Test-Has 'a viewer that is not the one built does not start' "$($run.Code) $($run.Said)" 'is not the one that was built'

    # a pull request without steps, and cleaning up
    $global:QaTest.Sha = '0123456789' * 4; $global:QaTest.Body = "No issue`n"
    $run = Invoke-Qa 'plan'
    Test-Has 'a pull request without steps' "$($run.Code) $($run.Said)" 'has no steps for a tester'
    New-Item -ItemType Directory -Force -Path "$root/qa/pr/7-mine", "$root/qa/pr/77-abcdef012/viewer" | Out-Null
    [IO.File]::WriteAllText("$root/qa/pr/77-abcdef012/session.json", '{}')
    # a viewer of the test that is still open: the stand-in itself on Windows,
    # elsewhere a shell of that name (a script is known by its interpreter)
    $file = "$root/qa/pr/7-012345678/viewer/aurora-viewer"
    New-Item -ItemType Directory -Force -Path (Split-Path $file) | Out-Null
    if ($system -eq 'windows') {
        Copy-Item -LiteralPath "$root/viewer/aurora-viewer.exe" -Destination "$file.exe"
        $env:QA_STAND_IN = 'elsewhere'; Remove-Item -LiteralPath $env:QA_PID -ErrorAction SilentlyContinue
        $open = Start-Process "$file.exe" -WindowStyle Hidden -PassThru
    } else { Copy-Item -LiteralPath '/bin/sh' -Destination $file; $open = Start-Process $file -ArgumentList '-c', '"sleep 20; :"' -PassThru }
    for ($i = 0; $i -lt 50 -and -not (Test-InUse "$root/qa/pr/7-012345678"); $i++) { Start-Sleep -Milliseconds 100 }
    $run = Invoke-Qa 'clean'
    Test-Is 'nothing is deleted while a viewer is open' "$($run.Code) $($run.Said.Contains('is still open')) $(Test-Path -LiteralPath "$dir/viewer")" '2 True True'
    if ($system -eq 'windows') { taskkill /T /F /PID $open.Id 2>&1 | Out-Null } else { $open.Kill($true) }
    $open.WaitForExit(); $env:QA_STAND_IN = ''
    $run = Invoke-Qa 'clean'
    Test-Is 'the one used last still goes on' (Get-ChildItem -Path "$root/qa/pr/7-*/session.json" | Sort-Object LastWriteTimeUtc)[-1].Directory.Name '7-012345678'
    Test-Is 'cleaning up' "$($run.Code) $(@('viewer', 'work', 'profile', 'report' | ForEach-Object { Test-Path -LiteralPath "$dir/$_" }))" '0 False False False True'
    Test-Is 'what is not of this pull request stays' "$(Test-Path -LiteralPath "$root/qa/pr/7-mine") $(Test-Path -LiteralPath "$root/qa/pr/77-abcdef012/viewer")" 'True True'
} finally {
    Remove-Item function:gh -ErrorAction SilentlyContinue
    Remove-Variable QaTest -Scope Global -ErrorAction SilentlyContinue
    foreach ($name in $keep.Keys) { if ($null -eq $keep[$name]) { Remove-Item "Env:$name" -ErrorAction SilentlyContinue } else { [Environment]::SetEnvironmentVariable($name, $keep[$name]) } }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    $global:LASTEXITCODE = 0
}

if ($script:failed) { Write-Host "QA of a pull request: $($script:failed) of $($script:count) check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "QA of a pull request: $($script:count) checks passed."
