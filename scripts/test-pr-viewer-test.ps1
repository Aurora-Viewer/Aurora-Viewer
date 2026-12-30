# Viewer test check fixtures (scripts/tools/pr-viewer-test.ps1): the Tests
# sections authors write, and the template itself. No GitHub call; the PR
# description workflow runs it on the pull requests that change the check.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-viewer-test.ps1"
function Assert-Pr([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function New-Body([string]$Tests) {
    "No issue`n`n## What it is for`n`nText.`n`n## Tests`n`n$Tests`n`n## Limits and follow-up`n`n- Not tested in-world yet. Could someone try it?`n"
}
function Assert-Tried([string]$Tests) {
    $p = Get-PrViewerTestProblem (New-Body $Tests)
    Assert-Pr ($null -eq $p) "should count as tried: $Tests`ngot: $p"
}
function Assert-Asked([string]$Tests, [string]$Pattern) {
    $p = Get-PrViewerTestProblem (New-Body $Tests)
    Assert-Pr ($p -and $p.Contains($Pattern)) "should be asked ('$Pattern'): $Tests`ngot: $p"
}
$missing = 'Nothing under'
$toCome = 'still to be done'
$noDate = 'has no date'
$noDetail = 'does not say what was tried'

# the template as GitHub opens it, and its line once completed
$template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../.github/pull_request_template.md'))
Assert-Pr ((Get-PrViewerTestProblem $template).Contains($toCome)) 'The empty template must be asked for its test.'
Assert-Pr ($template.Contains('- [ ] Validated by the human before the PR:')) 'The template has no "Validated by the human" line.'
Assert-Asked $PrViewerTestLine $noDate
Assert-Tried ($PrViewerTestLine -replace 'YYYY-MM-DD', '2026-12-28')

# tried: the template's line, as authors complete it
Assert-Tried '- [x] Validated by the human before the PR: 2026-12-28, demo'
Assert-Tried '- [X] Validated by the human before the PR: 28/12/2026, tested on the grid. Works as expected.'
Assert-Tried '- [x] Validated by the human before the PR: December 28, 2026 (SLT), macOS ARM64, Second Life AGNI.'
Assert-Tried '- [x] Validated by the human before the PR: on 28 December, in the headset.'
Assert-Tried '- [x] **Validated by the human before the PR:** 2026-12-28, demo mode; not tested on the grid'
Assert-Tried '- [x] Validated by the human before the PR: demo mode (not yet on the grid), 2026-12-28: the steps above'
Assert-Tried '- [x] Validated by the human before the PR: 28.12.2026, build 0.9.14, on the grid'
Assert-Tried '- [x] Validated by the human before the PR: 12/28/26, on the grid'
Assert-Tried '- [ ] Validated by the human before the PR: 2026-12-17, Linux, release build: the option gives italic emotes.'
Assert-Tried "- [x] Validated by the human before the PR:`n  2026-12-28, on the grid,`n  the steps above."
# tried: in the author's own words
Assert-Tried '- Validated by the human in demo mode, 2026-12-28: the text cursor in black on white. Not tested on the grid: the change sends nothing.'
Assert-Tried '- Grid, by the human on 2026-12-24, on c7ae2c99a: the steps of "How to test". All as expected.'
Assert-Tried '- Human validation (2026-12-20): the heart shows red in a local build.'
Assert-Tried '- [x] Tested on the grid, 2026-12-26: "View profile" in both pickers.'
Assert-Tried 'Manual, demo mode, 2026-12-05: I checked that the turn buttons turn.'
Assert-Tried "**In world (Second Life grid, done by the human):**`n- [x] 2026-12-25: the sliders`n- [x] 2026-12-26: the poses"
Assert-Tried "- Validated by the human on the grid:`n  - 2026-12-02: the sliders`n  - 2026-12-03: the poses"
Assert-Tried "### Automated`n`n- ``check.ps1`` green`n`n### By hand`n`n- Tried in the viewer on 2026-12-28, the steps above."
# the line above an entry tells who and where, not whether it was done
Assert-Tried "The script was not run here, its steps were run by hand:`n- [x] ``cargo fmt``: clean`n- [x] Validated by the human before the PR: 2026-11-27, on the grid: names as expected."
Assert-Asked "- [ ] Validated by the human on the grid:`n  - the sliders`n  - the poses" $toCome
# one entry is enough, whatever the others say
Assert-Tried "- [x] Validated by the human before the PR: 2026-12-28, demo mode`n- [ ] Validated by the human on the grid: pending"

# excused: nothing to see in a viewer, or hardware the author does not have
Assert-Tried '- [x] Validated by the human before the PR: not applicable (no effect on the viewer)'
Assert-Tried '- [ ] Validated by the human before the PR: N/A, docs only'
Assert-Tried '- No human validation: no effect on the viewer.'
Assert-Tried '- There is nothing to see in the viewer; the tests above cover it.'
Assert-Tried '- [ ] Validated by the human before the PR: needs hardware I do not have: a VR headset'
Assert-Asked '- [ ] Validated by the human before the PR: needs hardware I do not have' $toCome
Assert-Asked '- Demo scenarios: not applicable.' $missing

# boxes without a bullet are entries of their own
Assert-Tried "[ ] check.ps1: not run here`n[x] Validated by the human before the PR: 2026-12-28, on the grid"
Assert-Asked "[x] check.ps1: green on 2026-12-28`n[ ] Validated by the human before the PR: pending" $toCome

# still to come
Assert-Asked '- [ ] Validated by the human before the PR:' $toCome
Assert-Asked '- [ ] Validated by the human before the PR: pending' $toCome
Assert-Asked '- [ ] Validated by the human before the PR: not yet, as of 2026-12-28' $toCome
Assert-Asked '- [ ] Validated in-world: not yet. Could someone please try the steps above?' $toCome
Assert-Asked '- [ ] Validated by the human: to do, on the grid, before the merge' $toCome
Assert-Asked '- [ ] Validated by the human before the PR: 2026-12-17 in the demo on the first version; again on this one: pending' $toCome
Assert-Asked '- This change has not been manually tested in-world or in demo mode yet.' $toCome
Assert-Asked '- Not tested on the grid (2026-12-28).' $toCome
# a tick and a date do not make a test that is still to come a done one
Assert-Asked '- [x] Validated by the human before the PR: not yet tested as of 2026-12-28' $toCome
Assert-Asked '- [x] Validated by the human before the PR: not yet tested on the grid, 2026-12-28' $toCome
Assert-Asked '- [x] Validated in-world: pending, 2026-12-28' $toCome
Assert-Tried '- [x] Tried by the author in the demo, not yet on the grid (2026-12-28)'

# no date, or nothing about what was tried; a version is not a date
Assert-Asked '- [x] Validated by the human before the PR: yes, build 0.9.14, on the grid' $noDate
Assert-Asked '- [x] Validated by the human before the PR: yes' $noDate
Assert-Asked '- [x] Validated by the human before the PR: 2026-12-28' $noDetail
Assert-Asked '- [x] Validated by the human before the PR' $noDate

# only checks and scenarios a script or an agent runs
Assert-Asked "- [x] ``scripts/check.ps1`` green (fmt, clippy, tests)`n- ``cargo test --workspace``: 21 passed, 2026-12-28" $missing
Assert-Asked '- Demo scenarios checked on 2026-12-28: `AURORA_DEMO_INVENTORY=note-edit`, before and after.' $missing
Assert-Pr ((Get-PrViewerTestProblem 'No issue').Contains($missing)) 'A body with no Tests section must be asked.'
# the other sections do not count, before or after Tests
Assert-Pr ((Get-PrViewerTestProblem "## What it is for`n`nTested by the human on the grid, 2026-12-28.`n`n## Tests`n`n- fmt`n`n## Limits`n`n- Tested by the human on the grid, 2026-12-28.").Contains($missing)) 'Only the Tests section counts.'
# headings all at level 3, and CRLF as GitHub's editor sends it
Assert-Pr ($null -eq (Get-PrViewerTestProblem ((New-Body '- [x] Validated by the human before the PR: 2026-12-28, demo') -replace '(?m)^## ', '### ' -replace "`n", "`r`n"))) 'Level 3 headings and CRLF.'

# which PRs are asked: a string under PowerShell 5.1, a DateTime under 7
Assert-Pr (-not (Test-PrViewerTestDue '2026-12-29T23:59:59Z')) 'the day before the rule'
Assert-Pr (Test-PrViewerTestDue '2026-12-30T00:00:00Z') 'the day the rule starts'
Assert-Pr (Test-PrViewerTestDue ([datetime]::SpecifyKind([datetime]'2026-12-30T00:00:01', 'Utc'))) 'as a DateTime'

# the comments
$comment = Format-PrViewerTestComment 'Point.' 'https://example.org/t' '2027-01-07' 'someone'
Assert-Pr ($comment.StartsWith('## Changes requested')) 'The comment must open with "## Changes requested" (Aurora Tools PR panel).'
Assert-Pr ($comment.TrimEnd().EndsWith($PrViewerTestMarker)) 'The comment must end with its marker.'
Assert-Pr (-not $comment.Contains($PrDescriptionMarker)) 'The two checks must not take each other''s comment.'
Assert-Pr ($comment.Contains('Hi @someone') -and $comment.Contains('Point.') -and $comment.Contains($PrViewerTestLine)) 'The comment greets the author, says what is missing and gives the line.'
Assert-Pr ($comment.Contains('**2027-01-07**') -and $comment.Contains('draft')) 'An outside contributor is given the date, and the draft to stop it.'
$team = Format-PrViewerTestComment 'Point.' 'u' $null 'someone'
Assert-Pr ($team -notmatch 'closed|draft') 'A team PR is never threatened with a close.'
$close = Format-PrViewerTestClose 'u' 'someone'
Assert-Pr ($close.Contains('Hi @someone') -and $close.Contains("$PrViewerTestGraceDays days") -and $close.Contains('reopen') -and $close.Contains($PrViewerTestMarker)) 'The closing comment greets the author, says why and how to come back.'
Assert-Pr (-not $close.StartsWith('## Changes requested')) 'The closing comment is not taken for the request.'

# --- what the workflow does, on a stand-in for gh -----------------------------
# It closes other people's pull requests: every way in and out is played here.
$fake = @{}
function gh {
    $global:LASTEXITCODE = 0
    $path = [string]($args | Where-Object { "$_" -like 'repos/*' } | Select-Object -First 1)
    $path = $path -replace '^repos/o/r/', ''
    $method = 'GET'
    for ($i = 0; $i -lt $args.Count; $i++) { if ($args[$i] -eq '-X') { $method = $args[$i + 1] } }
    $body = ''
    foreach ($a in $args) {
        if ("$a" -like 'body=@*') { $body = [IO.File]::ReadAllText(("$a" -replace '^body=@', '')) }
        elseif ("$a" -like 'labels*' -or "$a" -like 'state=*') { $body = "$a" }
    }
    if ($method -ne 'GET') {
        $fake.Calls.Add([pscustomobject]@{ Do = "$method $path"; Body = $body })
        if ($method -eq 'DELETE' -and $fake.DeleteError) { $global:LASTEXITCODE = 1; return $fake.DeleteError }
        return
    }
    if ($path -like 'collaborators/*') {
        if ($fake.Permission) { return $fake.Permission }
        $global:LASTEXITCODE = 1
        return 'gh: Not Found (HTTP 404)'
    }
    if ($path -like 'issues[?]*') { if ($path -like "*labels=$($fake.Swept)&*") { return '7' } else { return } }
    if ($path -eq 'pulls/7') {
        # $fake.Later: what the author changes between the two reads
        if ($fake.Read) { foreach ($k in $fake.Later.Keys) { $fake.Pr[$k] = $fake.Later[$k] } }
        $fake.Read = $true
        return ($fake.Pr | ConvertTo-Json -Depth 5)
    }
    if ($path -eq 'issues/7/comments') { return @($fake.Comments | ForEach-Object { $_ | ConvertTo-Json -Compress }) }
}
$repoBefore = $env:GITHUB_REPOSITORY
$complete = "No issue`n`n## What it is for`n`nText.`n`n## Legacy Viewer origin`n`nNo.`n`n## What changes`n`n- Text.`n`n## Tests`n`n- fmt: clean`n"
$tried = $complete + "- [x] Validated by the human before the PR: 2027-01-02, on the grid: the steps above`n"
# Plays one run; returns its writes, "METHOD path" each, in order.
function Invoke-Check([string]$Body, [hashtable]$Pr = @{}, [string[]]$Labels = @(), $AskedDaysAgo = $null, [string]$Permission = 'read', [switch]$Sweep, [hashtable]$Later = @{}, [switch]$Twice, [string]$DeleteError = '') {
    $item = @{ number = 7; state = 'open'; draft = $false; body = $Body; created_at = '2027-01-01T00:00:00Z'; author_association = 'CONTRIBUTOR'
        user = @{ login = 'someone'; type = 'User' }; labels = @($Labels | ForEach-Object { @{ name = $_ } }) }
    foreach ($k in $Pr.Keys) { $item[$k] = $Pr[$k] }
    $fake.Pr = $item
    $fake.Permission = $Permission
    $fake.Read = $false
    $fake.Later = $Later
    $fake.DeleteError = $DeleteError
    $fake.Swept = $PrViewerTestLabel
    $fake.Calls = New-Object System.Collections.Generic.List[object]
    $fake.Comments = @(@{ id = 1; created_at = '2027-01-01T00:00:00Z'; body = 'Nice.'; login = 'someone' })
    if ($null -ne $AskedDaysAgo) {
        $fake.Comments += @{ id = 9; created_at = [datetime]::UtcNow.AddDays(-$AskedDaysAgo).ToString('yyyy-MM-ddTHH:mm:ssZ'); body = "## Changes requested`n`nOld text.`n`n$PrViewerTestMarker"; login = 'github-actions[bot]' }
    }
    if ($Twice) { $fake.Comments += @{ id = 10; created_at = $fake.Comments[1].created_at; body = $fake.Comments[1].body; login = 'github-actions[bot]' } }
    if ($Sweep) { & "$PSScriptRoot/check-pr-description.ps1" -Sweep 6>$null } else { & "$PSScriptRoot/check-pr-description.ps1" -Pr 7 6>$null }
    Assert-Pr ($LASTEXITCODE -eq 0) "The check failed (exit code $LASTEXITCODE)."
    @($fake.Calls | ForEach-Object { $_.Do })
}
function Assert-Calls([string[]]$Got, [string[]]$Expected, [string]$Name) {
    Assert-Pr (($Got -join ' / ') -eq ($Expected -join ' / ')) "$Name`: expected '$($Expected -join ' / ')', got '$($Got -join ' / ')'"
}
$ask = 'POST issues/7/comments'; $label = 'POST issues/7/labels'; $renew = 'PATCH issues/comments/9'
$forget = 'DELETE issues/comments/9'; $unlabel = "DELETE issues/7/labels/$PrViewerTestLabel"; $shut = 'PATCH pulls/7'
try {
    $env:GITHUB_REPOSITORY = 'o/r'
    Assert-Calls (Invoke-Check $complete) @($ask, $label) 'a new PR without its test is asked'
    $deadline = [datetime]::UtcNow.AddDays($PrViewerTestGraceDays).ToString('yyyy-MM-dd')
    Assert-Pr ($fake.Calls[0].Body.Contains("**$deadline**") -and $fake.Calls[1].Body -eq "labels[]=$PrViewerTestLabel") 'It is given a date 7 days ahead and the label.'
    Assert-Calls (Invoke-Check $tried) @() 'a tried PR is left alone'
    Assert-Calls (Invoke-Check $tried -Labels $PrViewerTestLabel -AskedDaysAgo 2) @($forget, $unlabel) 'once tried, the comment and the label go'
    Assert-Calls (Invoke-Check $complete -Pr @{ created_at = '2026-12-29T12:00:00Z' }) @() 'an older PR is never asked'
    Assert-Calls (Invoke-Check $complete -Pr @{ state = 'closed' }) @() 'a closed PR is left alone'
    Assert-Calls (Invoke-Check $complete -Pr @{ user = @{ login = 'dependabot[bot]'; type = 'Bot' } }) @() 'a bot is not asked'

    # the 7 days
    Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel -AskedDaysAgo 6.9 -Sweep) @($renew) 'not closed before the 7 days'
    Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel -AskedDaysAgo 7.1 -Sweep) @($renew, $forget, $ask, $shut) 'closed after them, its old request first'
    Assert-Pr ($fake.Calls[2].Body.Contains('closed automatically') -and $fake.Calls[3].Body -eq 'state=closed') 'The closing comment comes before the close.'
    foreach ($change in @{ body = $tried }, @{ draft = $true }, @{ state = 'closed' }) {
        Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel -AskedDaysAgo 7.1 -Sweep -Later $change) @($renew) "changed while the sweep reads it ($($change.Keys)): not closed"
    }
    # a request posted twice by two runs at once: one stays, or both go
    Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel -AskedDaysAgo 2 -Twice) @('DELETE issues/comments/10', $renew) 'the second request goes'
    Assert-Calls (Invoke-Check $tried -Labels $PrViewerTestLabel -AskedDaysAgo 2 -Twice) @('DELETE issues/comments/10', $forget, $unlabel) 'once tried, both go'
    # another run deleted them first: carried on; any other error stops it
    foreach ($sweep in $false, $true) {
        Assert-Calls (Invoke-Check $tried -Labels $PrViewerTestLabel -AskedDaysAgo 2 -Twice -Sweep:$sweep -DeleteError 'gh: Not Found (HTTP 404)') @('DELETE issues/comments/10', $forget, $unlabel) 'already deleted: the rest is done all the same'
    }
    $stopped = $false
    try { Invoke-Check $tried -Labels $PrViewerTestLabel -AskedDaysAgo 2 -DeleteError 'gh: Server Error (HTTP 500)' | Out-Null } catch { $stopped = $_.Exception.Message.Contains('HTTP 500') }
    Assert-Pr $stopped 'A deletion that fails for another reason is reported.'
    Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel -AskedDaysAgo 30) @($renew) 'only the sweep closes, never an edit or a push'
    Assert-Calls (Invoke-Check $complete -Labels $PrViewerTestLabel) @($ask) 'reopened without its test: a new comment, a new date'
    Assert-Calls (Invoke-Check $tried -Labels $PrViewerTestLabel -AskedDaysAgo 30 -Sweep) @($forget, $unlabel) 'tried at the last minute: not closed'

    # a draft or a PR on hold: the date stops, and starts again afterwards
    Assert-Calls (Invoke-Check $complete -Pr @{ draft = $true }) @() 'a draft is not asked'
    Assert-Calls (Invoke-Check $complete -Pr @{ draft = $true } -Labels $PrViewerTestLabel -AskedDaysAgo 30 -Sweep) @($forget, $unlabel) 'a draft is never closed'
    Assert-Calls (Invoke-Check $complete -Labels 'on-hold', $PrViewerTestLabel -AskedDaysAgo 30 -Sweep) @($forget, $unlabel) 'a PR on hold is never closed'

    # the team: asked, never given a date nor closed, a private membership included
    foreach ($who in @(@{ Pr = @{ author_association = 'MEMBER' }; Permission = 'read' }, @{ Pr = @{}; Permission = 'write' })) {
        Assert-Calls (Invoke-Check $complete -Pr $who.Pr -Permission $who.Permission) @($ask, $label) 'the team is asked too'
        Assert-Pr (-not $fake.Calls[0].Body.Contains('closed automatically')) 'The team is given no date.'
        Assert-Calls (Invoke-Check $complete -Pr $who.Pr -Permission $who.Permission -Labels $PrViewerTestLabel -AskedDaysAgo 30 -Sweep) @($renew) 'the team is never closed'
    }
    Assert-Calls (Invoke-Check $complete -Permission '' -Labels $PrViewerTestLabel -AskedDaysAgo 30 -Sweep) @($renew, $forget, $ask, $shut) 'an author GitHub does not know as a collaborator is outside'

    # one request at a time: the description first
    Assert-Calls (Invoke-Check 'No issue') @($ask, $label) 'an incomplete description is asked for first'
    Assert-Pr ($fake.Calls[0].Body.Contains($PrDescriptionMarker) -and $fake.Calls[1].Body -eq "labels[]=$PrDescriptionLabel") 'That request is the description''s.'
} finally {
    $env:GITHUB_REPOSITORY = $repoBefore
    Remove-Item function:gh
}

Write-Host 'Viewer test fixtures: all passed.'
