<#
.SYNOPSIS
    Reopens an issue when its reporter answers after the team closed it as
    "not planned" (HUMANS.md "Issue reopen"), run by the Issue reopen
    workflow on every new issue comment. The closing comments of those
    issues (no answer, too old, old crash report) say that a reply reopens
    them, and a reporter cannot reopen an issue a maintainer closed.

    An issue is reopened when all of this holds:
    - it was closed as "not planned" when the comment was written, and still
      is: one closed as completed or as a duplicate is left alone, since the
      usual reply there is a thank you;
    - the comment is the reporter's own, and the reporter is not of the team
      (the team has the Reopen button);
    - someone of the team closed it: whoever closes their own issue can
      reopen it, and Crash triage falls back to "not planned" for a
      duplicate;
    - this workflow never reopened it before: when the team closes it again,
      that stands, and no exchange of replies can loop.

    The text of the comment is never read: only who wrote it, and when.

.EXAMPLE
    ./scripts/issue-reopen.ps1 -Issue 4857
    What a reply of its reporter would do now: writes nothing.

.EXAMPLE
    ./scripts/issue-reopen.ps1 -EventPath $env:GITHUB_EVENT_PATH
    (the workflow, on an issue_comment event: GH_TOKEN with the issues
    permission)
#>
param(
    [int]$Issue,
    [string]$EventPath
)
$ErrorActionPreference = 'Stop'
if (-not $Issue -and -not $EventPath) { throw 'Give -Issue <n>, or -EventPath <file> (the workflow).' }

$repo = $env:GITHUB_REPOSITORY
if (-not $repo) {
    # a local run (the workflow sets GITHUB_REPOSITORY): Get-MainRepo, from
    # common.ps1, which sets the error preference back to Continue
    . "$PSScriptRoot/common.ps1"
    $repo = Get-MainRepo $PSScriptRoot
    $ErrorActionPreference = 'Stop'
}
if ($repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z') { throw 'The repository name is missing or has an unexpected shape.' }

$reply = 'Thank you for your reply: this issue is open again, and the team will read it. ' +
    'If your reply does not say it, please add the version of Aurora Viewer you use now (Help > About).' +
    "`n`n<sub>Posted by the Issue reopen workflow.</sub>"

function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args[0]) $($args[1]) failed." }
    $output
}

# GitHub's times: PowerShell 7 reads them from JSON as dates, 5.1 as text.
function ConvertTo-Utc($Value) {
    if ($Value -is [datetime]) { return $Value.ToUniversalTime() }
    [datetime]::Parse([string]$Value, [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]'AssumeUniversal, AdjustToUniversal')
}

# Why a comment on this issue reopens nothing, or '' when it does.
# $Association: the author's place in the repository, as GitHub gives it.
function Get-Refusal($Row, [string]$Association, [datetime]$Written) {
    if ($Row.pull_request) { return 'it is a pull request' }
    if ($Row.state -ne 'closed') { return 'it is open' }
    if ($Row.state_reason -ne 'not_planned') { return "it was closed as $($Row.state_reason), not as not_planned" }
    if ($Association -in 'OWNER', 'MEMBER', 'COLLABORATOR') { return 'its reporter is of the team, and can reopen it' }
    if ($Row.closed_by -and $Row.closed_by.id -eq $Row.user.id) { return 'its reporter closed it, and can reopen it' }
    if ($Row.closed_by -and $Row.closed_by.type -eq 'Bot') { return 'a workflow closed it, as a duplicate' }
    if ((ConvertTo-Utc $Row.closed_at) -gt $Written) { return 'it was closed after the comment' }
    # @csv: no quotes in the filter, which Windows PowerShell 5.1 would drop
    $events = @(Invoke-Gh api "repos/$repo/issues/$($Row.number)/events?per_page=100" --paginate --jq '.[] | [.event, .actor.login] | @csv')
    if ($events -contains '"reopened","github-actions[bot]"') { return 'this workflow already reopened it once' }
    ''
}

# --- report only
if (-not $EventPath) {
    $row = Invoke-Gh api "repos/$repo/issues/$Issue" | Out-String | ConvertFrom-Json
    $why = Get-Refusal $row $row.author_association ([datetime]::UtcNow)
    if ($why) { Write-Host "A reply of its reporter would not reopen #${Issue}: $why." }
    else { Write-Host "A reply of its reporter would reopen #$Issue." }
    Write-Host 'Nothing was written.'
    exit 0
}

# --- the workflow: an issue_comment event
$payload = Get-Content -Raw -Encoding UTF8 -LiteralPath $EventPath | ConvertFrom-Json
$comment = $payload.comment
$number = [int]$payload.issue.number
if (-not $number -or -not $comment.user.id) { throw 'The event has no comment or no issue.' }
if ($comment.user.id -ne $payload.issue.user.id) { Write-Host "#${number} stays as it is: the comment is not its reporter's."; exit 0 }
# as it was when the comment was written: a reporter's last word on an issue
# still open does not undo the closing that follows
if ($payload.issue.state -ne 'closed') { Write-Host "#${number} stays as it is: it was open when the comment was written."; exit 0 }

# as it is now: a maintainer may have been faster
$row = Invoke-Gh api "repos/$repo/issues/$number" | Out-String | ConvertFrom-Json
$why = Get-Refusal $row $comment.author_association (ConvertTo-Utc $comment.created_at)
if ($why) { Write-Host "#${number} stays as it is: $why."; exit 0 }

$state = Invoke-Gh api -X PATCH "repos/$repo/issues/$number" -f state=open --jq .state
if ($state -ne 'open') { throw "GitHub did not reopen #$number." }
Write-Host "#$number reopened."
Invoke-Gh api -X POST "repos/$repo/issues/$number/comments" -f "body=$reply" | Out-Null
Write-Host 'Reporter told on the issue.'
exit 0
