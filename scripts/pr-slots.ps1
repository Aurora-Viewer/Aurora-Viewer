<#
.SYNOPSIS
    Review slots (HUMANS.md "Review slots"), run by the Review slots
    workflow: an outside contributor has at most 10 pull requests in review;
    the others get the waiting-for-slot label and a comment, and come back
    on their own, oldest first, when a slot frees up. The team's PRs never
    wait. Rules in scripts/tools/pr-slots.ps1.

.EXAMPLE
    ./scripts/pr-slots.ps1 -Sweep -DryRun
    What the sweep would do for every outside contributor: writes nothing
    (GITHUB_REPOSITORY, or the main repository's remote: origin, or upstream
    in a clone of a personal fork).

.EXAMPLE
    ./scripts/pr-slots.ps1 -Author someone -Pr 2900 -Preferred 2900
    (the workflow, on a PR event: GH_TOKEN with the issues and pull-requests
    permissions; -Preferred when a maintainer has just removed its label)
#>
param(
    [string]$Author,
    [int]$Pr,
    [int]$Preferred,
    [switch]$Sweep,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-slots.ps1"
if (-not $Author -and -not $Sweep) { throw 'Give -Author (and -Pr), or -Sweep.' }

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
$owner, $name = $repo -split '/', 2
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args -join ' ') failed." }
    $output
}
# A body goes to the API through a file: never through a command line.
function Send-Comment([int]$Number, [string]$Body) {
    $file = [IO.Path]::GetTempFileName()
    try {
        [IO.File]::WriteAllText($file, $Body)
        Invoke-Gh api -X POST "repos/$repo/issues/$Number/comments" -F "body=@$file" | Out-Null
    } finally {
        Remove-Item $file -ErrorAction SilentlyContinue
    }
}

# Whether a login is one of the team: its association first, then its access
# to the repository (Test-PrSlotTeamPermission), asked once per login. A login
# GitHub does not know as a user (a bot, a deleted account) is not the team;
# any other failure stops this author, so that a hiccup never makes a
# maintainer's PR wait.
$teamLogins = @{}
function Test-TeamLogin([string]$Login, [string]$Association) {
    if (Test-PrSlotTeam $Association) { return $true }
    if (-not $Login) { return $false }
    if (-not $teamLogins.ContainsKey($Login)) {
        # gh writes its error to stderr: read it without stopping on it
        $ErrorActionPreference = 'Continue'
        $out = @(& gh api "repos/$repo/collaborators/$Login/permission" --jq .permission 2>&1 | ForEach-Object { "$_" })
        if ($LASTEXITCODE -eq 0) {
            $teamLogins[$Login] = Test-PrSlotTeamPermission ($out | Select-Object -Last 1)
        } elseif (($out -join ' ') -match 'HTTP 404') {
            $teamLogins[$Login] = $false
        } else {
            throw "Could not read the repository permission of ${Login}: $($out -join ' ')"
        }
    }
    $teamLogins[$Login]
}

# The fields of a pull request the plan needs. No double quote in the
# queries: PowerShell 5.1 drops the inner quotes of a native argument.
$fields = 'number isDraft createdAt authorAssociation author { login } labels(first: 30) { nodes { name } } mergeQueueEntry { id } autoMergeRequest { enabledAt } comments(last: 50) { nodes { databaseId authorAssociation author { login } body } }'
function ConvertTo-SlotItem($node) {
    $labels = @($node.labels.nodes | ForEach-Object { $_.name })
    # the heading first: the team check may ask GitHub
    $reviewed = [bool]@($node.comments.nodes | Where-Object {
        $_.author.login -ne 'github-actions' -and
        $_.body -match '^\s*## (Review|Relecture|Maintainer review|Changes requested)' -and
        (Test-TeamLogin $_.author.login $_.authorAssociation)
    }).Count
    [pscustomobject]@{
        Number = [int]$node.number; Draft = [bool]$node.isDraft
        Waiting = $labels -contains $PrSlotLabel; OnHold = $labels -contains 'on-hold'
        Protected = [bool]$node.mergeQueueEntry -or [bool]$node.autoMergeRequest
        Reviewed = $reviewed; Created = [string]$node.createdAt
        Association = [string]$node.authorAssociation
        Comments = @($node.comments.nodes | Where-Object { $_.author.login -eq 'github-actions' -and $_.body.Contains($PrSlotMarker) -and $_.body.TrimStart().StartsWith('## Waiting') })
    }
}
function Get-AuthorPrs([string]$Login, [int]$Also) {
    $query = "query(`$q: String!, `$after: String) { search(query: `$q, type: ISSUE, first: 50, after: `$after) { pageInfo { hasNextPage endCursor } nodes { ... on PullRequest { $fields } } } }"
    $items = @()
    $after = $null
    do {
        $ghArgs = @('api', 'graphql', '-f', "query=$query", '-f', "q=repo:$repo is:pr is:open author:$Login")
        if ($after) { $ghArgs += @('-f', "after=$after") }
        $data = (Invoke-Gh @ghArgs | Out-String | ConvertFrom-Json).data.search
        $items += @($data.nodes | Where-Object { $_.number } | ForEach-Object { ConvertTo-SlotItem $_ })
        $after = $data.pageInfo.endCursor
    } while ($data.pageInfo.hasNextPage)
    # the search index lags a few seconds behind a PR just opened
    if ($Also -and -not ($items | Where-Object { $_.Number -eq $Also })) {
        $one = (Invoke-Gh api graphql -f "query=query(`$o: String!, `$n: String!, `$p: Int!) { repository(owner: `$o, name: `$n) { pullRequest(number: `$p) { state $fields } } }" -f "o=$owner" -f "n=$name" -F "p=$Also" | Out-String | ConvertFrom-Json).data.repository.pullRequest
        if ($one -and $one.state -eq 'OPEN' -and $one.author.login -eq $Login) { $items += ConvertTo-SlotItem $one }
    }
    $items
}
function Set-SlotLabel([int]$Number, [bool]$On) {
    if ($On) {
        & gh api "repos/$repo/labels/$PrSlotLabel" --silent 2>$null
        if ($LASTEXITCODE -ne 0) {
            Invoke-Gh api "repos/$repo/labels" -f "name=$PrSlotLabel" -f 'color=94A3B8' -f 'description=Outside contributor over 10 PRs in review: draft until a review slot frees up' | Out-Null
        }
        Invoke-Gh api -X POST "repos/$repo/issues/$Number/labels" -f "labels[]=$PrSlotLabel" | Out-Null
    } else {
        # a label already gone is what we want; any other failure stops
        # this author, the label kept so that the next run tries again
        $ErrorActionPreference = 'Continue'
        $out = @(& gh api -X DELETE "repos/$repo/issues/$Number/labels/$PrSlotLabel" --silent 2>&1 | ForEach-Object { "$_" })
        if ($LASTEXITCODE -ne 0 -and ($out -join ' ') -notmatch 'HTTP 404') {
            throw "Could not remove $PrSlotLabel from #${Number}: $($out -join ' ')"
        }
    }
}
function Remove-WaitComments($Item) {
    foreach ($c in $Item.Comments) { Invoke-Gh api -X DELETE "repos/$repo/issues/comments/$($c.databaseId)" | Out-Null }
}
# A PR leaves the waiting list: its waiting comments first, then the label,
# so that a failure in between leaves the label, and the next run, in place.
function Remove-Wait($Items, [int]$Number) {
    Remove-WaitComments ($Items | Where-Object { $_.Number -eq $Number })
    Set-SlotLabel $Number $false
}

function Update-Author([string]$Login, [int]$Event, [int]$Prefer) {
    $items = @(Get-AuthorPrs $Login $Event)
    if (-not $items.Count) { Write-Host "${Login}: no open pull request."; return }
    if (Test-TeamLogin $Login $items[0].Association) {
        $plan = Get-PrSlotPlan $items -Team
        Write-Host ("{0}: team, no limit; label to drop: {1}" -f $Login, (($plan.Unlabel | ForEach-Object { "#$_" }) -join ' '))
        if ($DryRun) { return }
        foreach ($n in $plan.Unlabel) { Remove-Wait $items $n }
        return
    }
    $preferredArg = $null
    if ($Prefer) { $preferredArg = $Prefer }
    $plan = Get-PrSlotPlan $items $PrSlotLimit $preferredArg
    $open = @($items | Where-Object { -not $_.OnHold -and -not $_.Draft }).Count
    $inReview = @($items | Where-Object { -not $_.OnHold -and -not $_.Draft -and -not $_.Waiting }).Count
    Write-Host ("{0}: {1} open, {2} in review; to wait: {3}; back to review: {4}; label to drop: {5}" -f $Login, $open, $inReview,
        (($plan.Wait | ForEach-Object { "#$_" }) -join ' '), (($plan.Back | ForEach-Object { "#$_" }) -join ' '), (($plan.Unlabel | ForEach-Object { "#$_" }) -join ' '))
    if ($DryRun) { return }
    $links = Get-PrSlotLinks $repo $Login
    foreach ($n in $plan.Wait) {
        $item = $items | Where-Object { $_.Number -eq $n }
        Set-SlotLabel $n $true
        if (-not $item.Comments.Count) { Send-Comment $n (Format-PrSlotWait $Login $open $links) }
    }
    foreach ($n in $plan.Back) {
        Remove-Wait $items $n
        Send-Comment $n (Format-PrSlotBack $Login)
    }
    foreach ($n in $plan.Unlabel) { Remove-Wait $items $n }
}

if ($Author) { Update-Author $Author $Pr $Preferred; exit 0 }

# The sweep: every author with an open PR whose association does not name
# the team (Update-Author asks GitHub about the rest), and every author with
# a waiting PR (a team member's loses its label). One line each: login,
# association, account type, then the labels.
$rows = @(Invoke-Gh api "repos/$repo/pulls?state=open&per_page=100" --paginate --jq '.[] | [.user.login, .author_association, .user.type] + [.labels[].name] | @tsv')
$authors = @($rows | Where-Object { $_ } | ForEach-Object { , ($_ -split "`t") } |
    Where-Object { $_[2] -ne 'Bot' -and (-not (Test-PrSlotTeam $_[1]) -or @($_ | Select-Object -Skip 3) -contains $PrSlotLabel) } |
    ForEach-Object { $_[0] } | Sort-Object -Unique)
Write-Host "$($authors.Count) author(s) to balance: outside the team by their association, or with a waiting PR."
$failed = 0
foreach ($a in $authors) {
    # one author that fails (API hiccup) does not stop the others
    try { Update-Author $a 0 0 } catch { $failed++; Write-Warning "${a}: $($_.Exception.Message)" }
}
if ($failed) { exit 1 }
