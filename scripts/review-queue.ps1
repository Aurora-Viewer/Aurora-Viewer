<#
.SYNOPSIS
    The review queue of a maintainer (AGENTS.md section 11, HUMANS.md
    "Review queue"): the open pull requests of other people to review next,
    in order, and what already waits on you. It works with the review
    claims (scripts/review-claim.ps1): it leaves out what is claimed or held
    for someone else, and never claims anything itself. The rules are in
    scripts/tools/review-queue.ps1; this script only reads GitHub.

    Order: re-reviews (the author answered a review), then PRs tied to a
    crash, then fixes, then the rest not reviewed yet. A PR you claimed comes
    first.

.EXAMPLE
    ./scripts/review-queue.ps1
    Your queue, top 20 first, what waits on you, and what is left out (counts).

.EXAMPLE
    ./scripts/review-queue.ps1 -All
    Also every PR left out, with its reason.

.EXAMPLE
    ./scripts/review-queue.ps1 -Pending
    Only what waits on you before anything new: your ✅ PRs nobody merged yet
    (no commit since your review; claimed or not, one not claimed is marked)
    and your ⚠️ PRs waiting on a decision.

.EXAMPLE
    ./scripts/review-queue.ps1 -Json -Top 8
    The first eight, for an agent: number, kind, notes, URL. With -Pending,
    the pending PRs (kind "merge" or "decision").
#>
param(
    [int]$Top = 20,
    [switch]$All,
    [switch]$Json,
    [switch]$Pending
)
. "$PSScriptRoot/common.ps1"
. "$PSScriptRoot/tools/review-queue.ps1"
$ErrorActionPreference = 'Stop'
# gh writes UTF-8; the console decodes it with its OEM code page by default,
# which garbles the verdicts' marks (Verdict: ✅) the rules read
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

$repo = Get-MainRepo $PSScriptRoot
if (-not $repo) { throw 'No remote names the main repository on GitHub.' }
$owner, $name = $repo -split '/', 2
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args[0..1] -join ' ') failed." }
    $output
}
$me = [string](Invoke-Gh api user --jq .login)

# The fields the rules read: those of the claims (ConvertTo-ClaimItem) and
# the queue's own (ConvertTo-QueueItem). No double quote in the queries:
# PowerShell 5.1 drops the inner quotes of a native argument.
$prFields = @'
        number title url body state isDraft createdAt mergeable
        author { __typename login }
        labels(first: 20) { nodes { name } }
        mergeQueueEntry { id }
        autoMergeRequest { enabledAt }
        assignees(first: 10) { nodes { login } }
        timelineItems(itemTypes: [ASSIGNED_EVENT], last: 10) { nodes { ... on AssignedEvent { createdAt assignee { ... on User { login } } } } }
        closingIssuesReferences(first: 10) { nodes { number title labels(first: 20) { nodes { name } } } }
        commits(last: 1) { nodes { commit { statusCheckRollup { state } checkSuites(first: 20) { nodes { conclusion } } } } }
        authored: commits(last: 30) { nodes { commit { committedDate parents { totalCount } } } }
        comments(last: 40) { nodes { author { login } authorAssociation createdAt body } }
        reviews(last: 20) { nodes { author { login } authorAssociation state submittedAt } }
'@

# The open PRs, 25 at a time (a page of 50 with these comments can pass
# GitHub's time limit).
$query = "query(`$o: String!, `$n: String!, `$after: String) { repository(owner: `$o, name: `$n) { pullRequests(states: OPEN, first: 25, after: `$after, orderBy: {field: CREATED_AT, direction: ASC}) { pageInfo { hasNextPage endCursor } nodes { $prFields } } } }"
$nodes = @()
$after = $null
do {
    $ghArgs = @('api', 'graphql', '-f', "query=$query", '-f', "o=$owner", '-f', "n=$name")
    if ($after) { $ghArgs += @('-f', "after=$after") }
    $page = (Invoke-Gh @ghArgs | Out-String | ConvertFrom-Json).data.repository.pullRequests
    $nodes += @($page.nodes)
    $after = $page.pageInfo.endCursor
} while ($page.pageInfo.hasNextPage)

# The issues the bodies name ("Refs #n"), which GitHub does not link: their
# title and labels, 50 per query. A number that is no issue gives nothing.
$closing = @{}
foreach ($node in $nodes) { foreach ($i in $node.closingIssuesReferences.nodes) { $closing[[int]$i.number] = $true } }
$wanted = @($nodes | ForEach-Object { Get-BodyIssueNumbers ([string]$_.body) } | Where-Object { -not $closing.ContainsKey($_) } | Sort-Object -Unique)
$issues = @{}
for ($i = 0; $i -lt $wanted.Count; $i += 50) {
    $chunk = $wanted[$i..([Math]::Min($i + 49, $wanted.Count - 1))]
    $fields = ($chunk | ForEach-Object { "i${_}: issueOrPullRequest(number: $_) { ... on Issue { number title labels(first: 20) { nodes { name } } } }" }) -join ' '
    # a number that is no issue makes gh exit 1 with the rest of the data:
    # read it anyway, under a local 'Continue' (Windows PowerShell 5.1 turns
    # gh's stderr into a terminating error under 'Stop')
    $ErrorActionPreference = 'Continue'
    $out = & gh api graphql -f "query=query(`$o: String!, `$n: String!) { repository(owner: `$o, name: `$n) { $fields } }" -f "o=$owner" -f "n=$name" 2>$null
    $ErrorActionPreference = 'Stop'
    if (-not $out) { Write-Warning 'Could not read the issues the PRs name: crash links from "Refs #n" are missing.'; continue }
    $data = ($out | Out-String | ConvertFrom-Json).data.repository
    if (-not $data) { continue }
    foreach ($p in $data.PSObject.Properties) {
        $v = $p.Value
        if ($v -and $v.number) { $issues[[int]$v.number] = [pscustomobject]@{ Title = [string]$v.title; Labels = @($v.labels.nodes | ForEach-Object { [string]$_.name }) } }
    }
}

$now = (Get-Date).ToUniversalTime()
$items = @($nodes | ForEach-Object { ConvertTo-QueueItem $_ $issues })
$entries = @(Get-ReviewQueue $items $me $now)
$queue = @(Get-OrderedReviewQueue $entries)
$pend = Get-PendingReviews $entries $me
$ciText = @{ Fail = 'CI red'; Approval = 'CI waits for Approve and run'; Run = 'CI running'; Ok = 'CI green'; None = 'no CI yet' }

function Format-Wait([datetime]$Since) {
    $t = $now - $Since.ToUniversalTime()
    if ($t.TotalDays -ge 1) { '{0} d' -f [int][Math]::Floor($t.TotalDays) } else { '{0} h' -f [int][Math]::Floor($t.TotalHours) }
}
function Format-Cut([string]$Text, [int]$Width) {
    if ($Text.Length -gt $Width) { $Text = $Text.Substring(0, $Width - 1) + '…' }
    $Text.PadRight($Width)
}
function Format-State($Entry) {
    $ciText[[string]$Entry.Ci] + $(if ($Entry.Conflict) { ' · conflict with main' } else { '' })
}
function Write-Pending {
    Write-Host "Approved by you, to merge ($($pend.Merge.Count)):" -ForegroundColor Green
    foreach ($e in $pend.Merge) {
        $note = if ($e.Mine) { '' } else { ' · not claimed: claim it first' }
        Write-Host (' {0,-6} {1}  ({2}{3})' -f "#$($e.Number)", (Format-Cut $e.Title 60), (Format-State $e), $note)
    }
    if (-not $pend.Merge.Count) { Write-Host ' Nothing.' }
    Write-Host "Left by your review on a decision ($($pend.Decision.Count)):" -ForegroundColor Green
    foreach ($e in $pend.Decision) { Write-Host (' {0,-6} {1}  ({2})' -f "#$($e.Number)", (Format-Cut $e.Title 60), (Format-State $e)) }
    if (-not $pend.Decision.Count) { Write-Host ' Nothing.' }
}

if ($Pending) {
    if ($Json) {
        $list = @(@($pend.Merge | ForEach-Object { , @('merge', $_) }) + @($pend.Decision | ForEach-Object { , @('decision', $_) }) | ForEach-Object {
            $kind, $e = $_
            [pscustomobject]@{ kind = $kind; number = $e.Number; title = $e.Title; author = $e.Author; url = $e.Url
                reviewed_at = $e.Since.ToString('o'); claimed_by_you = [bool]$e.Mine; ci = [string]$e.Ci; conflict = [bool]$e.Conflict }
        })
        ConvertTo-Json -InputObject $list -Depth 3
        exit 0
    }
    Write-Pending
    exit 0
}

if ($Json) {
    $list = @($queue | Select-Object -First $Top | ForEach-Object {
        [pscustomobject]@{ number = $_.Number; kind = $_.Kind; title = $_.Title; author = $_.Author; url = $_.Url
            claimed_by_you = $_.Mine; last_reviewer = $_.Reviewer; waiting_since = $_.Since.ToString('o'); notes = @($_.Notes) }
    })
    ConvertTo-Json -InputObject $list -Depth 4
    exit 0
}

Write-Host "Review queue of $me, ${repo}: $($queue.Count) to review out of $($entries.Count) open PRs." -ForegroundColor Cyan
Write-Host ''
if ($queue.Count) {
    Write-Host (' {0,-6} {1,-9} {2,6}  {3,-18} {4}' -f 'PR', 'KIND', 'WAITS', 'AUTHOR', 'TITLE · NOTES') -ForegroundColor DarkGray
    $color = @{ 1 = 'Magenta'; 2 = 'Red'; 3 = 'Yellow'; 4 = 'Gray' }
    foreach ($e in $queue | Select-Object -First $Top) {
        $notes = if ($e.Notes.Count) { '  · ' + ($e.Notes -join ' · ') } else { '' }
        Write-Host (' {0,-6} ' -f "#$($e.Number)") -NoNewline
        Write-Host ('{0,-9} ' -f $e.Kind) -ForegroundColor $color[$e.Tier] -NoNewline
        Write-Host ('{0,6}  {1} ' -f (Format-Wait $e.Since), (Format-Cut $e.Author 18)) -NoNewline
        Write-Host (Format-Cut $e.Title 60) -NoNewline
        Write-Host $notes -ForegroundColor DarkGray
    }
    if ($queue.Count -gt $Top) { Write-Host " … and $($queue.Count - $Top) more (-Top $($queue.Count))." -ForegroundColor DarkGray }
} else {
    Write-Host ' Nothing to review.'
}
Write-Host ''
Write-Pending

$out = @($entries | Where-Object { $_.Tier -eq 0 })
Write-Host ''
$labels = [ordered]@{ Taken = 'claimed or held by another maintainer'; WaitAuthor = 'waiting on their author'; CiRed = 'CI red'
    Decision = 'waiting on a decision'; Approved = 'approved, to merge'; Label = 'on hold, waiting for a slot or a description'
    Draft = 'drafts'; Queued = 'in the merge queue'; Own = 'yours'; Bot = 'bots' }
$counts = foreach ($k in $labels.Keys) {
    $c = @($out | Where-Object { $_.SkipKind -eq $k }).Count
    if ($c) { "$c $($labels[$k])" }
}
if ($counts) { Write-Host "Left out: $($counts -join ', ')." -ForegroundColor DarkGray }
if ($All) {
    foreach ($e in $out | Sort-Object SkipKind, Number) {
        Write-Host (' {0,-6} {1}  ({2})' -f "#$($e.Number)", (Format-Cut $e.Title 60), $e.Skip) -ForegroundColor DarkGray
    }
}
Write-Host ''
Write-Host 'Claim a PR before reading it: ./scripts/review-claim.ps1 -Claim <n>' -ForegroundColor DarkGray
