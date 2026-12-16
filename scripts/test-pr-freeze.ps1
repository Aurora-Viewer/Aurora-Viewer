# Bugfix freeze fixtures (scripts/tools/pr-freeze.ps1): titles and bodies as
# authors write them. No GitHub call; the PR description workflow runs it on
# the pull requests that change the freeze.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-freeze.ps1"
function Assert-Freeze([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Hold([string]$Title, [string[]]$Types, [bool]$Hold, [string]$Name) {
    $v = Get-PrFreezeVerdict $Title $Types
    Assert-Freeze ($v.Hold -eq $Hold) "$Name should $(if ($Hold) { 'be held' } else { 'pass' }), got: $($v.Reason)"
}

# title types
foreach ($case in @(
        @('fix(ui): keep the menu open', 'fix'),
        @('perf(render): cheaper shadows', 'perf'),
        @('feat(avatar)!: a new poser', 'feat'),
        @('fix : a space before the colon', 'fix'),
        @('Fix consecutive emoji shortcode conversion', 'fix'),
        @('Revert "feat(ui): tear-off menus"', 'revert'),
        @('chore(deps): bump x from 1 to 2', 'chore'),
        @('Add dry interiors for underwater rooms', 'add'),
        @('  ', ''),
        @('#42 is broken', ''))) {
    $got = Get-PrTitleType $case[0]
    Assert-Freeze ($got -eq $case[1]) "Type of '$($case[0])' should be '$($case[1])', got '$got'"
}

# what is held
Assert-Hold 'fix(ui): keep the menu open' @() $false 'a fix with no issue'
Assert-Hold 'perf(render): cheaper shadows' @('Bug') $false 'a perf fix of a Bug'
Assert-Hold 'Revert "feat(ui): tear-off menus"' @() $false 'a revert'
Assert-Hold 'Fix the search' @('') $false 'a plain Fix title, its issue not typed yet'
Assert-Hold 'fix(ui): menus scroll' @('', 'Task') $false 'a fix of untyped and Task issues'
Assert-Hold 'feat(ui): tear-off menus' @() $true 'a feature'
Assert-Hold 'feat(ui): tear-off menus' @('Bug') $true 'a feature linked to a Bug: the title decides'
Assert-Hold 'docs(tooling): attribution fixes' @() $true 'docs'
Assert-Hold 'chore(tooling): a security pipeline' @() $true 'chore'
Assert-Hold 'Add independent Now Playing chat color' @() $true 'a plain title that is not a fix'
Assert-Hold '' @() $true 'no title'
Assert-Hold 'fix(inventory): delete links in Replace links' @('Feature') $true 'a fix linked to a Feature only'
Assert-Hold 'fix(ui): one Japanese term per concept' @('Epic', '') $true 'a fix linked to an Epic and an untyped issue'
Assert-Hold 'fix(ui): menus scroll' @('Feature', 'Bug') $false 'a fix linked to a Feature and a Bug'

# linked issues
$repo = 'Aurora-Viewer/Aurora-Viewer'
$body = @'
Closes #12
Refs #34
refs: https://github.com/Aurora-Viewer/Aurora-Viewer/issues/56
Fixes #12
Refs https://github.com/someone/else/issues/78
<!-- Closes #90 -->

## What it is for

Mentions #99 in passing, and "see #100".
'@
$got = (@(Get-PrFreezeIssueNumbers $body $repo) | Sort-Object) -join ','
Assert-Freeze ($got -eq '12,34,56') "Issue numbers should be 12,34,56, got '$got'"
Assert-Freeze (@(Get-PrFreezeIssueNumbers "No issue`n`n## What it is for" $repo).Count -eq 0) 'No issue links none'
Assert-Freeze (@(Get-PrFreezeIssueNumbers '' $repo).Count -eq 0) 'an empty body links none'

# freeze comments: the workflow's, a maintainer's by hand, never an outsider's
$manual = 'This PR is on hold: Aurora is in a bugfix-only freeze until the major bugs are fixed.'
Assert-Freeze (Test-PrFreezeComment (Format-PrFreezeComment 'someone') 'github-actions[bot]' 'NONE') 'the workflow''s comment'
Assert-Freeze (Test-PrFreezeComment $manual 'a-maintainer' 'MEMBER') 'a maintainer''s comment posted by hand'
Assert-Freeze (Test-PrFreezeComment $manual 'the-owner' 'OWNER') 'the owner''s comment'
Assert-Freeze (-not (Test-PrFreezeComment $manual 'an-author' 'CONTRIBUTOR')) 'an outside contributor writing the words'
Assert-Freeze (-not (Test-PrFreezeComment "x $PrFreezeMarker" 'an-author' 'NONE')) 'an outsider pasting the marker'
Assert-Freeze (-not (Test-PrFreezeComment 'Looks good!' 'a-maintainer' 'MEMBER')) 'another comment'

# the comment names the author, ends with the marker, says how to get out
$c = Format-PrFreezeComment 'someone'
Assert-Freeze ($c.StartsWith('Hi @someone,')) 'the comment greets the author'
Assert-Freeze ($c.TrimEnd().EndsWith($PrFreezeMarker)) 'the comment ends with the marker'
Assert-Freeze ($c.Contains($PrFreezeWords)) 'the comment holds the freeze words'
Assert-Freeze ((Format-PrFreezeComment $null).StartsWith('Hi, and thank you')) 'no author'

Write-Host 'Bugfix freeze fixtures: all passed.'
