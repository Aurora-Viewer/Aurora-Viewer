# Rules of the PR round of the QA routine (scripts/qa-pr.ps1,
# .claude/skills/qa, HUMANS.md "Testing a pull request"): whose pull requests
# are built here, what is taken from their text, which variables a viewer may
# be started with, and the report. Pure functions: nothing here asks GitHub,
# starts a program or writes a file. scripts/qa-pr.ps1 applies them,
# scripts/test-qa-pr.ps1 tests them.
#
# Needs scripts/tools/qa.ps1, tools/pr-description.ps1 (the steps of "How to
# test") and tools/pr-slots.ps1 (which permission is the team's).

# --- Whose pull request --------------------------------------------------------

# Why pull request $Number may not be tested here, or nothing when it may.
# Building it runs its code on the tester's PC, so: a person with write access
# to the repository wrote it, and its branch is in the repository or in that
# person's own fork. $Info is GitHub's answer about the pull request, $Access
# its answer about its author (Status: 200, or why there is none; Permission).
# Never a label or the text: anyone can write there. What is missing refuses.
function Get-QaPrRefusal([int]$Number, $Info, $Access, [string]$MainRepo) {
    $no = "Pull request ${Number} is not tested here:"
    if (-not $Info -or -not $Info.author -or "$($Info.sha)" -notmatch '^[0-9a-f]{40}$') { return "$no GitHub's answer about it is not complete. Try again in a few minutes." }
    if ($Info.state -cne 'open') { return "$no it is $(if ($Info.merged) { 'merged: test the next beta instead (/qa beta)' } else { 'closed' })." }
    if ($Info.type -cne 'User') { return "$no a program made it ($($Info.author)), and building it would run code nobody in the team wrote." }
    if (-not $Info.repo) { return "$no its branch is gone." }
    if ($Info.repo -ine $MainRepo -and (-not $Info.owner -or $Info.owner -ine $Info.author)) {
        return "$no its branch is on $($Info.repo), which belongs neither to the team nor to its author, so someone else may have pushed to it."
    }
    if ("$($Access.Status)" -eq '403') {
        return "$no GitHub does not let your account ask who has write access, so nobody can say here whether its author is in the team. Ask a maintainer to test it, or for a build."
    }
    if ("$($Access.Status)" -ne '200') { return "$no GitHub did not say whether its author has write access. Try again in a few minutes." }
    if (-not (Test-PrSlotTeamPermission $Access.Permission)) {
        return "$no its author ($($Info.author)) has no write access to the repository. Building it would run its code on this PC, so for now this routine takes the team's pull requests only."
    }
}

# Whether $Version, as the viewer prints it, was built from commit $Sha.
function Test-QaCommit([string]$Version, [string]$Sha) { $Version -match '\+\d+\.g([0-9a-f]{7,40})$' -and $Sha.StartsWith($Matches[1]) }

# --- Its text ------------------------------------------------------------------

# Text of a pull request as it is shown and written here: one line, without
# what a terminal would obey and without characters nobody sees.
function Format-QaText([string]$Text, [int]$Most = 1500) {
    $Text = [regex]::Replace("$Text", '[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]+', ' ').Trim()
    if ($Text.Length -gt $Most) { $Text = $Text.Substring(0, $Most) + '...' }
    $Text
}

# The steps of the pull request, and what else its "How to test" holds: the
# viewer's variables, and the commands. Commands are only ever shown.
function Read-QaPrText([string]$Body) {
    $sections = Get-PrSections $Body
    $key = Find-PrSection $sections $PrTestSection
    $text = if ($null -ne $key) { "$($sections[$key])" } else { '' }
    $steps = @(Get-PrTestSteps $text | Where-Object { $_ } | ForEach-Object { [pscustomobject]@{ Number = $_.Number; Step = (Format-QaText $_.Step); Expect = (Format-QaText $_.Expect) } })
    $given = '(?:\$env:|\bexport\s+|\bset\s+)?\b(AURORA_[A-Z0-9_]+)\s*=\s*(?:"([^"\r\n]*)"|''([^''\r\n]*)''|([^\s;`"'',)]+(?:,[^\s;`"'',)]+)*))'
    $variables = @([regex]::Matches($text, $given) | ForEach-Object { "$($_.Groups[1].Value)=$($_.Groups[2].Value)$($_.Groups[3].Value)$($_.Groups[4].Value)" } | Select-Object -Unique | ForEach-Object { Format-QaText $_ 300 })
    $commands = @(); $fence = $false
    foreach ($line in $text -split "\r?\n") {
        if ($line.Trim() -match '^(```|~~~)') { $fence = -not $fence; continue }
        if (-not $fence) { continue }
        $left = [regex]::Replace($line, $given, '') -replace '#.*$', '' -replace '[;&\s]|\benv\b', ''
        if ($left) { $commands += Format-QaText $line 300 }
    }
    [pscustomobject]@{ Steps = $steps; Variables = $variables; Commands = $commands }
}

# --- The variables of a start --------------------------------------------------

# "AURORA_A=1;AURORA_B=2" as a table. Only the viewer's own variables, and only
# values that can name neither a file nor another variable: the pull request's
# text may have been their source. The routine's own are not to be changed:
# they keep the run offline and away from the user's settings. $Demo: the
# start is an offline one.
function Read-QaVariables([string[]]$Given, [bool]$Demo) {
    $set = @{}
    $own = @((Get-QaVariables @{ Name = ''; Frames = 1; Set = @{} } '.' '.').Keys | Where-Object { $_ -notin 'AURORA_GRAPHICS_PRESET', 'AURORA_WINDOW_SIZE', 'AURORA_FPS_LIMIT' })
    foreach ($one in @("$($Given -join ';')".Split(';') | ForEach-Object { $_.Trim() } | Where-Object { $_ })) {
        $name, $value = $one.Split([char[]]'=', 2)
        if ($name -cnotmatch '^AURORA_[A-Z0-9_]+$' -or $null -eq $value) { throw "'$(Format-QaText $one 100)' is not a variable of the viewer: write it as AURORA_NAME=value, with a semicolon between two." }
        if ($name -in $own -or $name -match '^AURORA_(UPDATE|CAPTURE|PACKAGED|NEWS|MEDIA_PACK|TEST|LOGIN)|_(DIR|FILE|PATHS?|FEED|URL|FFMPEG|PORT)$|CRASH_SEND') { throw "$name is not for this routine: it sets that one itself, or the variable reaches outside the test." }
        if (-not $Demo -and $name -match '^AURORA_DEMO') { throw "$name belongs to the offline demo: not for a viewer that somebody logs in with." }
        if ($value -cnotmatch '^[A-Za-z0-9_.,:+=@ -]{1,200}$') { throw "The value of $name has characters this routine does not pass on: '$(Format-QaText $value 100)'." }
        $set[$name] = $value
    }
    $set
}

# --- A separate profile --------------------------------------------------------

# The variables that give a viewer settings, cache and logs of its own under
# $Dir when somebody is to log in with it: what AURORA_UPDATE_TEST_ROOT does for
# the offline scenes turns the login off. They move the user's folders as the
# system names them (crate `directories`). The password store stays the user's.
function Get-QaHome([string]$System, [string]$Dir) {
    switch ($System) {
        'windows' { @{ USERPROFILE = $Dir; APPDATA = "$Dir\AppData\Roaming"; LOCALAPPDATA = "$Dir\AppData\Local" } }
        'macos' { @{ HOME = $Dir } }
        default { @{ XDG_CONFIG_HOME = "$Dir/config"; XDG_DATA_HOME = "$Dir/data"; XDG_CACHE_HOME = "$Dir/cache"; XDG_STATE_HOME = "$Dir/state" } }
    }
}

# Where the viewer then writes its logs.
function Get-QaLogs([string]$System, [string]$Dir) {
    switch ($System) {
        'windows' { "$Dir\AppData\Local\Aurora\AuroraViewer\data\logs" }
        'macos' { "$Dir/Library/Application Support/org.Aurora.AuroraViewer/logs" }
        default { "$Dir/data/auroraviewer/logs" }
    }
}

# --- The report ----------------------------------------------------------------

$QaResults = 'ok', 'failed', 'unsure', 'skipped'

# The report of $Session, what scripts/qa-pr.ps1 keeps of a pull request.
function ConvertTo-QaPrReport($Session, [string]$Made, [string]$Computer) {
    $steps = @(foreach ($s in $Session.steps) {
        $last = @($Session.results | Where-Object { $_ -and $_.step -eq $s.Number })[-1]
        [pscustomobject]@{
            Number = [int]$s.Number; Step = $s.Step; Expect = $s.Expect; Result = $(if ($last) { $last.result } else { 'not tried' }); Note = "$($last.note)"
            Runs = @($Session.runs | Where-Object { $_ -and $_.step -eq $s.Number })
        }
    })
    $notes = @($Session.notes)
    if ($Session.newer) { $notes += "The pull request has newer commits (now at $($Session.newer)): they are not in what was tested." }
    if ($Session.draft) { $notes += 'It was still a draft.' }
    [pscustomobject]@{
        Number = $Session.number; Title = $Session.title; Author = $Session.author; Url = $Session.url; Sha = $Session.sha; Version = "$($Session.version)"
        Made = $Made; Computer = $Computer; Cards = @($Session.runs | ForEach-Object { $_.card } | Where-Object { $_ } | Select-Object -Unique); Notes = @($notes | Where-Object { $_ })
        Steps = $steps; Windows = @($Session.runs | Where-Object { $_ -and -not $_.step })
    }
}

# The session in one line.
function Get-QaPrVerdict($Report) {
    $of = { param($Result) @($Report.Steps | Where-Object { $_.Result -eq $Result }).Count }
    $parts = @(foreach ($r in 'failed', 'unsure', 'ok', 'skipped', 'not tried') { $n = & $of $r; if ($n) { "$n $r" } })
    $text = "$($Report.Steps.Count) step(s): $($parts -join ', ')."
    $crashed = @(@($Report.Windows) + @($Report.Steps | ForEach-Object { $_.Runs }) | Where-Object { $_ -and $_.crashed }).Count
    if ($crashed) { $text += " The viewer crashed $crashed time(s)." }
    $text
}

# A start of the viewer in one line.
function Format-QaPrRun($Run) {
    $what = if ($Run.kind -eq 'demo') { 'offline scene' } elseif ($Run.offline) { 'viewer open, offline' } else { 'viewer open, with a login by the tester' }
    $time = if ($Run.seconds -ge 120) { "$([Math]::Round($Run.seconds / 60)) min" } else { "$($Run.seconds) s" }
    $with = if ($Run.set) { ", with $($Run.set)" } else { '' }
    $end = if (@($Run.why | Where-Object { $_ }).Count) { @($Run.why) -join '; ' } else { 'ended well' }
    "$what$with, ${time}: $end"
}

function Get-QaPrRows($Report) {
    , @('Pull request', "$($Report.Number), $($Report.Title)")
    , @('Address', $Report.Url)
    , @('Author', $Report.Author)
    , @('Commit tested', $Report.Sha)
    , @('Version', $(if ($Report.Version) { $Report.Version } else { 'not built' }))
    , @('Computer', $Report.Computer)
    foreach ($card in $Report.Cards) { , @('Graphics card', $card) }
    , @('Made', $Report.Made)
    foreach ($note in $Report.Notes) { , @('Note', $note) }
}

# summary.txt.
function Format-QaPrSummary($Report) {
    $lines = @('Aurora Viewer QA of a pull request', '')
    foreach ($row in Get-QaPrRows $Report) { $lines += "$($row[0]): $($row[1])" }
    $lines += '', (Get-QaPrVerdict $Report), ''
    foreach ($s in $Report.Steps) {
        $lines += "Step $($s.Number), $($s.Result)$(if ($s.Note) { ": $($s.Note)" })", "    Do: $($s.Step)"
        if ($s.Expect) { $lines += "    Expect: $($s.Expect)" }
        foreach ($run in $s.Runs) { $lines += "    $(Format-QaPrRun $run)" }
    }
    if ($Report.Windows.Count) { $lines += '', 'The viewer:'; foreach ($run in $Report.Windows) { $lines += "    $(Format-QaPrRun $run)" } }
    ($lines -join "`n") + "`n"
}

# results.json.
function ConvertTo-QaPrJson($Report) {
    $run = { param($Run) [ordered]@{ kind = $Run.kind; offline = [bool]$Run.offline; set = $Run.set; seconds = $Run.seconds; why = @($Run.why | Where-Object { $_ }); crashed = [bool]$Run.crashed; picture = $Run.picture; log = $Run.log } }
    [ordered]@{
        made = $Report.Made; pull_request = $Report.Number; title = $Report.Title; author = $Report.Author; url = $Report.Url; commit = $Report.Sha; version = $Report.Version
        computer = $Report.Computer; cards = @($Report.Cards); notes = @($Report.Notes); verdict = Get-QaPrVerdict $Report
        steps = @($Report.Steps | ForEach-Object { [ordered]@{ number = $_.Number; step = $_.Step; expect = $_.Expect; result = $_.Result; note = $_.Note; runs = @($_.Runs | ForEach-Object { & $run $_ }) } })
        windows = @($Report.Windows | ForEach-Object { & $run $_ })
    } | ConvertTo-Json -Depth 6
}

# report.html, in the form of the beta's report. It has no script and allows
# none; every text goes through the encoder.
function Format-QaPrPage($Report) {
    $e = { param($Text) [Net.WebUtility]::HtmlEncode("$Text") }
    $class = @{ 'ok' = 'ok'; 'failed' = 'failed'; 'unsure' = 'look'; 'skipped' = 'skipped'; 'not tried' = 'skipped' }
    $out = New-Object Text.StringBuilder
    $add = { param($Line) [void]$out.AppendLine($Line) }
    & $add $QaPageHead.Replace("; script-src 'unsafe-inline'", '')
    & $add "<h1>Aurora Viewer QA: pull request $([int]$Report.Number)</h1><p class=`"verdict`">$(& $e (Get-QaPrVerdict $Report))</p><dl>"
    foreach ($row in Get-QaPrRows $Report) { & $add "<dt>$(& $e $row[0])</dt><dd>$(& $e $row[1])</dd>" }
    & $add '</dl><p>The steps and what to expect are the pull request''s own words; the results and notes are the tester''s.</p><nav>'
    foreach ($s in $Report.Steps) { & $add "<a class=`"$($class[$s.Result])`" href=`"#step-$($s.Number)`">Step $($s.Number)</a>" }
    & $add '</nav>'
    foreach ($s in $Report.Steps) {
        & $add "<section id=`"step-$($s.Number)`"><h2>Step $($s.Number) <span class=`"$($class[$s.Result])`">$(& $e $s.Result)</span></h2><p>$(& $e $s.Step)</p>"
        if ($s.Expect) { & $add "<p><b>Expect:</b> $(& $e $s.Expect)</p>" }
        if ($s.Note) { & $add "<p><b>Seen:</b> $(& $e $s.Note)</p>" }
        foreach ($run in $s.Runs) {
            $picture = if ($run.picture) { "<a href=`"$(& $e $run.picture)`"><img src=`"$(& $e $run.picture)`" alt=`"Step $($s.Number)`" loading=`"lazy`"></a>" } else { '<div class="none">No picture</div>' }
            $log = if ($run.log) { " <a href=`"$(& $e $run.log)`">log</a>" }
            & $add "<div class=`"pair one`"><figure>$picture<figcaption>$(& $e (Format-QaPrRun $run))$log</figcaption></figure></div>"
        }
        & $add '</section>'
    }
    if ($Report.Windows.Count) {
        & $add '<section><h2>The viewer</h2>'
        foreach ($run in $Report.Windows) { & $add "<p class=`"$(if ($run.crashed) { 'failed' } else { 'plain' })`">$(& $e (Format-QaPrRun $run))</p>" }
        & $add '</section>'
    }
    & $add '</body></html>'
    $out.ToString()
}
