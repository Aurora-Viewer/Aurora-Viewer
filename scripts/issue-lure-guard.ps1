<#
.SYNOPSIS
    Issue lure guard (HUMANS.md "Issue lure guard"), run by the Issue lure
    guard workflow on every issue comment written or edited: a comment on
    someone else's issue, from an account outside the team that is a few
    days old at most, with a link to a file to download, is hidden as spam,
    and so is one from an account of any age that gives a command to paste
    that downloads and runs something; the reporter gets a warning on the
    issue and the team a message on Discord. It never blocks an account:
    that stays an admin's decision.
    Rules in scripts/tools/issue-lure-guard.ps1.

    The comment is read from the event file or through the API, as data:
    its text never reaches a command line, is never run, and nothing of it
    is printed or sent on (only the reason of a match and the host of a
    link, of a fixed shape). No link is ever opened.

.EXAMPLE
    ./scripts/issue-lure-guard.ps1 -Comment 7251068172
    What the rule says of one comment (the number at the end of its link):
    writes nothing.

.EXAMPLE
    ./scripts/issue-lure-guard.ps1 -Since 2026-11-20
    The same for every issue comment written or edited since that day, to
    see what the guard would have hidden: writes nothing.

.EXAMPLE
    ./scripts/issue-lure-guard.ps1 -EventPath $env:GITHUB_EVENT_PATH
    (the workflow, on an issue_comment event: GH_TOKEN with the issues
    permission, LURE_GUARD_DISCORD_WEBHOOK for the team's alert)

.EXAMPLE
    ./scripts/issue-lure-guard.ps1 -TestAlert
    (the workflow, run by hand with "test alert" ticked: sends a test
    message to the team's Discord channel, to check the secret)
#>
param(
    [long]$Comment,
    [string]$Since,
    [string]$EventPath,
    [switch]$TestAlert
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/issue-lure-guard.ps1"
if (-not $Comment -and -not $Since -and -not $EventPath -and -not $TestAlert) { throw 'Give -Comment <id>, -Since <yyyy-MM-dd>, -TestAlert, or -EventPath <file> (the workflow).' }

# The team's alert, on Discord. The address is a secret: it is checked to be
# a Discord webhook, so that it is never sent to another host, and no error
# text that could carry it is printed. Returns whether the message was sent.
function Send-Alert([string]$Text) {
    $webhook = [string]$env:LURE_GUARD_DISCORD_WEBHOOK
    if (-not $webhook) {
        Write-Host '::warning::No LURE_GUARD_DISCORD_WEBHOOK secret: the team was not alerted on Discord.'
        return $false
    }
    if (-not (Test-LureWebhook $webhook)) {
        Write-Host '::error::LURE_GUARD_DISCORD_WEBHOOK is not a Discord webhook address: nothing was sent.'
        return $false
    }
    # Discord pings only what this list allows. The alert of a lure starts
    # with @here and holds no other "@" (Test-LurePing): then, and only
    # then, "everyone" is allowed, which is Discord's name for @everyone and
    # @here. Any other text, the test alert included, pings nobody.
    $mentions = @()
    if (Test-LurePing $Text) { $mentions = @('everyone') }
    $message = @{
        content          = $Text
        allowed_mentions = @{ parse = $mentions }
        # no preview of the link to the comment
        flags            = 4
    } | ConvertTo-Json -Compress -Depth 4
    try {
        Invoke-RestMethod -Method Post -Uri $webhook -ContentType 'application/json; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($message)) -TimeoutSec 20 | Out-Null
        Write-Host 'Team alerted on Discord.'
        return $true
    } catch {
        Write-Host '::error::The Discord alert could not be sent.'
        return $false
    }
}

if ($TestAlert) {
    $sent = Send-Alert (Format-LureTestAlert ([string]$env:GITHUB_REPOSITORY))
    if (-not $sent) { exit 1 }
    exit 0
}

$repo = $env:GITHUB_REPOSITORY
if (-not $repo) {
    # a local run (the workflow sets GITHUB_REPOSITORY): Get-MainRepo, from
    # common.ps1, which sets the error preference back to Continue
    . "$PSScriptRoot/common.ps1"
    $main = Get-MainRepo $PSScriptRoot
    $ErrorActionPreference = 'Stop'
    if (-not $main) { throw 'GITHUB_REPOSITORY is not set and no remote names the main repository on GitHub.' }
    $repo = (gh repo view $main --json nameWithOwner --jq .nameWithOwner)
    if (-not $repo) { throw "Could not look up $main on GitHub." }
}
# "\z", not "$", in every check of a shape: "$" lets a final line break by
if ($repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z') { throw 'The repository name has an unexpected shape.' }
$owner, $name = $repo -split '/', 2

function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args[0]) $($args[1]) failed." }
    $output
}

# When an account was made, or $null when GitHub no longer knows it (a
# deleted or suspended account answers 404; `gh api` prints that answer and
# fails). Any other failure is tried again, then throws: a download link's
# verdict waits on the age, so the run stops and nothing is hidden on a
# guess (Get-RuleAccountCreated, below).
$accounts = @{}
function Get-AccountCreated([string]$Login) {
    $safe = Get-LureLogin $Login
    if (-not $safe) { return $null }
    if ($accounts.ContainsKey($safe)) { return $accounts[$safe] }
    # for this function only: under 'Stop', Windows PowerShell 5.1 turns what
    # gh writes of a 404 on its error stream into an error of its own
    $ErrorActionPreference = 'Continue'
    foreach ($try in 1..3) {
        $text = (& gh api "users/$safe" 2>$null | Out-String)
        $answer = $null
        try { $answer = $text | ConvertFrom-Json } catch { $answer = $null }
        if ($LASTEXITCODE -eq 0 -and $answer -and $answer.created_at) {
            $accounts[$safe] = ConvertTo-LureTime $answer.created_at
            return $accounts[$safe]
        }
        if ($answer -and [string]$answer.status -eq '404') {
            $accounts[$safe] = $null
            return $null
        }
        Start-Sleep -Seconds (2 * $try)
    }
    throw 'Could not read the account of the comment''s author.'
}

# The account's creation for the rule's verdict. A command is hidden
# whatever the account's age: for one, an account that cannot be read only
# leaves its age unknown. A download link's verdict waits on the age, and
# the run stops (above).
function Get-RuleAccountCreated($Row, $Candidate) {
    if (-not $Candidate.Command) { return (Get-AccountCreated $Row.user.login) }
    try { Get-AccountCreated $Row.user.login }
    catch {
        Write-Host '::warning::The account of the comment''s author could not be read: its age is left unknown.'
        $null
    }
}

$issueAuthors = @{}
function Get-IssueAuthor([int]$Number) {
    if (-not $issueAuthors.ContainsKey($Number)) {
        $issueAuthors[$Number] = [string](Invoke-Gh api "repos/$repo/issues/$Number" --jq .user.login)
    }
    $issueAuthors[$Number]
}

# One line per comment judged. Only values of a fixed shape are printed.
function Write-Verdict([long]$Id, [int]$Issue, [string]$Login, [string]$Association, $Verdict) {
    $who = Get-LureLogin $Login
    if (-not $who) { $who = '(unknown)' }
    $assoc = '(unknown)'
    if ($Association -cmatch '^[A-Z_]{1,40}\z') { $assoc = $Association }
    $links = @($Verdict.Links | ForEach-Object { if ($_.Host) { "$($_.Reason) [$($_.Host)]" } else { $_.Reason } }) -join '; '
    # the account is only looked up for a comment with a download link or a command
    $account = ''
    if ($Verdict.Links.Count) {
        $age = Format-LureAge $Verdict.Age
        if (-not $age) { $age = 'unknown' }
        $account = ", account age $age"
    }
    $word = 'left alone'
    $color = 'Gray'
    if ($Verdict.Lure) { $word = 'LURE'; $color = 'Red' }
    elseif ($Verdict.Links.Count) { $color = 'Yellow' }
    $line = "comment $Id on #${Issue}, by $who ($assoc$account): $word, $($Verdict.Why)"
    if ($links) { $line += ". Found: $links" }
    Write-Host $line -ForegroundColor $color
}

# A row of the comments API -> what the rule reads.
function ConvertTo-RuleComment($Row, [string]$IssueAuthor) {
    @{ Body = [string]$Row.body; Association = [string]$Row.author_association; Author = [string]$Row.user.login
        AuthorType = [string]$Row.user.type; IssueAuthor = $IssueAuthor }
}
function Get-IssueNumber($Row) {
    if ([string]$Row.issue_url -match '/issues/(\d{1,9})\z') { return [int]$Matches[1] }
    0
}

# --- report only: one comment, or every comment since a day
if ($Comment -or $Since) {
    $rows = @()
    if ($Comment) {
        $rows = @((Invoke-Gh api "repos/$repo/issues/comments/$Comment" | Out-String | ConvertFrom-Json))
    } else {
        if ($Since -notmatch '^\d{4}-\d{2}-\d{2}\z') { throw '-Since takes a day, as yyyy-MM-dd.' }
        # one comment per line: the pages of --paginate do not make one JSON text
        $rows = @(Invoke-Gh api "repos/$repo/issues/comments?since=${Since}T00:00:00Z&per_page=100" --paginate --jq '.[] | {id, issue_url, html_url, created_at, author_association, user: {login: .user.login, type: .user.type}, body}' |
            Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json })
        Write-Host "$($rows.Count) comment(s) since $Since."
    }
    $lures = 0
    $alone = 0
    foreach ($row in $rows) {
        $number = Get-IssueNumber $row
        if ([string]$row.html_url -match '/pull/\d+#') {
            if ($Comment) { Write-Host "comment $($row.id) is on a pull request: the guard only reads issues." }
            continue
        }
        # the rule first without the issue's author: most comments stop there
        $candidate = Get-LureCandidate (ConvertTo-RuleComment $row '') $repo
        $verdict = @{ Lure = $false; Why = $candidate.Why; Links = @(); Age = $null }
        if ($candidate.Candidate) {
            $ruleComment = ConvertTo-RuleComment $row (Get-IssueAuthor $number)
            $verdict = Get-LureVerdict $ruleComment $repo (Get-RuleAccountCreated $row $candidate) (ConvertTo-LureTime $row.created_at)
        }
        if ($verdict.Lure) { $lures++ }
        elseif ($candidate.Candidate) { $alone++ }
        if ($Comment -or $candidate.Candidate) { Write-Verdict ([long]$row.id) $number $row.user.login $row.author_association $verdict }
    }
    if ($Since) { Write-Host "$lures comment(s) the guard hides; $alone with a download link or a command from outside the team that it leaves alone (own report, or a download link from an older account)." }
    Write-Host 'Nothing was written.'
    exit 0
}

# --- the workflow: an issue_comment event
$payload = Get-Content -Raw -LiteralPath $EventPath | ConvertFrom-Json
$row = $payload.comment
$issue = $payload.issue
if (-not $row -or -not $issue) { throw 'The event has no comment or no issue.' }
if ($issue.pull_request) { Write-Host 'A pull request comment: the guard only reads issues.'; exit 0 }
$id = [long]$row.id
$number = [int]$issue.number
$nodeId = [string]$row.node_id
if (-not $id -or -not $number -or $nodeId -notmatch '^[A-Za-z0-9_=+/-]{4,200}\z') { throw 'The event''s comment has an unexpected shape.' }

$ruleComment = ConvertTo-RuleComment $row ([string]$issue.user.login)
$candidate = Get-LureCandidate $ruleComment $repo
if (-not $candidate.Candidate) {
    Write-Verdict $id $number $row.user.login $row.author_association @{ Lure = $false; Why = $candidate.Why; Links = @(); Age = $null }
    exit 0
}
$created = Get-RuleAccountCreated $row $candidate
$verdict = Get-LureVerdict $ruleComment $repo $created ([datetime]::UtcNow)
Write-Verdict $id $number $row.user.login $row.author_association $verdict
if (-not $verdict.Lure) { exit 0 }

# Once per comment: a comment that a maintainer showed again is not hidden
# again when its author edits it.
$query = 'query($o: String!, $n: String!, $p: Int!) { repository(owner: $o, name: $n) { issue(number: $p) { comments(last: 100) { nodes { author { login } body } } } } }'
$nodes = (Invoke-Gh api graphql -f "query=$query" -f "o=$owner" -f "n=$name" -F "p=$number" | Out-String | ConvertFrom-Json).data.repository.issue.comments.nodes
$own = @($nodes | Where-Object { $_.author.login -eq 'github-actions' } | ForEach-Object { [string]$_.body })
if (Test-LureHandled $own $id) {
    Write-Host 'Already handled once (its warning is on the issue): nothing done.'
    exit 0
}

# the account's age when it posted, for the texts
$age = $null
if ($null -ne $created) {
    $age = (ConvertTo-LureTime $row.created_at) - $created
    if ($age -lt [TimeSpan]::Zero) { $age = [TimeSpan]::Zero }
}

$hidden = $false
try {
    $mutation = 'mutation($id: ID!) { minimizeComment(input: { subjectId: $id, classifier: SPAM }) { minimizedComment { isMinimized } } }'
    $answer = Invoke-Gh api graphql -f "query=$mutation" -f "id=$nodeId" | Out-String | ConvertFrom-Json
    $hidden = [bool]$answer.data.minimizeComment.minimizedComment.isMinimized
    if (-not $hidden) { throw 'GitHub did not hide the comment.' }
    Write-Host 'Hidden as spam.'
} catch {
    Write-Host "::error::The comment could not be hidden: $($_.Exception.Message)"
}

$warned = $false
$file = [IO.Path]::GetTempFileName()
try {
    # a body goes to the API through a file: never through a command line
    [IO.File]::WriteAllText($file, (Format-LureWarning (Get-LureLogin $issue.user.login) $age $repo $id $hidden ([bool]$verdict.Command)))
    Invoke-Gh api -X POST "repos/$repo/issues/$number/comments" -F "body=@$file" | Out-Null
    $warned = $true
    Write-Host 'Reporter warned on the issue.'
} catch {
    Write-Host "::error::The warning could not be posted: $($_.Exception.Message)"
} finally {
    Remove-Item $file -ErrorAction SilentlyContinue
}

$alerted = Send-Alert (Format-LureAlert $repo $number $id $row.user.login $age $verdict.Links $hidden $warned)

if ($env:GITHUB_STEP_SUMMARY) {
    $state = { param($ok) if ($ok) { 'yes' } else { '**no**' } }
    Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Value @(
        "### Malware lure on issue #$number",
        '',
        "- comment hidden: $(& $state $hidden)",
        "- reporter warned: $(& $state $warned)",
        "- team alerted on Discord: $(& $state $alerted)",
        '',
        'Blocking the account for the organisation is an admin''s decision: the guard never does it.'
    )
}
# red when a step failed; a missing secret alone only warns (above)
if (-not $hidden -or -not $warned -or ($env:LURE_GUARD_DISCORD_WEBHOOK -and -not $alerted)) { exit 1 }
exit 0
