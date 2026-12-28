# PR description check fixtures (scripts/tools/pr-description.ps1): bodies
# as authors write them, and the template itself. No GitHub call; the PR
# description workflow runs it on the pull requests that change the check.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-description.ps1"
function Assert-Pr([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Complete([string]$Body, [string]$Name) {
    $p = @(Get-PrDescriptionProblems $Body)
    Assert-Pr ($p.Count -eq 0) "$Name should be complete, got: $($p -join ' / ')"
}
function Assert-Misses([string]$Body, [string]$Name, [string[]]$Patterns) {
    $p = @(Get-PrDescriptionProblems $Body)
    Assert-Pr ($p.Count -eq $Patterns.Count) "$Name should miss $($Patterns.Count) parts, got $($p.Count): $($p -join ' / ')"
    foreach ($pattern in $Patterns) {
        # Contains, not -like: the backticks of the messages are -like's escape
        Assert-Pr ([bool]($p | Where-Object { $_.Contains($pattern) })) "$Name should miss '$pattern', got: $($p -join ' / ')"
    }
}

$good = @'
Refs #2089

## What it is for

In mouselook, a vehicle that steers toward the camera stops spinning.

## Legacy Viewer origin

Yes: `LLAgentCamera::calcFocusPositionTargetGlobal` (indra/newview/llagentcamera.cpp).

## What changes

- **Camera:** the mouselook heading stays a world direction.
- **Rendering:**

## How to test

1. Sit on a vehicle and enter mouselook.
   Expect: steering toward the camera turns the vehicle without spinning.
2. Leave mouselook. Expect: the camera returns behind the vehicle.

## Screenshots

## Tests

- [x] `scripts/check.ps1` green (fmt, clippy, tests)
- [ ] Demo scenarios:

## Limits and follow-up
'@
Assert-Complete $good 'a filled-in template'

# the template as GitHub opens it: every part missing
$template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../.github/pull_request_template.md'))
Assert-Misses $template 'the empty template' @('still the template''s `Closes #`', '`## What it is for`**: the heading is there', '`## Legacy Viewer origin`**: the heading is there', '`## What changes`**: it only holds', 'still unticked')

# every required heading is in the template, so the two cannot drift apart
$sections = Get-PrSections $template
foreach ($name in @($PrRequiredSections) + $PrTestSection) {
    Assert-Pr ($null -ne (Find-PrSection $sections $name)) "The template has no '## $name' heading."
}

# the issue line
Assert-Complete ($good -replace 'Refs #2089', 'No issue (follows #2063)') 'No issue with a note'
Assert-Complete ($good -replace 'Refs #2089', 'Closes #12') 'Closes'
Assert-Complete ($good -replace 'Refs #2089', 'Fixes Aurora-Viewer/Aurora-Viewer#12') 'a cross-repository reference'
Assert-Complete ($good -replace 'Refs #2089', 'Refs https://github.com/Aurora-Viewer/Aurora-Viewer/issues/12') 'an issue link'
Assert-Misses ($good -replace 'Refs #2089', 'Closes #') 'the template issue line left as is' @('still the template''s `Closes #`')
Assert-Misses ($good -replace 'Refs #2089', 'Follow-up to #2620.') 'a follow-up sentence' @('put `Refs #2620` on the first line')
Assert-Misses ($good -replace 'Refs #2089', '<!-- Refs #1 -->') 'an issue line in a comment' @('`No issue` is perfectly fine')

# headings: "###", a longer wording, the past tense
Assert-Complete ($good -replace '(?m)^## ', '### ') 'level 3 headings'
Assert-Complete ($good -replace '## Tests', '## Tests and validation' -replace '## What changes', '## What changed') 'longer headings'
Assert-Misses ($good -replace '## Legacy Viewer origin', '## Origin') 'a renamed section' @('`## Legacy Viewer origin`**: this heading is missing (headings found: `## What it is for`, `## Origin`')

# sections left as the template has them
Assert-Misses ($good -replace 'In mouselook, a vehicle that steers toward the camera stops spinning\.', '<!-- 2 or 3 simple sentences. -->') 'an empty purpose' @('`## What it is for`**: the heading is there')
Assert-Misses ($good -replace '- \*\*Camera:\*\* the mouselook heading stays a world direction\.', '- **Interface:**') 'area placeholders only' @('it only holds the template''s empty bullets (`- **Interface:**`, `- **Rendering:**`)')
Assert-Misses ($good -replace '- \[x\] `scripts/check.ps1`', '- [ ] `scripts/check.ps1`') 'Tests boxes left unticked' @('still unticked')

# Tests written by the author, with or without boxes
Assert-Complete ($good -replace '- \[x\] `scripts/check.ps1` green \(fmt, clippy, tests\)', '- `scripts/check.ps1`: 7,956 passed, zero failures.') 'Tests as bullets'
Assert-Complete ($good -replace '- \[x\] `scripts/check.ps1` green \(fmt, clippy, tests\)', '- [ ] Validated by the human before the PR: 2026-11-08, tested on the grid.') 'an unticked box the author completed'
Assert-Complete ($good -replace '(?s)## Legacy Viewer origin\s+Yes:[^\n]+', "## Legacy Viewer origin`n`nNo.") 'a short "no" origin'

# no heading at all: one point, not four
Assert-Misses "Refs #1`n`nFixes the thing, tested in demo." 'a body with no heading' @('no `##` heading at all')
Assert-Pr ((@(Get-PrDescriptionProblems 'No issue')[0]).Contains('TEMPLATE_URL')) 'The no-heading point links the template.'

# the comment
$comment = Format-PrDescriptionComment @('A.', 'See [it](TEMPLATE_URL).') 'https://example.org/t' '2026-11-11' 'someone'
Assert-Pr ($comment.StartsWith('## Changes requested')) 'The comment must open with "## Changes requested" (Aurora Tools PR panel).'
Assert-Pr ($comment.TrimEnd().EndsWith($PrDescriptionMarker)) 'The comment must end with its marker.'
Assert-Pr ($comment -match '(?m)^1\. A\.$' -and $comment.Contains('2. See [it](https://example.org/t).')) 'The comment numbers each missing part and links the template.'
Assert-Pr ($comment.Contains('Hi @someone') -and $comment.Contains('2 things')) 'The comment greets the author and counts the points.'
Assert-Pr ($comment -match '2026-11-11') 'An outside contributor is given the closing date.'
Assert-Pr ((Format-PrDescriptionComment @('A.') 'u' $null) -notmatch 'closed') 'A team PR is never threatened with a close.'
Assert-Pr ((Format-PrDescriptionClose 'u' 'someone').Contains($PrDescriptionMarker) -and (Format-PrDescriptionClose 'u' 'someone').Contains('Hi @someone')) 'The closing comment greets the author and carries the marker.'

# who is never closed
Assert-Pr ((Test-PrTeamAuthor 'MEMBER') -and (Test-PrTeamAuthor 'OWNER') -and (Test-PrTeamAuthor 'COLLABORATOR')) 'The team is never closed.'
Assert-Pr (-not (Test-PrTeamAuthor 'CONTRIBUTOR') -and -not (Test-PrTeamAuthor 'FIRST_TIME_CONTRIBUTOR') -and -not (Test-PrTeamAuthor 'NONE')) 'Outside contributors may be closed.'

# GitHub refuses a label description over 100 characters: the workflow creates
# its labels itself, so a longer one fails the first PR that needs it
$labelLines = @(Select-String -Path (Join-Path $PSScriptRoot 'setup-labels.ps1'), (Join-Path $PSScriptRoot 'check-pr-description.ps1') -Pattern "(?:Desc = |Label\s+= )'([^']+)'" -AllMatches)
foreach ($m in $labelLines.Matches) {
    $d = $m.Groups[1].Value
    Assert-Pr ($d.Length -le 100) "Label description over 100 characters ($($d.Length)): $d"
}
# the two labels the workflow creates have the text of setup-labels.ps1
$checkLabels = @($labelLines | Where-Object { $_.Filename -eq 'check-pr-description.ps1' } | ForEach-Object { $_.Matches[0].Groups[1].Value })
$setupLabels = @($labelLines | Where-Object { $_.Filename -eq 'setup-labels.ps1' } | ForEach-Object { $_.Matches[0].Groups[1].Value })
Assert-Pr ($checkLabels.Count -eq 2) "Two label descriptions expected in check-pr-description.ps1, got $($checkLabels.Count)."
foreach ($d in $checkLabels) { Assert-Pr ($setupLabels -contains $d) "setup-labels.ps1 does not have the label description: $d" }

# -BodyFile with a relative path: read from PowerShell's location, not from
# the process's directory (Set-Location does not move that one), where a file
# of the same name is another description
$work = Join-Path ([IO.Path]::GetTempPath()) "pr-description-test-$([Guid]::NewGuid().ToString('N'))"
$processDirectory = [Environment]::CurrentDirectory
try {
    foreach ($folder in 'here', 'elsewhere') { New-Item -ItemType Directory -Path (Join-Path $work "$folder/drafts") -Force | Out-Null }
    # complete for both checks: the local one also asks for the viewer test
    $tried = $good -replace '- \[ \] Demo scenarios:', '- [x] Validated by the human before the PR: 2026-11-08, on the grid: the steps above'
    [IO.File]::WriteAllText((Join-Path $work 'here/drafts/pr.md'), $tried)
    [IO.File]::WriteAllText((Join-Path $work 'here/drafts/untried.md'), $good)
    [IO.File]::WriteAllText((Join-Path $work 'elsewhere/drafts/pr.md'), $template)
    [Environment]::CurrentDirectory = Join-Path $work 'elsewhere'
    Push-Location (Join-Path $work 'here')
    try {
        & "$PSScriptRoot/check-pr-description.ps1" -BodyFile drafts/pr.md 6>$null
        Assert-Pr ($LASTEXITCODE -eq 0) 'A relative -BodyFile must be read from the PowerShell location, not from the process directory.'
        $said = (& "$PSScriptRoot/check-pr-description.ps1" -BodyFile drafts/untried.md 6>&1 | Out-String)
        Assert-Pr ($LASTEXITCODE -eq 1 -and $said.Contains('Viewer test')) "A draft with no viewer test must be refused, got: $said"
        $refused = $null
        try { & "$PSScriptRoot/check-pr-description.ps1" -BodyFile drafts/missing.md 6>$null } catch { $refused = $_.Exception.Message }
        Assert-Pr ($refused -and $refused.Contains('not found') -and $refused.Contains('missing.md')) "A missing -BodyFile must be refused by name, got: $refused"
    } finally {
        Pop-Location
    }
} finally {
    [Environment]::CurrentDirectory = $processDirectory
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

# How to test: the testers' steps (Aurora Hub's Test bench reads them)
$noTest = $good -replace '(?s)## How to test.*?(?=## Screenshots)', ''
Assert-Misses $noTest 'a PR on an issue with no How to test' @('`## How to test`**: this pull request closes or refers to an issue')
Assert-Complete ($noTest -replace 'Refs #2089', 'No issue') 'no How to test, with no issue'
$emptyTest = $good -replace '(?s)(## How to test\s*).*?(?=## Screenshots)', "`$1<!-- the template's guidance -->`n`n"
Assert-Misses $emptyTest 'an empty How to test' @('`## How to test`**: the heading is there')
Assert-Complete ($emptyTest -replace 'Refs #2089', 'No issue') 'an empty How to test, with no issue'
foreach ($na in @('Not applicable: a CI change.', 'N/A', 'None, docs only.')) {
    Assert-Complete ($good -replace '(?s)(## How to test\s*).*?(?=## Screenshots)', "`$1$na`n`n") "How to test: $na"
}
$prose = $good -replace '(?s)(## How to test\s*).*?(?=## Screenshots)', "`$1Open the map and look at it.`n`n"
Assert-Misses $prose 'How to test without numbered steps' @('no numbered step was found')
# with no issue the section is optional: text without steps is left as written
Assert-Complete ($prose -replace 'Refs #2089', 'No issue') 'How to test without numbered steps, with no issue'
$noExpect = $good -replace '   Expect: steering toward the camera turns the vehicle without spinning.\r?\n', ''
Assert-Misses $noExpect 'a step with no Expect' @('step 1 has no `Expect:` line')
$noneExpect = $noExpect -replace ' Expect: the camera returns behind the vehicle.', ''
Assert-Misses $noneExpect 'two steps with no Expect' @('steps 1, 2 have no `Expect:` line')
# a No issue PR's steps are still checked when it has them
Assert-Misses ($noExpect -replace 'Refs #2089', 'No issue') 'a step with no Expect, with no issue' @('step 1 has no `Expect:` line')

# a PR opened before the rule started is never asked for it
Assert-Pr (@(Get-PrDescriptionProblems $noTest $false).Count -eq 0) 'an older PR is not asked for How to test'
Assert-Pr (@(Get-PrDescriptionProblems $noExpect $false).Count -eq 0) 'an older PR''s steps are not checked'
Assert-Pr (-not (Test-PrTestStepsDue ([datetime]'2026-12-08T23:59:59Z'))) 'the day before the rule'
Assert-Pr (Test-PrTestStepsDue ([datetime]'2026-12-09T00:00:00Z')) 'the day the rule starts'

# the steps as the Hub reads them
$steps = @(Get-PrTestSteps (Get-PrSections $good)['How to test'])
Assert-Pr ($steps.Count -eq 2) "two steps expected, got $($steps.Count)"
Assert-Pr ($steps[0].Step -eq 'Sit on a vehicle and enter mouselook.') "step 1: $($steps[0].Step)"
Assert-Pr ($steps[0].Expect -eq 'steering toward the camera turns the vehicle without spinning.') "expect 1: $($steps[0].Expect)"
Assert-Pr ($steps[1].Step -eq 'Leave mouselook.' -and $steps[1].Expect -eq 'the camera returns behind the vehicle.') "step 2: $($steps[1].Step) / $($steps[1].Expect)"
$wrapped = @(Get-PrTestSteps "Before.`n1) Open the map`n   on a busy region.`n   Expected: it shows`n   within a second.")
Assert-Pr ($wrapped.Count -eq 1 -and $wrapped[0].Step -eq 'Open the map on a busy region.' -and $wrapped[0].Expect -eq 'it shows within a second.') "wrapped: $($wrapped[0].Step) / $($wrapped[0].Expect)"

# the ways authors write the steps: each counts, as the Hub will read it
function Steps([string]$Section) { @(Get-PrTestSteps $Section) }
function Assert-Steps([string]$Section, [string[]]$Expected, [string]$Name) {
    $got = @(Steps $Section | ForEach-Object { "$($_.Number)|$($_.Step)|$($_.Expect)" })
    Assert-Pr (($got -join ' / ') -eq ($Expected -join ' / ')) "$Name`: got $($got -join ' / ')"
}
Assert-Steps "1. Open the map.`n   **Expect:** it shows." @('1|Open the map.|it shows.') 'bold Expect on its own line'
Assert-Steps "1. Open the map. **Expect**: it shows." @('1|Open the map.|it shows.') 'bold Expect inline'
Assert-Steps "1. Open the map.`n   _Expected result:_ it shows." @('1|Open the map.|it shows.') 'italic Expected result'
Assert-Steps "1. Open the map.`n   Expected results:`n   - it shows`n   - fast" @('1|Open the map.|it shows fast') 'Expect with its text on the next lines'
Assert-Steps "1. Open the map.`n   > Expected behaviour: it shows." @('1|Open the map.|it shows.') 'a quoted Expected behaviour'
Assert-Steps "1. A.`n   Expect: a.`n1. B.`n   Expect: b." @('1|A.|a.', '2|B.|b.') 'a list numbered 1. throughout'
Assert-Steps "1. Open preferences.`n   1. Click Graphics.`n   2. Set Ultra.`n   Expect: it applies.`n2. Close them. Expect: saved." @('1|Open preferences. 1. Click Graphics. 2. Set Ultra.|it applies.', '2|Close them.|saved.') 'sub-steps belong to their step'
Assert-Steps "1. Run it:`n   ```````n   2. not a step`n   ```````n   Expect: it runs." @('1|Run it: 2. not a step|it runs.') 'a fenced block belongs to its step'
Assert-Steps "1. Open it. Expect: it shows.`n`nThis only applies on Windows." @('1|Open it.|it shows.') 'a note after the list'
Assert-Steps "1. Set AURORA_DEMO=1 and *start* it. Expect: the demo_world loads." @('1|Set AURORA_DEMO=1 and *start* it.|the demo_world loads.') 'the text as written'
Assert-Steps "1. Check the result: it is shown.`n   Expect: no error." @('1|Check the result: it is shown.|no error.') 'result inside a step is the step''s'
Assert-Steps "1. Open it.`n   Result: it opens." @('1|Open it.|it opens.') 'Result on its own line'
Assert-Steps "1. Open it.`n   Expected behavior: it opens." @('1|Open it.|it opens.') 'Expected behavior, US spelling'
Assert-Steps "1. Open it. Expect: it opens`n`n   and stays open." @('1|Open it.|it opens and stays open.') 'indented text after a blank line continues the expectation'
Assert-Steps "1. Open it. Expect: it opens.`n`n- a note" @('1|Open it.|it opens.') 'an unindented bullet after a blank line is left out'
Assert-Steps "1. Run:`n   ~~~`n   2. no`n   ~~~`n   Expect: ok." @('1|Run: 2. no|ok.') 'a tilde fence'
Assert-Steps "1. Run:`n   ```````n   2. no`n   Expect: no" @('1|Run: 2. no Expect: no|') 'an unclosed fence keeps the rest in its step'
foreach ($na in @('No.', '_Not applicable._', '- N/A', 'Nothing to test: docs only.')) {
    Assert-Complete ($good -replace '(?s)(## How to test\s*).*?(?=## Screenshots)', "`$1$na`n`n") "How to test: $na"
}
# a first line that only starts like "none", with steps after it: the steps are checked
$noneThen = $good -replace '(?s)(## How to test\s*).*?(?=## Screenshots)', "`$1None of this on Linux; on Windows:`n`n1. Open it.`n`n"
Assert-Misses $noneThen 'steps after a None line' @('step 1 has no `Expect:` line')
# a heading ending with a question mark is the section
Assert-Complete ($good -replace '## How to test', '## How to test?') 'How to test?'
# created_at, as Windows PowerShell 5.1 (a string) and PowerShell 7 (a DateTime) give it
Assert-Pr (-not (Test-PrTestStepsDue '2026-12-08T23:59:59Z')) 'the day before, as a string'
Assert-Pr (Test-PrTestStepsDue '2026-12-09T00:00:01Z') 'the day the rule starts, as a string'
Assert-Pr (Test-PrTestStepsDue ([datetime]::SpecifyKind([datetime]'2026-12-09T00:00:01', 'Utc'))) 'as a DateTime'

Write-Host 'PR description fixtures: all passed.'
