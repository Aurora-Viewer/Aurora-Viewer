# Rules of the viewer test check (AGENTS.md section 9, HUMANS.md "Viewer test
# check"): a pull request says that a person tried it in a viewer before a
# maintainer reads it, whoever wrote it (team decision, 2026-12-28). They
# follow the "Validated by the human" line of
# .github/pull_request_template.md: change both together. Pure functions, no
# GitHub call: scripts/check-pr-description.ps1 applies them,
# scripts/test-pr-viewer-test.ps1 tests them.
#
# The check reads what the author declares, it cannot know whether the test
# took place: that is the reviewer's to judge.

. "$PSScriptRoot/pr-description.ps1"

# Marker of the check's own comment, at its end: the comment opens with
# "## Changes requested", like the description check's.
$PrViewerTestMarker = '<!-- aurora-pr-viewer-test -->'
$PrViewerTestLabel = 'needs-viewer-test'
# An outside contributor's PR still without its test this long after the
# check's comment is closed. The team's PRs never are.
$PrViewerTestGraceDays = 7
# Asked of the PRs opened from this day on: many older ones were tested and
# say so in their own words, so they are never flagged.
$PrViewerTestSince = [datetime]::Parse('2026-12-30T00:00:00Z', [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]'AssumeUniversal, AdjustToUniversal')

# Whether a PR opened at $CreatedAt is asked for its viewer test.
function Test-PrViewerTestDue($CreatedAt) {
    (ConvertTo-PrUtc $CreatedAt) -ge $PrViewerTestSince
}

# The Tests section with its sub-headings: from its heading to the next one of
# the same level or higher (Get-PrSections cuts at each "###").
function Get-PrTestsText([string]$Body) {
    $key = Find-PrSection (Get-PrSections $Body) 'Tests'
    if ($null -eq $key) { return '' }
    $level = 0
    $text = New-Object System.Collections.Generic.List[string]
    foreach ($line in ((Remove-PrComments $Body) -split "\r?\n")) {
        if ($line -match '^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$') {
            $depth = $Matches[1].Length
            if ($level -and $depth -le $level) { break }
            if (-not $level -and $depth -in 2, 3 -and $Matches[2].Trim() -eq $key) { $level = $depth; continue }
        }
        if ($level) { $text.Add($line) }
    }
    $text -join "`n"
}

# The entries of a Tests section: a bullet, a box or a paragraph with its
# wrapped lines. Box: 'x', ' ' (left unticked) or '' (no box). An entry under a line
# that ends with a colon ("In world, by the human:") keeps that line's text as
# its Lead, and takes its box when it has none.
function Get-PrTestEntries([string]$Text) {
    $entries = New-Object System.Collections.Generic.List[object]
    $current = $null
    foreach ($raw in ($Text -split "\r?\n")) {
        if (-not $raw.Trim()) { $current = $null; continue }
        $line = $raw -replace "`t", '    '
        $indent = $line.Length - $line.TrimStart().Length
        if ($line -match '^\s*(?:(?:[-*+]|\d+[.)])\s+|(?=\[[ xX]\]))(?:\[([ xX])\]\s*)?(.*)$') {
            $box = ''
            if ($Matches[1]) { $box = $Matches[1].ToLowerInvariant() }
            $current = [pscustomobject]@{ Indent = $indent; Bullet = $true; Box = $box; Lead = ''; Text = $Matches[2].Trim() }
            $entries.Add($current)
        } elseif ($null -ne $current) {
            $current.Text += ' ' + $line.Trim()
        } else {
            $current = [pscustomobject]@{ Indent = $indent; Bullet = $false; Box = ''; Lead = ''; Text = ($line.Trim() -replace '^#+\s*', '') }
            $entries.Add($current)
        }
    }
    $lead = $null
    foreach ($e in $entries) {
        $under = $lead -and $e.Bullet -and (-not $lead.Bullet -or $e.Indent -gt $lead.Indent)
        if (-not $under) { $lead = $null }
        if ($under) {
            $e.Lead = $lead.Text
            if (-not $e.Box) { $e.Box = $lead.Box }
        } elseif ($e.Text -match ':[*_]{0,2}$') {
            $lead = $e
        }
    }
    $entries.ToArray()
}

# What makes an entry the one of a test by a person: the template's words, or
# a person who did it, or a test said to be in the viewer, in the demo or on
# the grid (without a demo variable: that is a scenario run, by an agent or a
# script as well as by a person).
$PrPersonTest = '(?i)\b(?:validated\s+(?:by|in|on|with)|human\s+(?:\w+\s+)?(?:validation|verification|review|test|check)|(?:by|from)\s+(?:the\s+|a\s+|an\s+)?(?:human|author|reporter|tester|user|hand|me)\b|manual(?:ly)?\b|the\s+tester\b|I\s+(?:\w+\s+)?(?:checked|tested|tried|looked|verified|confirmed)\b)'
$PrTestVerb = '(?i)\b(?:tested|tried|checked|validated|validation|verified|confirmed|reviewed|approved)\b'
$PrViewerPlace = '(?i)\b(?:grid|in[- ]?world|demo|viewer|headset|agni|aditi|second life|opensim)\b'

$PrMonth = '(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?'
# with dots, the year has four digits: "0.9.14" is a version
$PrDate = "(?i)(?:\b20\d\d-\d\d?-\d\d?|\b\d{1,2}[/.]\d{1,2}[/.]20\d\d\b|\b\d{1,2}/\d{1,2}/\d\d\b|\b$PrMonth\s+\d{1,2}(?:st|nd|rd|th)?\b(?:,?\s+20\d\d)?|\b$PrMonth\s+20\d\d\b|\b\d{1,2}(?:st|nd|rd|th)?\s+(?:of\s+)?$PrMonth\b(?:,?\s+20\d\d)?)"
# The ways authors say that the test is still to come.
$PrTestToCome = '(?i)(?:\bnot\s+(?:been\s+|yet\s+|manually\s+|human[- ])*(?:yet|tested|tried|validated|checked|verified|done|run)\b|\b(?:pending|awaiting|untested|to\s?do)\b|\bto\s+be\s+(?:done|tested|tried|checked|validated|verified)\b|\bstill\s+(?:needs?|to)\b|\bcould\s+(?:some|any)(?:one|body)\b)'
$PrNotApplicable = '(?i)(?:\bnot\s+applicable\b|\bn/a\b)'
$PrNoViewerEffect = '(?i)\b(?:no\s+(?:visible\s+)?effect\s+on|nothing\s+to\s+(?:see|test|try)\s+in)\s+the\s+viewer\b'
# "needs hardware I do not have: a VR headset": the hardware is named.
$PrMissingHardware = '(?i)\bhardware\b[^:\n]{0,60}:.*\w{2,}'

# One entry of the Tests section -> 'Done' (tried, or excused), 'NoDate',
# 'NoDetail' (not what was tried), 'ToCome', or $null (not a person's test).
# The line above it only tells who did it and where.
function Get-PrEntryState($Entry) {
    $text = [string]$Entry.Text
    $whole = "$($Entry.Lead) $text"
    if ($text -match $PrNoViewerEffect) { return 'Done' }
    $isTest = ($whole -match $PrPersonTest) -or
        (($whole -match $PrTestVerb) -and ($whole -match $PrViewerPlace) -and ($whole -notmatch 'AURORA_DEMO_'))
    if (-not $isTest) { return $null }
    if (($text -match $PrNotApplicable) -or ($text -match $PrMissingHardware)) { return 'Done' }
    $date = [regex]::Match($text, $PrDate)
    $toCome = [regex]::Match($text, $PrTestToCome)
    if ($toCome.Success) {
        # An unticked box that says "pending" is still to do. Otherwise the
        # words only limit a test when they follow its date ("2026-12-28, in
        # demo mode; not tested on the grid") or, in a ticked box, the place
        # it was done ("demo mode (not yet on the grid), 2026-12-28"). "Not
        # yet tested as of 2026-12-28" is still to do, ticked or not.
        if (-not $date.Success -or $Entry.Box -eq ' ') { return 'ToCome' }
        if ($toCome.Index -lt $date.Index) {
            $before = $text.Substring(0, $toCome.Index)
            # the line's own label ("Validated in-world:") names no place
            $label = [regex]::Match($before, '^[^:]*:').Value
            if ($label -match $PrPersonTest -or $label -match $PrTestVerb) { $before = $before.Substring($label.Length) }
            if (-not $Entry.Box -or $before -notmatch $PrViewerPlace) { return 'ToCome' }
        }
    }
    if (-not $date.Success) {
        if ($Entry.Box -eq ' ') { return 'ToCome' }
        return 'NoDate'
    }
    # something besides the template's words and the date
    $rest = $text -replace '(?i)^[*_]{0,2}validated by the human(?:\s+before the PR)?[*_]{0,2}\s*:?', '' -replace $PrDate, ''
    if ($rest -notmatch '[A-Za-z]{3,}') { return 'NoDetail' }
    'Done'
}

# What a body misses about its viewer test, as one Markdown sentence, or
# $null when it says that a person tried the change (or why nobody could).
function Get-PrViewerTestProblem([string]$Body) {
    $states = @(Get-PrTestEntries (Get-PrTestsText $Body) | ForEach-Object { Get-PrEntryState $_ })
    if ($states -contains 'Done') { return $null }
    if ($states -contains 'NoDetail') {
        return 'The line about the test in a viewer does not say what was tried: demo mode or the grid, what you did and what you saw.'
    }
    if ($states -contains 'NoDate') {
        return 'The line about the test in a viewer has no date.'
    }
    if ($states -contains 'ToCome') {
        return 'The description says that the test in a viewer is still to be done.'
    }
    'Nothing under `## Tests` says that a person tried this change in a viewer.'
}

$PrViewerTestLine = '- [x] Validated by the human before the PR: YYYY-MM-DD, demo mode (or on the grid): what you did and what you saw'

# The check's comment. $Author: the PR author's login, or $null. $Deadline:
# the date (yyyy-MM-dd) an outside contributor's PR is closed, or $null for
# the team.
function Format-PrViewerTestComment([string]$Problem, [string]$TemplateUrl, $Deadline, $Author) {
    $hello = 'Hi, and thank you for this pull request!'
    if ($Author) { $hello = "Hi @$Author, and thank you for this pull request!" }
    $lines = @(
        '## Changes requested',
        '',
        $hello,
        '',
        "Before a maintainer starts the review, we ask every author, the team included, to try their change in a viewer. $Problem",
        '',
        '**What to do:**',
        '',
        '1. Build this branch and follow your own "How to test" steps. Demo mode is enough when it shows the change (`AURORA_DEMO=1`); otherwise, on the grid.',
        "2. Edit the description of this pull request (the **...** menu of its first message, then **Edit**) and complete this line of the [template]($TemplateUrl) under ``## Tests``:",
        '',
        '   ```',
        "   $PrViewerTestLine",
        '   ```',
        '',
        'No new commit is needed: the check runs again on its own, and this comment disappears once the line is there.',
        '',
        '**When it does not fit:**',
        '',
        '- The change has no effect on the viewer (documentation, CI, scripts, tests): write `not applicable` on that line.',
        '- The test needs hardware you do not have: write `needs hardware I do not have:` on that line, and which one.',
        '- The test will not run for you: say so in a comment here, and we will look for a way together.'
    )
    if ($Deadline) {
        $lines += @(
            '- You need more time: convert the pull request to a draft. The date below then no longer counts, and you get a new one when it is ready for review.',
            '',
            "If the test is still missing on **$Deadline**, this pull request will be closed automatically, to keep the review queue readable. Nothing is lost: you can reopen it as soon as you have tried it."
        )
    }
    $lines += @('', 'Thanks again for contributing to Aurora!', '', $PrViewerTestMarker)
    $lines -join "`n"
}

function Format-PrViewerTestClose([string]$TemplateUrl, $Author) {
    $hello = 'Hi,'
    if ($Author) { $hello = "Hi @$Author," }
    @(
        "$hello this pull request is now closed automatically: $PrViewerTestGraceDays days after we asked, its description still does not say that the change was tried in a viewer.",
        '',
        "It is not a refusal, and your work is still here. Once you have tried it, complete the ``Validated by the human`` line of the description ([template]($TemplateUrl)), then reopen this pull request to have it reviewed.",
        '',
        'Thank you for your work on Aurora!',
        '',
        $PrViewerTestMarker
    ) -join "`n"
}
