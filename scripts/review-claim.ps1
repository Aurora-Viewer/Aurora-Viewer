<#
.SYNOPSIS
    Review claims (AGENTS.md section 11, HUMANS.md "Review claims"): a
    maintainer claims someone else's pull request before reading it, so that
    two maintainers do not review the same one, and releases it once their
    review hands it on. A claim is the PR's assignee. The rules are in
    scripts/tools/review-claim.ps1; this script reads GitHub and only writes
    with -Claim or -Release (your own assignment, nobody else's).

.EXAMPLE
    ./scripts/review-claim.ps1
    The open PRs claimed, by whom, since when; a claim with no word from its
    maintainer for 3 days is shown as stale. Then the re-reviews held for
    their previous reviewer (2 days after the author's answer).

.EXAMPLE
    ./scripts/review-claim.ps1 -Claim 2158
    Assigns you to #2158 before you read it, unless another maintainer has
    claimed it or it is a re-review held for its previous reviewer.

.EXAMPLE
    ./scripts/review-claim.ps1 -Release 2158
    Removes you from #2158's assignees: after a ❌ or ⚠️ verdict or a
    "## Changes requested", or when you stop without a review. A ✅ keeps the
    claim until the merge.

.EXAMPLE
    ./scripts/review-claim.ps1 -Json
    The claims and holds, for an agent: number, title, claimed_by or
    held_for, since, stale or until.
#>
param(
    [int]$Claim,
    [int]$Release,
    [switch]$Json
)
. "$PSScriptRoot/common.ps1"
. "$PSScriptRoot/tools/review-claim.ps1"
$ErrorActionPreference = 'Stop'
# gh writes UTF-8; the console decodes it with its OEM code page by default
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

if ($Claim -and $Release) { throw 'Give -Claim or -Release, not both.' }
$repo = Get-MainRepo $PSScriptRoot
if (-not $repo) { throw 'No remote names the main repository on GitHub.' }
$owner, $name = $repo -split '/', 2
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args[0..1] -join ' ') failed." }
    $output
}
$me = [string](Invoke-Gh api user --jq .login)

# The fields the rules read (ConvertTo-ClaimItem). No double quote in the
# queries: PowerShell 5.1 drops the inner quotes of a native argument.
$prFields = @'
        number title url state
        author { login }
        assignees(first: 10) { nodes { login } }
        timelineItems(itemTypes: [ASSIGNED_EVENT], last: 10) { nodes { ... on AssignedEvent { createdAt assignee { ... on User { login } } } } }
        comments(last: 40) { nodes { author { login } authorAssociation createdAt body } }
        reviews(last: 20) { nodes { author { login } authorAssociation state submittedAt } }
        authored: commits(last: 30) { nodes { commit { committedDate parents { totalCount } } } }
'@

# One PR, or $null when there is no such PR. A local 'Continue': gh writes
# GraphQL errors on stderr, which Windows PowerShell 5.1 turns into a
# terminating error under 'Stop', 2>$null or not.
function Read-Pr([int]$Number) {
    $ErrorActionPreference = 'Continue'
    $out = & gh api graphql -f "query=query(`$o: String!, `$n: String!, `$p: Int!) { repository(owner: `$o, name: `$n) { pullRequest(number: `$p) { $prFields } } }" -f "o=$owner" -f "n=$name" -F "p=$Number" 2>$null
    if (-not $out) { return $null }
    $node = ($out | Out-String | ConvertFrom-Json).data.repository.pullRequest
    if ($node) { ConvertTo-ClaimItem $node } else { $null }
}

if ($Release) {
    $one = Read-Pr $Release
    if (-not $one) { Write-Host "#${Release}: no such pull request." -ForegroundColor Yellow; exit 1 }
    if (-not (Test-ClaimedBy $one $me)) { Write-Host "#${Release} is not claimed by you: nothing to release."; exit 0 }
    Invoke-Gh pr edit $Release --repo $repo --remove-assignee '@me' | Out-Null
    Write-Host "#${Release}: released."
    exit 0
}

if ($Claim) {
    $one = Read-Pr $Claim
    if (-not $one) { Write-Host "#${Claim}: no such pull request." -ForegroundColor Yellow; exit 1 }
    if ($one.State -ne 'OPEN') { Write-Host "#${Claim} is $($one.State.ToLower()): nothing to claim." -ForegroundColor Yellow; exit 1 }
    if (Test-ClaimedBy $one $me) { Write-Host "#${Claim} is already claimed by you."; exit 0 }
    $refusal = Get-ClaimRefusal $one $me (Get-Date).ToUniversalTime()
    if ($refusal) { Write-Host "#${Claim} not claimed: $refusal." -ForegroundColor Yellow; exit 1 }
    Invoke-Gh pr edit $Claim --repo $repo --add-assignee '@me' | Out-Null
    # two maintainers claiming within seconds: the later one backs off
    $again = Read-Pr $Claim
    if ($again) {
        $first = Get-EarlierClaim $again $me
        if ($first) {
            Invoke-Gh pr edit $Claim --repo $repo --remove-assignee '@me' | Out-Null
            Write-Host "#${Claim} not claimed: $first claimed it a moment before you." -ForegroundColor Yellow
            exit 1
        }
    }
    Write-Host "#${Claim}: claimed by $me. https://github.com/$repo/pull/$Claim"
    exit 0
}

# The open PRs, 25 at a time (a page of 50 with these comments can pass
# GitHub's time limit), and those with a claim or a hold.
$query = "query(`$o: String!, `$n: String!, `$after: String) { repository(owner: `$o, name: `$n) { pullRequests(states: OPEN, first: 25, after: `$after, orderBy: {field: CREATED_AT, direction: ASC}) { pageInfo { hasNextPage endCursor } nodes { $prFields } } } }"
$items = @()
$after = $null
do {
    $ghArgs = @('api', 'graphql', '-f', "query=$query", '-f', "o=$owner", '-f', "n=$name")
    if ($after) { $ghArgs += @('-f', "after=$after") }
    $page = (Invoke-Gh @ghArgs | Out-String | ConvertFrom-Json).data.repository.pullRequests
    $items += @($page.nodes | ForEach-Object { ConvertTo-ClaimItem $_ })
    $after = $page.pageInfo.endCursor
} while ($page.pageInfo.hasNextPage)

$now = (Get-Date).ToUniversalTime()
$rows = @(foreach ($item in $items) {
    foreach ($s in Get-ClaimStatus $item $now) {
        [pscustomobject]@{ Number = $item.Number; Title = $item.Title; Url = $item.Url; Author = $item.Author
            Login = $s.Login; Since = $s.Since; Days = $s.Days; Stale = $s.Stale }
    }
})
# yours first, then by maintainer, then by number
$rows = @($rows | Sort-Object @{ Expression = { $_.Login -ne $me } }, Login, Number)
# the re-reviews held for their previous reviewer, not claimed yet
$holds = @(foreach ($item in $items) {
    if ($item.Claims.Count) { continue }
    $h = Get-ReReviewHold $item $now
    if ($h) {
        [pscustomobject]@{ Number = $item.Number; Title = $item.Title; Url = $item.Url; Author = $item.Author
            Login = $h.Reviewer; Since = $h.Since; Until = $h.Until }
    }
})
$holds = @($holds | Sort-Object @{ Expression = { $_.Login -ne $me } }, Until, Number)

if ($Json) {
    $list = @(@($rows | ForEach-Object {
        [pscustomobject]@{ kind = 'claim'; number = $_.Number; title = $_.Title; url = $_.Url; author = $_.Author; claimed_by = $_.Login
            yours = ($_.Login -eq $me); since = $(if ($_.Since) { $_.Since.ToString('o') } else { $null }); stale = $_.Stale }
    }) + @($holds | ForEach-Object {
        [pscustomobject]@{ kind = 'hold'; number = $_.Number; title = $_.Title; url = $_.Url; author = $_.Author; held_for = $_.Login
            yours = ($_.Login -eq $me); since = $_.Since.ToString('o'); until = $_.Until.ToString('o') }
    }))
    ConvertTo-Json -InputObject $list -Depth 3
    exit 0
}

function Format-Cut([string]$Text, [int]$Width) {
    if ($Text.Length -gt $Width) { $Text = $Text.Substring(0, $Width - 1) + '…' }
    $Text.PadRight($Width)
}
Write-Host "Review claims on ${repo}: $($rows.Count) on $($items.Count) open PRs (you are $me)." -ForegroundColor Cyan
foreach ($r in $rows) {
    $who = if ($r.Login -eq $me) { 'you' } else { $r.Login }
    $since = if ($r.Since) { $r.Since.ToString('yyyy-MM-dd') } else { '?' }
    $note = if ($r.Stale) { "  · stale: nothing from them for $($r.Days) days, ask them" } else { '' }
    $color = if ($r.Stale) { 'Yellow' } elseif ($r.Login -eq $me) { 'Green' } else { 'Gray' }
    Write-Host (' {0,-6} {1,-18} {2,-10} {3}{4}' -f "#$($r.Number)", (Format-Cut $who 18), $since, (Format-Cut $r.Title 60), $note) -ForegroundColor $color
}
if (-not $rows.Count) { Write-Host ' No claims.' }
if ($holds.Count) {
    Write-Host ''
    Write-Host "Re-reviews held for their previous reviewer ($($holds.Count)):" -ForegroundColor Cyan
    foreach ($h in $holds) {
        $who = if ($h.Login -eq $me) { 'you' } else { $h.Login }
        $hours = [int][Math]::Ceiling(($h.Until - $now).TotalHours)
        $color = if ($h.Login -eq $me) { 'Green' } else { 'Gray' }
        Write-Host (' {0,-6} {1,-18} {2,-10} {3}  · open to anyone in {4} h' -f "#$($h.Number)", (Format-Cut $who 18), 'held', (Format-Cut $h.Title 60), $hours) -ForegroundColor $color
    }
}
Write-Host ''
Write-Host 'Claim a PR before reading it: ./scripts/review-claim.ps1 -Claim <n>' -ForegroundColor DarkGray
