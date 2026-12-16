<#
.SYNOPSIS
    Puts a ready PR in the merge queue and waits for the outcome: merged, or
    out of the queue (red CI on the code combined with the latest main,
    conflict…). Run it only when AGENTS.md allows it (section 8, step 9).

    First it checks what the ruleset does not: CodeRabbit has finished its
    review of the PR's head (its CodeRabbit check passed) and left no thread
    open (AGENTS.md section 11). The merge is tied to that head; a new push
    while it waits turns the auto-merge off.

.EXAMPLE
    ./scripts/merge-pr.ps1 -Pr 42
#>
param(
    [Parameter(Mandatory)][int]$Pr,
    [int]$TimeoutMinutes = 90,
    [int]$GraceSeconds = 60
)
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\tools\review-threads.ps1"

# The main repository on GitHub (Get-MainRepo: origin, or upstream in a
# clone of a personal fork): every gh call names it, so the script never
# moves the caller's terminal (a terminal left in a task folder keeps it
# from being deleted).
$repo = Get-MainRepo $PSScriptRoot
if (-not $repo) { throw 'No GitHub remote for the main repository (origin, upstream or gh repo set-default).' }
$owner, $name = $repo -split '/', 2
# queue entry and auto-merge request: once both are gone while the PR is
# still open, the queue has let it go
$query = 'query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){state mergedAt headRefOid mergeQueueEntry{state} autoMergeRequest{enabledAt}}}}'
function Get-PrState {
    $j = gh api graphql -f query=$query -F o=$owner -F r=$name -F n=$Pr | ConvertFrom-Json
    $j.data.repository.pullRequest
}

function Exit-Merged($s) {
    $at = if ($s.mergedAt) { " ($(([datetime]$s.mergedAt).ToLocalTime().ToString('HH:mm:ss')))" } else { '' }
    Write-Host "PR #$Pr merged$at." -ForegroundColor Green
    exit 0
}

# A successful queue run removes the entry a few seconds before GitHub marks
# the PR MERGED (PR #46: entry gone, state still OPEN, MERGED seconds later):
# keep asking for a while before calling it a queue exit. $null while the PR
# is still open and back in the queue (or on auto-merge).
function Wait-LeftQueue {
    $until = (Get-Date).AddSeconds($GraceSeconds)
    $last = $null
    while ((Get-Date) -lt $until) {
        Start-Sleep -Seconds 5
        $s = Get-PrState
        if (-not $s) { continue }
        if ($s.state -ne 'OPEN') { return $s }
        if ($s.mergeQueueEntry -or $s.autoMergeRequest) { return $null }
        $last = $s
    }
    $last
}

# CodeRabbit's review of the head: the ruleset holds a merge only while one
# of its threads is open, not while it is still reviewing a new push.
$headQuery = 'query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){headRefOid commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename ... on CheckRun{name status conclusion} ... on StatusContext{context state}}}}}}}}}}'
$headPr = (gh api graphql -f query=$headQuery -F o=$owner -F r=$name -F n=$Pr | ConvertFrom-Json).data.repository.pullRequest
if (-not $headPr) { throw "Could not read PR #$Pr." }
$head = [string]$headPr.headRefOid
$rollup = $headPr.commits.nodes[0].commit.statusCheckRollup
$contexts = @()
if ($rollup) { $contexts = ConvertTo-CheckContext @($rollup.contexts.nodes) }
$openJson = (& "$PSScriptRoot\review-threads.ps1" -Pr $Pr -Json | Out-String).Trim()
$open = 0
if ($openJson) { $parsed = $openJson | ConvertFrom-Json; $open = @($parsed).Count }
$refusal = Get-MergeGateRefusal $contexts $open $head
if ($refusal) { Write-Host "PR #$Pr not queued: $refusal" -ForegroundColor Yellow; exit 1 }

# never --admin: the protection of main applies to everyone
Invoke-Checked 'gh pr merge' { gh pr merge $Pr --squash --auto --match-head-commit $head -R "$owner/$name" }
Write-Host "PR #$Pr waiting to merge (CI of the PR, then merge queue)…"

$deadline = (Get-Date).AddMinutes($TimeoutMinutes)
$waiting = $false
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Seconds 30
    $s = Get-PrState
    if (-not $s) { continue }
    if ($s.state -eq 'OPEN' -and $s.headRefOid -and $s.headRefOid -ne $head) {
        try { Invoke-Checked 'gh pr merge --disable-auto' { gh pr merge $Pr --disable-auto -R "$owner/$name" } }
        catch {
            Write-Host "PR #$Pr got a new push while waiting, and turning its auto-merge off failed: turn it off yourself on the PR page (Disable auto-merge) before anything else." -ForegroundColor Red
            exit 1
        }
        Write-Host "PR #$Pr got a new push while waiting: auto-merge turned off. Wait for CodeRabbit's review of the new head, then run this again." -ForegroundColor Yellow
        exit 1
    }
    if ($s.mergeQueueEntry -and -not $waiting) {
        Write-Host "In the queue: tests on the code combined with the latest main…"
        $waiting = $true
    }
    if ($s.state -eq 'OPEN' -and -not $s.mergeQueueEntry -and -not $s.autoMergeRequest) {
        Write-Host "PR #$Pr no longer in the queue: checking the merge (up to $GraceSeconds s)…"
        $left = Wait-LeftQueue
        if (-not $left) { continue }
        $s = $left
    }
    if ($s.state -eq 'MERGED') { Exit-Merged $s }
    if ($s.state -eq 'CLOSED') { throw "PR #$Pr closed without being merged." }
    if (-not $s.mergeQueueEntry -and -not $s.autoMergeRequest) {
        Write-Host "PR #$Pr left the queue without being merged. Latest CI runs of the queue:" -ForegroundColor Red
        gh run list --workflow CI --event merge_group --limit 3 -R "$owner/$name"
        exit 1
    }
}
# Out of time: an auto-merge still waiting for the PR's checks would go on
# without anyone watching its head, so it is turned off; a PR already in the
# merge queue is left there.
$s = Get-PrState
if (-not $s) {
    Write-Host "PR #$Pr not merged after $TimeoutMinutes min, and its state could not be read: its auto-merge may still be on. Look at the PR page; if it is not in the merge queue, turn the auto-merge off yourself (Disable auto-merge)." -ForegroundColor Red
    exit 1
}
if ($s.state -eq 'OPEN' -and $s.autoMergeRequest -and -not $s.mergeQueueEntry) {
    try { Invoke-Checked 'gh pr merge --disable-auto' { gh pr merge $Pr --disable-auto -R "$owner/$name" } }
    catch {
        Write-Host "PR #$Pr not queued after $TimeoutMinutes min, and turning its auto-merge off failed: turn it off yourself on the PR page (Disable auto-merge)." -ForegroundColor Red
        exit 1
    }
    # It may have entered the queue meanwhile: report what GitHub holds now,
    # the queue and the auto-merge apart.
    $after = Get-PrState
    if (-not $after) {
        Write-Host "PR #$Pr not merged after $TimeoutMinutes min; auto-merge turned off, but its state could not be read again: look at the PR page, it may have entered the merge queue." -ForegroundColor Red
        exit 1
    }
    if ($after.state -eq 'MERGED') { Exit-Merged $after }
    if ($after.mergeQueueEntry) {
        Write-Host "PR #$Pr entered the merge queue just before its auto-merge was turned off: it stays in the queue. Follow it on GitHub." -ForegroundColor Yellow
        exit 1
    }
    if ($after.autoMergeRequest) {
        Write-Host "PR #$Pr not queued after $TimeoutMinutes min, and its auto-merge is still on: turn it off yourself on the PR page (Disable auto-merge)." -ForegroundColor Red
        exit 1
    }
    throw "PR #$Pr not queued after $TimeoutMinutes min: auto-merge turned off. Look at its checks on GitHub, then run this again."
}
throw "PR #$Pr not merged after $TimeoutMinutes min: check the queue on GitHub."
