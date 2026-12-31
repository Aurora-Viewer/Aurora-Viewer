<#
.SYNOPSIS
    Tests the PR round of the QA routine (scripts/qa-pr.ps1, rules in
    scripts/tools/qa-pr.ps1): whose pull requests are taken, what is made of
    their text, then a whole session with stand-ins for GitHub, the build and
    the viewer. Nothing leaves the PC, nothing is built, no window opens.
#>
$ErrorActionPreference = 'Stop'
foreach ($file in 'nightly', 'qa', 'pr-description', 'pr-slots', 'qa-pr') { . "$PSScriptRoot/tools/$file.ps1" }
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
# fields are those of a member's own fork, open, with write access.
foreach ($case in @(
        @{ Name = 'a member, own fork'; Says = '' }
        @{ Name = 'a member, a branch of the repository'; Says = ''; repo = $main; owner = 'Aurora-Viewer' }
        @{ Name = 'an admin'; Says = ''; Permission = 'admin' }
        @{ Name = 'an outside author'; Says = 'has no write access'; Permission = 'read' }
        @{ Name = 'an outside author without any right'; Says = 'has no write access'; Permission = 'none' }
        @{ Name = 'triage rights are not write access'; Says = 'has no write access'; Permission = 'triage' }
        @{ Name = 'an outside author on a branch of the repository'; Says = 'has no write access'; Permission = 'read'; repo = $main; owner = 'Aurora-Viewer' }
        @{ Name = 'a member, on the fork of someone else'; Says = 'belongs neither to the team nor to its author'; repo = 'someone/Aurora-Viewer'; owner = 'someone' }
        @{ Name = 'a repository with a name like ours'; Says = 'belongs neither to the team nor to its author'; repo = 'Aurora-Viewer/Aurora-Viewer-x'; owner = 'Aurora-Viewer' }
        @{ Name = 'Dependabot, a branch of the repository'; Says = 'a program made it'; author = 'dependabot[bot]'; type = 'Bot'; repo = $main; owner = 'Aurora-Viewer' }
        @{ Name = 'no kind of account given'; Says = 'a program made it'; type = '' }
        @{ Name = 'the fork is gone'; Says = 'its branch is gone'; repo = ''; owner = '' }
        @{ Name = 'merged'; Says = 'it is merged'; state = 'closed'; merged = $true }
        @{ Name = 'closed'; Says = 'it is closed'; state = 'closed' }
        @{ Name = 'no commit'; Says = 'is not complete'; sha = '' }
        @{ Name = 'a commit that is none'; Says = 'is not complete'; sha = 'main' }
        @{ Name = 'no author'; Says = 'is not complete'; author = '' }
        @{ Name = 'a tester who may not ask'; Says = 'does not let your account ask'; Status = '403'; Permission = '' }
        @{ Name = 'no answer about the author'; Says = 'did not say'; Status = ''; Permission = '' }
        @{ Name = 'a right without an answer'; Says = 'did not say'; Status = '500'; Permission = 'admin' }
    )) {
    $info = @{ state = 'open'; merged = $false; author = 'member1'; type = 'User'; sha = $sha; repo = 'Member1/Aurora-Viewer'; owner = 'Member1' }
    foreach ($key in @($info.Keys)) { if ($case.ContainsKey($key)) { $info[$key] = $case[$key] } }
    $access = [pscustomobject]@{ Status = $(if ($case.ContainsKey('Status')) { $case.Status } else { '200' }); Permission = $(if ($case.ContainsKey('Permission')) { $case.Permission } else { 'write' }) }
    $refusal = Get-QaPrRefusal 7 ([pscustomobject]$info) $access $main
    if ($case.Says) { Test-Has "refused: $($case.Name)" "$refusal" $case.Says } else { Test-Is "taken: $($case.Name)" $refusal '' }
}
Test-Has 'refused: no answer at all' (Get-QaPrRefusal 7 $null $null $main) 'is not complete'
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

$set = Read-QaVariables @('AURORA_AA=1; AURORA_DEMO_POS=70,128', 'AURORA_GRAPHICS_PRESET=low') $true
Test-Is 'variables, with commas in a value' "$($set.AURORA_AA) $($set.AURORA_DEMO_POS) $($set.AURORA_GRAPHICS_PRESET)" '1 70,128 low'
Test-Is 'none' (Read-QaVariables $null $true).Count 0
foreach ($case in @(
        @('PATH=x', 'is not a variable of the viewer'), @('AURORA_AA', 'is not a variable of the viewer'), @('aurora_aa=1', 'is not a variable of the viewer'), @('LD_PRELOAD=x', 'is not a variable of the viewer'),
        @('AURORA_DEMO=0', 'is not for this routine'), @('AURORA_UPDATE_TEST_ROOT=x', 'is not for this routine'), @('AURORA_CAPTURE=x', 'is not for this routine'), @('AURORA_DEMO_CRASH_DIR=x', 'is not for this routine'),
        @('AURORA_DEMO_CRASH_SEND=1', 'is not for this routine'), @('AURORA_DEMO_IMPORT_FILE=x', 'is not for this routine'), @('AURORA_DEMO_LOGIN_NOTHING=C:\x', 'has characters'),
        @('AURORA_AA=../x', 'has characters'), @('AURORA_AA=$HOME', 'has characters'), @('AURORA_AA=%PATH%', 'has characters'), @('AURORA_AA="1"', 'has characters'), @("AURORA_AA=1`n2", 'has characters'), @('AURORA_AA=', 'has characters')
    )) { Test-Has "refused: $($case[0])" "$(try { Read-QaVariables $case[0] $true } catch { $_.Exception.Message })" $case[1] }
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
if ($env:AURORA_CAPTURE) { [IO.File]::WriteAllBytes($env:AURORA_CAPTURE, [byte[]](1, 2, 3)) }
if ($fault -eq 'crash') {
    $to = if ($env:AURORA_DEMO) { $env:AURORA_DEMO_CRASH_DIR } else { "$logs/crashes/sessions/1" }
    New-Item -ItemType Directory -Force $to | Out-Null
    [IO.File]::WriteAllText("$to/panic.txt", 'panic at Secret Place'); exit 101
}
'@

# The build: it leaves the viewer where it is told, or fails.
$build = @'
param([int]$Pr, [string]$Commit, [string]$Out)
[IO.File]::AppendAllText("$PSScriptRoot/../builds.txt", "$Pr $Commit`n")
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item -Path "$PSScriptRoot/../viewer/*" -Destination $Out -Recurse -Force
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
        $said = & $csc /nologo "/out:$root/viewer/aurora-viewer.exe" "$root/viewer.cs" 2>&1 | Out-String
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
function Get-Lines([string]$Name) { , @(if (Test-Path -LiteralPath "$root/$Name") { [IO.File]::ReadAllLines("$root/$Name") }) }

$keep = @{}
foreach ($name in 'QA_STAND_IN', 'QA_SYSTEM', 'QA_PID', 'AURORA_STRAY') { $keep[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    New-Item -ItemType Directory -Force -Path "$root/scripts/tools" | Out-Null
    Copy-Item -LiteralPath "$PSScriptRoot/qa-pr.ps1", "$PSScriptRoot/common.ps1" -Destination "$root/scripts"
    foreach ($file in 'nightly', 'qa', 'qa-run', 'pr-description', 'pr-slots', 'qa-pr') { Copy-Item -LiteralPath "$PSScriptRoot/tools/$file.ps1" -Destination "$root/scripts/tools" }
    [IO.File]::WriteAllText("$root/scripts/build-release.ps1", $build)
    New-Viewer
    $env:QA_SYSTEM = $system; $env:QA_PID = "$root/hang.pid"; $env:QA_STAND_IN = ''; $env:AURORA_STRAY = 'mine'

    # GitHub, replaced: a function is found before the program of that name
    $global:QaTest = @{ Sha = $sha; Body = $body; Permission = '{"permission":"write"}'; Fails = ''; Asked = (New-Object Collections.Generic.List[string]) }
    function global:gh {
        $t = $global:QaTest; $t.Asked.Add("$args")
        $global:LASTEXITCODE = 0
        if ("$args" -like '*/permission') { if ($t.Permission -match '"status"') { $global:LASTEXITCODE = 1 }; return $t.Permission }
        if ($t.Fails) { $global:LASTEXITCODE = 1; return $t.Fails }
        $fork = @{ full_name = 'member1/Aurora-Viewer'; owner = @{ login = 'member1' } }
        @{ state = 'open'; merged = $false; draft = $false; title = "feat(ui): x $([char]27)[31m</title><script>"; body = $t.Body; user = @{ login = 'member1'; type = 'User' }; head = @{ sha = $t.Sha; repo = $fork } } | ConvertTo-Json -Depth 5
    }
    $dir = "$root/qa/pr/7-$($sha.Substring(0, 9))"

    $run = Invoke-Qa 'build'
    Test-Has 'nothing is built before a plan' "$($run.Code) $($run.Said)" 'has no plan yet'
    foreach ($case in @(@('{"permission":"read"}', 'has no write access'), @('{"message":"Must have push access to view collaborator permission.","status":"403"}', 'does not let your account ask'),
            @('{"message":"API rate limit exceeded","status":"403"}', 'did not say whether'), @('{"message":"Not Found","status":"404"}', 'has no write access'), @('', 'did not say whether'))) {
        $global:QaTest.Permission = $case[0]
        $run = Invoke-Qa 'plan'
        Test-Has "GitHub answers '$($case[0])'" "$($run.Code) $($run.Said)" $case[1]
        Test-Is '... and nothing is kept' (Test-Path -LiteralPath $dir) 'False'
    }
    $global:QaTest.Permission = '{"permission":"write"}'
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
    $global:QaTest.Sha = $sha; $global:QaTest.Permission = '{"permission":"read"}'
    Test-Has 'rights are asked again before the build' (Invoke-Qa 'build').Said 'has no write access'
    $global:QaTest.Permission = '{"permission":"write"}'
    Test-Is 'nothing was built so far' (Get-Lines 'builds.txt').Count 0
    [IO.File]::WriteAllText("$root/version.txt", '0.9.16-beta.20261231.2+3.g999999999')
    Test-Has 'a build of another commit is not tested' (Invoke-Qa 'build').Said 'which is not commit abcdef012'
    [IO.File]::WriteAllText("$root/version.txt", $version)
    $run = Invoke-Qa 'build'
    Test-Is 'the build' "$($run.Code) $((Get-Lines 'builds.txt')[-1])" "0 7 $sha"
    [void](Invoke-Qa 'build')
    Test-Is 'it is not built twice' (Get-Lines 'builds.txt').Count 2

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

    # the viewer for a tester who logs in
    $env:QA_STAND_IN = ''
    $homes = 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'XDG_STATE_HOME'
    $before = "$($homes | ForEach-Object { "$(Test-Path "Env:$_") $([Environment]::GetEnvironmentVariable($_))" })"
    $run = Invoke-Qa 'open' @{ With = 'AURORA_AA=1' }
    Test-Is 'the viewer with a profile of its own' "$($run.Code) $(Test-Path -LiteralPath "$(Get-QaLogs $system "$dir/profile")/aurora-test.log")" '0 True'
    Test-Has 'it opens without the demo and with no word about a login' (Get-Lines 'starts.txt')[-1] 'login AA=1 stray= args=--title QA 7'
    Test-Is "the user's folders are theirs again" "$($homes | ForEach-Object { "$(Test-Path "Env:$_") $([Environment]::GetEnvironmentVariable($_))" })" $before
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
    Test-Is 'the starts' "$(@($json.steps[0].runs).Count) $(@($json.windows).Count)" '2 3'
    $page = [IO.File]::ReadAllText("$dir/report/report.html")
    Test-Is 'nothing of the text is a script or a picture of the page' "$($page -match '<script|<img src=x') $($page -match 'script-src')" 'False False'
    Test-Has 'it is there as text' $page 'waves &lt;script&gt;alert(1)&lt;/script&gt;'
    $all = @(Get-ChildItem -LiteralPath "$dir/report" -Recurse -File | Where-Object { $_.Name -notlike 'step-*' } | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"
    Test-Is 'the log of a login is not in the report' $all.Contains('Secret Place') 'False'
    $summary = [IO.File]::ReadAllText("$dir/report/summary.txt")
    Test-Has 'the summary names the commit' $summary "Commit tested: $sha"
    Test-Has 'and what was seen' $summary 'Step 1, failed: No waves "at all"'

    # going on later: the results stay, also when the description changed
    $global:QaTest.Sha = $sha; $global:QaTest.Body = $body.Replace('Open the map', 'Open the door')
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
    $run = Invoke-Qa 'clean'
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
