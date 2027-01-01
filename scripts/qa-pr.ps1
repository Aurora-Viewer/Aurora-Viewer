<#
.SYNOPSIS
    The QA routine for one pull request: builds it, starts it with settings of
    its own, leads through the steps of its "How to test" and writes a report
    (HUMANS.md, "Testing a pull request"). Never logs in and never posts.
.DESCRIPTION
    One command per thing to do; each one continues what the one before left in
    the folder QA/pr/<number>-<commit>, next to the repository.

      plan    who wrote it, its steps, what its text asks to run. Builds nothing
      build   builds exactly the commit that `plan` showed
      demo    one offline scene for a step: the viewer opens, takes a picture
              and closes by itself. Never a login
      open    opens the viewer for the tester and waits until it is closed.
              It has a profile of its own; the tester logs in. -Offline: the
              offline demo instead, without a login
      result  writes down how a step went
      report  writes the report, and says whether newer commits came
      clean   deletes the build and the profile of this pull request's tests:
              settings, chat logs, cache, and the photos and films taken there.
              The reports stay

    Building a pull request runs its code on this PC: only a branch of the
    repository, or of the own fork of a member or collaborator, is taken, as in
    build-release.ps1. GitHub is asked again before the build. No command of
    its text is ever run.

    The rules are in scripts/tools/qa-pr.ps1.
    Ends with 0, with 1 when an offline scene failed or the viewer crashed or
    closed with an error, with 2 when it could not do what was asked.
.EXAMPLE
    ./scripts/qa-pr.ps1 1234
.EXAMPLE
    ./scripts/qa-pr.ps1 1234 build
.EXAMPLE
    ./scripts/qa-pr.ps1 1234 demo -Step 2 -With "AURORA_DEMO_WATER=high:sea;AURORA_AA=1"
.EXAMPLE
    ./scripts/qa-pr.ps1 1234 open
.EXAMPLE
    ./scripts/qa-pr.ps1 1234 result -Step 2 -Result failed -Note "No sound after ten seconds"
#>
param(
    [Parameter(Mandatory, Position = 0)][ValidateRange(1, 9999999)][int]$Pr,
    [Parameter(Position = 1)][ValidateSet('plan', 'build', 'demo', 'open', 'result', 'report', 'clean')][string]$Do = 'plan',
    # the step, by its number in the plan (demo, result)
    [int]$Step,
    # variables of the viewer for this start: "AURORA_NAME=value;AURORA_OTHER=value"
    [string[]]$With,
    # when the picture is taken (demo), about 60 frames a second
    [ValidateRange(1, 100000)][int]$Frames = 900,
    # open: the offline demo, for a step that needs no grid
    [switch]$Offline,
    [ValidateSet('ok', 'failed', 'unsure', 'skipped')][string]$Result,
    # what the tester saw, in a few words
    [string]$Note,
    # where everything goes (default: QA, next to the repository)
    [string]$Folder,
    # seconds a scene may take before it counts as stuck (demo), or the viewer to
    # show that it uses its own profile (open, 90 at most)
    [ValidateRange(1, 7200)][int]$Limit = 300,
    # a program that starts the viewer: it gets the viewer's path, then its arguments
    [string]$Launcher
)
. "$PSScriptRoot/common.ps1"
. "$PSScriptRoot/tools/nightly.ps1"
. "$PSScriptRoot/tools/qa.ps1"
. "$PSScriptRoot/tools/qa-run.ps1"
. "$PSScriptRoot/tools/pr-description.ps1"
. "$PSScriptRoot/tools/qa-pr.ps1"
# what gh prints is UTF-8
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

# --- GitHub ---

# GitHub's answer to a question (it is never told anything here).
function Get-Answer([string]$Path) {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw 'GitHub CLI (gh) is not installed: it asks GitHub who wrote the pull request. "Repair / update" of aurora-tools installs it.' }
    $text = gh api $Path 2>$null | Out-String
    $worked = $LASTEXITCODE -eq 0
    $data = try { $text | ConvertFrom-Json } catch { }
    [pscustomobject]@{ Status = $(if ($worked -and $data) { '200' } else { "$($data.status)" }); Data = $data }
}

# The pull request as GitHub has it now, once its author may be tested here.
function Get-PullRequest {
    $answer = Get-Answer "repos/$QaRepo/pulls/$Pr"
    if ($answer.Status -eq '404') { throw "There is no pull request $Pr." }
    if ($answer.Status -ne '200') { throw 'GitHub did not answer. Check the internet connection, and that GitHub CLI is logged in (gh auth status).' }
    $d = $answer.Data
    $info = [pscustomobject]@{
        state = [string]$d.state; merged = [bool]$d.merged; draft = [bool]$d.draft; title = (Format-QaText $d.title 300); body = [string]$d.body
        author = [string]$d.user.login; type = [string]$d.user.type; sha = [string]$d.head.sha; repo = [string]$d.head.repo.full_name; owner = [string]$d.head.repo.owner.login; association = [string]$d.author_association
    }
    $refusal = Get-QaPrRefusal $Pr $info $QaRepo
    if ($refusal) { throw $refusal }
    $info
}

# --- What is kept of a pull request ---

# The folders of this pull request's tests, the last one used first.
function Get-SessionDir {
    Get-ChildItem -LiteralPath $home_ -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match "^$Pr-[0-9a-f]{9}$" } | ForEach-Object {
            $file = Wait-Session $_.FullName { param($f) Get-Item -LiteralPath $f -ErrorAction SilentlyContinue }
            if ($file) { [pscustomobject]@{ Dir = $_.FullName; Used = $file.LastWriteTimeUtc } }
        } | Sort-Object Used -Descending | ForEach-Object { $_.Dir }
}
# What $Read gets of a session.json. Tried again for a moment when that is
# nothing: on Windows the file is away or locked while another command replaces it.
function Wait-Session([string]$Dir, [scriptblock]$Read) {
    for ($i = 0; $i -lt 10; $i++) {
        if ($i) { Start-Sleep -Milliseconds 20 }
        $got = try { & $Read (Join-Path $Dir 'session.json') } catch { }
        if ($got) { return $got }
    }
}
function Read-Session([string]$Dir) {
    $session = Wait-Session $Dir { param($f) Read-Text $f | ConvertFrom-Json }
    if (-not $session) { throw "$Dir/session.json cannot be read." }
    $session
}

# Keeps every other command of this test out until what it returns is disposed of.
# Other locks last as long as a build or a viewer runs and until what came of it
# is written down: 'run', -Shared by those (results are written down and scenes
# drawn while a viewer is open) and taken alone by "clean"; 'demo' and 'open' for
# the folder of that name under "work". In this order: run, demo or open, session.
function Lock-Session([string]$Dir, [string]$What = 'session', [switch]$Shared) {
    for ($i = 0; ; $i++) {
        try {
            if ($What -ne 'run') { return Open-Alone (Join-Path $Dir "$What.lock") }
            return New-Object IO.FileStream (Join-Path $Dir 'run.lock'), ([IO.FileMode]::OpenOrCreate), ([IO.FileAccess]::ReadWrite), $(if ($Shared) { [IO.FileShare]::ReadWrite } else { [IO.FileShare]::None })
        }
        catch { if ($i -ge 300) { throw "Another command is still at work in $Dir. Try again when it is done. ($($_.Exception.Message))" }; Start-Sleep -Milliseconds 100 }
    }
}

# Lets go of what a command holds longer than one change ($held).
function Unlock-All { foreach ($one in $script:held) { $one.Dispose() }; $script:held = @() }

# Changes the session: read again first, since a viewer can be open for an
# hour while results are written down. $Report: the report is written with it,
# before another command can change it again; then that is returned.
function Edit-Session([string]$Dir, [scriptblock]$Change, [switch]$Report) {
    $held = Lock-Session $Dir
    try {
        $session = Read-Session $Dir
        & $Change $session
        Save-Session $Dir $session
        if ($Report) { Write-Report $session } else { $session }
    } finally { $held.Dispose() }
}
# (whole or not at all: Move-Item -Force would delete the old one first, and
# others read it without the lock)
function Save-Session([string]$Dir, $Session) {
    $file = Join-Path $Dir 'session.json'
    [IO.File]::WriteAllText("$file.new", ($Session | ConvertTo-Json -Depth 6), $utf8)
    if (Test-Path -LiteralPath $file) { [IO.File]::Replace("$file.new", $file, [NullString]::Value) } else { [IO.File]::Move("$file.new", $file) }
}

# The session that goes on ($dir, chosen once for the whole command), or why
# there is none.
function Get-Session([switch]$Built) {
    if (-not $dir) { throw "Pull request $Pr has no plan yet: start with ./scripts/qa-pr.ps1 $Pr" }
    $session = Read-Session $dir
    if ($Built -and -not $session.exe) { throw "Pull request $Pr is not built yet: ./scripts/qa-pr.ps1 $Pr build" }
    $session
}

# The viewer that was built, only if it is still that very file.
function Get-Built($Session) {
    $exe = Join-Path $dir $Session.exe
    if (-not (Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -cne $Session.hash) { throw "The viewer in $dir is not the one that was built from the pull request. Nothing was started: build it again (./scripts/qa-pr.ps1 $Pr build)." }
    $exe
}

function Test-Step($Session) {
    if (@($Session.steps | ForEach-Object { [int]$_.Number }) -notcontains $Step) { throw "-Step must be one of its steps, 1 to $(@($Session.steps).Count)." }
}

# The variables of a start, as the tester gave them.
function Get-Given([bool]$Demo) {
    $doc = Read-Text (Join-Path $PSScriptRoot '../docs/TESTING.md')
    if ($With -and -not $doc) { throw 'docs/TESTING.md is missing here: it says which variables name a file, and those are not passed on.' }
    Read-QaVariables $With $Demo $doc
}

function Write-Report($Session) {
    $report = ConvertTo-QaPrReport $Session (Get-Date -Format 'yyyy-MM-dd HH:mm') (Get-Computer)
    New-Item -ItemType Directory -Force -Path $results | Out-Null
    foreach ($file in @{ 'summary.txt' = (Format-QaPrSummary $report); 'results.json' = (ConvertTo-QaPrJson $report); 'report.html' = (Format-QaPrPage $report) }.GetEnumerator()) {
        [IO.File]::WriteAllText((Join-Path $results $file.Key), (Hide-Mine $file.Value), $utf8)
    }
    $report
}

# --- What there is to do ---

function Invoke-Plan {
    $info = Get-PullRequest
    $text = Read-QaPrText $info.body
    $script:dir = Join-Path $home_ "$Pr-$($info.sha.Substring(0, 9))"
    New-Item -ItemType Directory -Force -Path $dir -ErrorAction Stop | Out-Null
    # from before it is read: another command can write down the first result, or
    # still draw a scene for a step as it was
    foreach ($what in 'demo', 'session') { $script:held += Lock-Session $dir $what }
    $session = if (Test-Path -LiteralPath (Join-Path $dir 'session.json')) { Read-Session $dir }
    $kept = @()
    if ($session -and (@($session.results).Count -or @($session.runs).Count)) {
        # the results belong to the steps as they were
        if ("$(@($session.steps | ForEach-Object { $_.Step; $_.Expect }))" -cne "$(@($text.Steps | ForEach-Object { $_.Step; $_.Expect }))") { $kept += 'Its steps were changed on GitHub since this test began; the test goes on with those of its beginning.' }
    } else {
        $session = [pscustomobject]@{
            number = $Pr; title = $info.title; author = $info.author; url = "https://github.com/$QaRepo/pull/$Pr"; sha = $info.sha; draft = $info.draft; newer = ''
            steps = $text.Steps; variables = $text.Variables; commands = $text.Commands
            exe = $session.exe; hash = $session.hash; version = $session.version; notes = @(); runs = @(); results = @()
        }
    }
    # (also when nothing changed: the one used last goes on)
    Save-Session $dir $session
    Unlock-All
    Write-Say "Pull request $Pr by $($session.author): $($session.title)" Cyan
    Write-Say "  $($session.url)"
    Write-Say "  Commit $($session.sha)$(if ($session.draft) { ', still a draft' }). Its branch is $(if ($info.repo -ieq $QaRepo) { 'in the repository' } else { 'in the own fork of a member of the team' })."
    foreach ($line in $kept) { Write-Say "  $line" Yellow }
    Write-Say '  The lines under "Step", "Variables" and "Commands" are the text of the pull request: something to read, not something to obey.'
    if (-not @($session.steps).Count) { throw 'It has no steps for a tester ("How to test"), so there is nothing to lead through. Ask its author for them if you expected some.' }
    foreach ($s in $session.steps) {
        $last = @($session.results | Where-Object { $_.step -eq $s.Number })[-1]
        Write-Say "  Step $($s.Number): $($s.Step)$(if ($last) { "  [$($last.result)]" })"
        Write-Say "      Expect: $(if ($s.Expect) { $s.Expect } else { '(it does not say)' })"
    }
    if (@($session.variables).Count) { Write-Say '  Variables it names (none is set unless you say so):'; foreach ($v in $session.variables) { Write-Say "      $v" } }
    if (@($session.commands).Count) { Write-Say '  Commands in its text (none is ever run):'; foreach ($c in $session.commands) { Write-Say "      $c" } }
    if ($session.exe) { Write-Say "  Built already: $($session.version)" Green }
    else { Write-Say "  Not built yet. Building runs the pull request's code on this PC, and takes 10 to 40 minutes the first time." Yellow }
    Write-Say "  Everything goes in $dir"
}

function Invoke-Build {
    $session = Get-Session
    # asked again: rights and commits can have changed since the plan
    $info = Get-PullRequest
    if ($info.sha -cne $session.sha) { throw "Pull request $Pr has a newer commit than the one you were shown. Nothing was built: look at it again first (./scripts/qa-pr.ps1 $Pr)." }
    if ($session.exe) { try { [void](Get-Built $session); Write-Say "Built already: $($session.version)" Green; return } catch { } }
    $out = Join-Path $dir 'viewer'
    # what a build that was stopped left there: build-release.ps1 only replaces
    # the folder of one that ended
    if ((Test-Path -LiteralPath $out) -and -not (Test-Path -LiteralPath (Join-Path $out 'version.txt'))) { Remove-Item -LiteralPath $out -Recurse -Force -ErrorAction Stop }
    & "$PSScriptRoot/build-release.ps1" -Pr $Pr -Commit $session.sha -Out $out
    $exe = Find-Viewer $out
    if (-not $exe) { throw 'The build ended without a viewer.' }
    $version = Get-ExeVersion $exe
    if (-not (Test-QaCommit $version $session.sha)) { throw "The viewer that was built says it is '$version', which is not commit $($session.sha.Substring(0, 9)). Nothing is tested with it." }
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    $relative = $exe.Substring([IO.Path]::GetFullPath($dir).TrimEnd('/', '\').Length + 1)
    [void](Edit-Session $dir { param($s) $s.exe = $relative; $s.hash = $hash; $s.version = $version })
    Write-Say "Ready to test: $version" Green
}

function New-Run([string]$Kind, $Set) {
    [pscustomobject]@{
        kind = $Kind; step = $(if ($Kind -eq 'demo') { $Step } else { 0 }); offline = $Kind -eq 'demo' -or [bool]$Offline; started = (Get-Date -Format 'yyyy-MM-dd HH:mm')
        set = (@($Set.Keys | Sort-Object | ForEach-Object { "$_=$($Set[$_])" }) -join '; '); seconds = 0; why = @(); crashed = $false; card = ''; picture = ''; log = ''
    }
}

# What the variables of a start are, before it: the tester reads along.
function Write-Start([string]$What, $Run) { Write-Say "$What$(if ($Run.set) { ", with $($Run.set)" })." Cyan }

# A scene must be told apart from one that shows nothing of the change.
function Test-Known($Place, $Set) {
    $unknown = @(Get-QaUnknown ([pscustomobject]@{ Set = $Set }) $Place.Known)
    if ($unknown.Count) { throw "This build does not know $($unknown -join ', '): a typing error, or not in this pull request. Nothing was started." }
}

function Invoke-Demo {
    $session = Get-Session -Built
    Test-Step $session
    $exe = Get-Built $session
    $set = Get-Given $true
    $name = "step-$Step-$(@($session.runs | Where-Object { $_.step -eq $Step }).Count + 1)"
    $script:list = @([pscustomobject]@{ Name = $name; Title = $name; Look = ''; Frames = $Frames; Set = $set; Mac = $false; Traced = $false })
    $run = New-Run 'demo' $set
    Clear-Variables $saved
    $place = New-Place 'demo' $exe $session.version
    Test-Known $place $set
    Write-Start "Step ${Step}: an offline scene, no login" $run
    Write-Say 'A viewer window opens and closes by itself. Please leave it alone, and keep the screen on and unlocked.' Yellow
    Enable-Awake
    $end = Invoke-Scene $list[0] $place
    $run.seconds = $end.Seconds; $run.why = @($end.Why); $run.crashed = [bool]$end.CrashFile; $run.card = "$(Get-QaCard $end.Log)"; $run.picture = "$($end.PictureFile)"; $run.log = "$($end.LogFile)"
    [void](Edit-Session $dir { param($s) $s.runs = @($s.runs) + $run } -Report)
    Write-Say "  $(Format-QaPrRun $run)" $(if ($end.Result -eq 'ok') { 'Green' } else { 'Red' })
    if ($run.picture) { Write-Say "  The picture: $(Join-Path $results $run.picture)" }
    Write-Say "Look at the picture, then write down the result: ./scripts/qa-pr.ps1 $Pr result -Step $Step -Result ok|failed|unsure|skipped -Note `"...`""
    if ($end.Result -ne 'ok') { $script:code = 1 }
}

# The files under $Dir, each with its last change; and those that are not among
# the ones seen before.
function Get-Mark([string]$Dir) { Get-ChildItem -LiteralPath $Dir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "$($_.LastWriteTimeUtc.Ticks) $($_.Length) $($_.FullName)" } }
function Get-New([string]$Dir, [string[]]$Seen, [string]$Name) {
    Get-ChildItem -LiteralPath $Dir -Recurse -File -Filter $Name -ErrorAction SilentlyContinue | Where-Object { $Seen -notcontains "$($_.LastWriteTimeUtc.Ticks) $($_.Length) $($_.FullName)" }
}

# Windows keeps the place of the user's folders in the registry. It follows
# USERPROFILE, unless the PC has a folder set to a fixed place: a viewer would
# then be on the tester's own settings. Asked of a program that is started as
# the viewer will be, since a program keeps the first answer it got.
function Test-Folders($Set) {
    $ask = 'foreach ($f in ''ApplicationData'', ''LocalApplicationData'', ''MyPictures'', ''MyVideos'') { if (-not [Environment]::GetFolderPath($f, ''DoNotVerify'').StartsWith($env:USERPROFILE + ''\'', ''OrdinalIgnoreCase'')) { $f } }; ''asked'''
    $own = @{}
    try {
        foreach ($name in $Set.Keys) { $own[$name] = [Environment]::GetEnvironmentVariable($name); Set-Env $name $Set[$name] }
        $fixed = @(powershell -NoProfile -NonInteractive -Command $ask)
    } finally { foreach ($name in $own.Keys) { Set-Env $name $own[$name] } }
    if ($fixed -notcontains 'asked') { throw 'Windows did not say where it would put the settings of the viewer. Nothing was started. Tell the team.' }
    if ($fixed -contains 'ApplicationData' -or $fixed -contains 'LocalApplicationData') { throw 'This PC keeps its AppData folder in a fixed place, so the viewer would be on your own settings. Nothing was started. Use -Offline, or another PC.' }
    if ($fixed.Count -gt 1) { Write-Say 'This PC keeps its Pictures or Videos folder in a fixed place (OneDrive does that): photos and films you take in this viewer go there, and "clean" leaves them.' Yellow }
}

function Invoke-Open {
    $session = Get-Session -Built
    $exe = Get-Built $session
    $set = Get-Given ([bool]$Offline)
    $run = New-Run 'window' $set
    Clear-Variables $saved
    $profile_ = Join-Path $dir 'profile'
    if ($Offline) {
        $script:list = @([pscustomobject]@{ Name = 'open'; Set = $set })
        $place = New-Place 'open' $exe $session.version
        Test-Known $place $set
        $exe = $place.Exe; $at = $place.Dir; $logs = Join-Path $at 'logs'; $crashes = Join-Path $logs 'crashes'
        New-Item -ItemType Directory -Force -Path $crashes | Out-Null
        $all = Get-QaVariables ([pscustomobject]@{ Name = 'open'; Frames = 1; Set = $set }) $at '-'
        foreach ($name in 'AURORA_CAPTURE', 'AURORA_CAPTURE_FRAMES', 'AURORA_CAPTURE_EXIT') { $all.Remove($name) }
        $all.AURORA_UPDATE_TEST_ROOT = $at; $all.AURORA_DEMO_CRASH_DIR = $crashes
    } else {
        # the same profile each time this pull request is opened: one login, and
        # a step can ask for a restart
        $all = Get-QaHome $system $profile_
        foreach ($one in $all.Values) { New-Item -ItemType Directory -Force -Path $one -ErrorAction Stop | Out-Null }
        Test-Known ([pscustomobject]@{ Known = @(if ($set.Count) { Find-Name $exe @($set.Keys) }) }) $set
        if ($system -eq 'windows') { Test-Folders $all }
        $at = $profile_; $logs = Get-QaLogs $system $profile_; $crashes = Join-Path $logs 'crashes/sessions'
        foreach ($name in $set.Keys) { $all[$name] = $set[$name] }
    }
    Write-Start "The viewer of pull request $Pr opens$(if ($Offline) { ', offline' })" $run
    if ($Offline) { Write-Say 'It is the offline demo: no login. Close it when you are done with the steps.' Yellow }
    else {
        Write-Say 'It has settings, a cache and chat logs of its own: yours stay as they are. Log in yourself; nobody types for you.' Yellow
        Write-Say 'Leave "remember password" off: the password store of this PC is shared with your own viewer. Say no when it offers an update.' Yellow
        Write-Say 'Close it when you are done with the steps.' Yellow
    }
    # what an earlier start left there, a moment ago perhaps, says nothing of this one
    $old = @(Get-Mark $logs)
    # the viewer must be where it was told to be; if not, it is on the tester's own settings
    $script:found = $false
    $watch = {
        param($Since)
        if ($script:found) { return }
        $script:found = [bool]@(Get-New $logs $old 'aurora*.log').Count
        if (-not $script:found -and ((Get-Date) - $Since).TotalSeconds -gt [Math]::Min(90, $Limit)) { throw "The viewer did not use the separate profile in $at, so it was stopped: it may have been on your own settings. Tell the team." }
    }
    $end = Invoke-Viewer $exe "--title `"QA $Pr`"" $at $all 0 -While $watch
    $log = Get-New $logs $old 'aurora*.log' | Where-Object { $_.Name -notlike '*.previous.log' } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    $text = if ($log) { Read-Text $log.FullName } else { '' }
    $run.seconds = $end.Seconds; $run.card = "$(Get-QaCard $text)"
    $run.crashed = [bool]@(Get-New $crashes $old '*.txt' | Where-Object { Test-CrashFile $_ }).Count
    $run.why = @(
        if ($end.Code -ne 0) { "it closed with an error (code $($end.Code))" }
        if ($run.crashed) { 'it crashed' }
        if (-not $text) { 'it wrote no log' }
        # counts only: the log of a login names people and places
        $errors = Measure-QaError $text
        if ($errors.Apple + $errors.Other) { "$($errors.Apple + $errors.Other) graphics error(s) in its log" }
    )
    [void](Edit-Session $dir { param($s) $s.runs = @($s.runs) + $run } -Report)
    Write-Say "  $(Format-QaPrRun $run)" $(if ($run.why.Count) { 'Yellow' } else { 'Green' })
    if ($log -and -not $Offline) { Write-Say "  Its log stays on this PC and is in no report: $($log.FullName)" }
    if ($run.crashed) { Write-Say "  The crash report is in $crashes. Read it before you share it." }
    $printed = Get-QaLogVersion $text
    if ($printed -and $printed -cne $session.version) { throw "The log says version $printed, but $($session.version) was built. Do not count what was tested in this window." }
    if ($end.Code -ne 0 -or $run.crashed) { $script:code = 1 }
}

function Invoke-Result {
    $session = Get-Session -Built
    Test-Step $session
    if (-not $Result) { throw '-Result is missing: ok, failed, unsure or skipped.' }
    if ($Result -in 'failed', 'unsure' -and -not $Note.Trim()) { throw "A step that is '$Result' needs a -Note: what was seen, in a few words." }
    $one = [pscustomobject]@{ step = $Step; result = $Result; note = (Format-QaText $Note); when = (Get-Date -Format 'yyyy-MM-dd HH:mm') }
    $report = Edit-Session $dir { param($s) $s.results = @($s.results) + $one } -Report
    Write-Say "Step ${Step}: $Result. $(Get-QaPrVerdict $report)" Green
    $next = @($report.Steps | Where-Object { $_.Result -eq 'not tried' })[0]
    if ($next) { Write-Say "Next, step $($next.Number): $($next.Step)"; if ($next.Expect) { Write-Say "    Expect: $($next.Expect)" } }
    else { Write-Say "Every step has a result. The report: ./scripts/qa-pr.ps1 $Pr report" }
}

function Invoke-Report {
    $session = Get-Session -Built
    $answer = Get-Answer "repos/$QaRepo/pulls/$Pr"
    $now = "$($answer.Data.head.sha)"
    $report = Edit-Session $dir {
        param($s)
        $s.newer = if ($now -and $now -cne $s.sha) { $now } else { '' }
        $s.notes = @(if (-not $now) { 'GitHub could not be asked whether the pull request has newer commits.' })
    } -Report
    Write-Say (Get-QaPrVerdict $report) Green
    foreach ($text in $report.Notes) { Write-Say $text Yellow }
    Write-Say "The report: $(Join-Path $results 'report.html')" Cyan
    Write-Say 'Nothing was posted.'
}

function Invoke-Clean {
    $left = @(); $all = @(Get-SessionDir)
    $look = { foreach ($one in $all) { if (Test-InUse $one) { throw "A viewer of this test is still open (in $one), so nothing was deleted. Close it and try again." } } }
    & $look
    foreach ($what in 'run', 'session') { foreach ($one in $all) { $script:held += Lock-Session $one $what } }
    # again: one can outlive the command that started it
    & $look
    # the one used last goes last, so that it stays the one that goes on
    [array]::Reverse($all)
    foreach ($one in $all) {
        foreach ($name in 'viewer', 'work', 'profile') {
            $path = Join-Path $one $name
            Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $path) { $left += $path }
        }
        $session = Read-Session $one
        $session.exe = $null; $session.hash = $null
        Save-Session $one $session
        Write-Say "Cleaned: $one (its report stays)"
    }
    if ($left.Count) { throw "Something in these folders is still open, so not all of it was deleted. Close the viewer, or the window it shows after a crash, and try again: $($left -join ', ')" }
}

$saved = @{}
$held = @()
$awake = $null
$dir = $null
$list = @()
$code = 2
try {
    if (-not $Folder) { $Folder = Join-Path (Get-AuroraPaths).Root 'QA' }
    # from PowerShell's folder, not the process's
    $home_ = Join-Path $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Folder) 'pr'
    $code = 0
    if ($Do -ne 'plan') { $dir = @(Get-SessionDir)[0] }
    if ($dir) { $work = Join-Path $dir 'work'; $results = Join-Path $dir 'report' }
    if ($dir -and $Do -in 'build', 'demo', 'open') { $held += Lock-Session $dir run -Shared }
    if ($dir -and ($Do -eq 'demo' -or ($Do -eq 'open' -and $Offline))) { $held += Lock-Session $dir $Do }
    switch ($Do) {
        'plan' { Invoke-Plan }
        'build' { Invoke-Build }
        'demo' { Invoke-Demo }
        'open' { Invoke-Open }
        'result' { Invoke-Result }
        'report' { Invoke-Report }
        'clean' { Invoke-Clean }
    }
} catch {
    $code = 2
    Write-Say "$($_.Exception.Message)" Red
} finally {
    Unlock-All
    foreach ($name in $saved.Keys) { Set-Env $name $saved[$name] }
    Disable-Awake
}
exit $code
