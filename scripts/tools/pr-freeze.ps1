# Rules of the bugfix freeze (HUMANS.md "Bugfix freeze", AGENTS.md section 9,
# the on-hold label): while the freeze is on, a new pull request that is not
# a bugfix is put on hold with one comment. Pure functions, no GitHub call:
# scripts/pr-freeze.ps1 applies them, scripts/test-pr-freeze.ps1 tests them.

$PrFreezeLabel = 'on-hold'
# Marker of the freeze's own comment, at its end. A PR that already has a
# freeze comment is never put on hold again: a maintainer who removes the
# label has decided.
$PrFreezeMarker = '<!-- aurora-bugfix-freeze -->'
# The words of every freeze comment, the ones posted by hand on 2026-12-09
# (before the workflow, without the marker) included.
$PrFreezeWords = 'Aurora is in a bugfix-only freeze'
# The title types that pass: a fix, a performance fix (performance problems
# are bugs, AGENTS.md section 15), and a revert (it undoes a change that
# broke something).
$PrFreezeTypes = @('fix', 'perf', 'revert')
# A PR that links an issue of these types and no Bug issue is a feature,
# whatever its title says.
$PrFreezeFeatureIssueTypes = @('Feature', 'Epic')

# The type a title starts with: `fix(ui): ...`, `perf: ...`, `feat(render)!: ...`,
# or a plain first word (`Fix the menu`, `Revert "feat(ui): ..."`), lower case.
function Get-PrTitleType([string]$Title) {
    if (-not $Title) { return '' }
    $t = $Title.Trim()
    if ($t -match '^([A-Za-z]+)\s*(\([^)]*\))?\s*!?\s*:') { return $Matches[1].ToLowerInvariant() }
    if ($t -match '^([A-Za-z]+)\b') { return $Matches[1].ToLowerInvariant() }
    ''
}

# The issues of this repository a body links on a Closes / Fixes / Refs
# line, as numbers (`Closes #12`, `Refs https://github.com/<repo>/issues/12`).
function Get-PrFreezeIssueNumbers([string]$Body, [string]$Repo) {
    if (-not $Body) { return @() }
    $clean = [regex]::Replace($Body, '(?s)<!--.*?-->', '')
    $url = 'https://github\.com/' + [regex]::Escape($Repo) + '/issues/'
    $pattern = '(?im)^\s*(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?|refs?)\s*:?\s+(?:#|' + $url + ')(\d+)\b'
    @([regex]::Matches($clean, $pattern) | ForEach-Object { [int]$_.Groups[1].Value } | Select-Object -Unique)
}

# Whether a PR is put on hold, and why (one short English sentence for the
# log). $IssueTypes: the types of the issues it links (Bug, Feature, Task,
# Epic, or '' for an issue with no type yet).
function Get-PrFreezeVerdict([string]$Title, [string[]]$IssueTypes) {
    $type = Get-PrTitleType $Title
    if ($PrFreezeTypes -notcontains $type) {
        $shown = $type
        if (-not $shown) { $shown = 'none' }
        return [pscustomobject]@{ Hold = $true; Reason = "title type '$shown' is not a bugfix" }
    }
    $types = @($IssueTypes | Where-Object { $_ })
    $feature = @($types | Where-Object { $PrFreezeFeatureIssueTypes -contains $_ } | Select-Object -Unique)
    if ($feature.Count -and $types -notcontains 'Bug') {
        return [pscustomobject]@{ Hold = $true; Reason = "'$type' title, but it links a $($feature -join ' / ') issue and no Bug issue" }
    }
    [pscustomobject]@{ Hold = $false; Reason = "'$type' title" }
}

# Whether a comment is a freeze comment: the workflow's, or one a maintainer
# posted, never an outside contributor's (who could otherwise write the words
# to keep their PR off hold).
function Test-PrFreezeComment([string]$Body, [string]$Login, [string]$Association) {
    if (-not $Body -or -not ($Body.Contains($PrFreezeMarker) -or $Body.Contains($PrFreezeWords))) { return $false }
    ($Login -eq 'github-actions[bot]') -or ($Association -in @('OWNER', 'MEMBER', 'COLLABORATOR'))
}

# The freeze's comment. $Author: the PR author's login, or $null.
function Format-PrFreezeComment($Author) {
    $hello = 'Hi, and thank you for this pull request!'
    if ($Author) { $hello = "Hi @$Author, and thank you for this pull request!" }
    @(
        $hello,
        '',
        'This PR is on hold: Aurora is in a bugfix-only freeze until the major bugs are fixed (black screen on Mac, weather performance, general performance, DLSS / ray tracing artifacts). Feature PRs are not reviewed or merged during the freeze. This PR is not closed: it will be reviewed once the freeze is over.',
        '',
        'If it does fix a bug, say so in a comment, with the issue it fixes: a maintainer will check it and remove the label.',
        '',
        'Thank you for your patience.',
        '',
        $PrFreezeMarker
    ) -join "`n"
}
