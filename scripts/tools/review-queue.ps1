# Rules of the review queue (AGENTS.md section 11, HUMANS.md "Review
# queue"): which open pull requests of other people a maintainer reviews
# next, in what order, and what already waits on them. It works with the
# review claims and changes none of their rules: what is claimed or held for
# someone else comes from scripts/tools/review-claim.ps1, so the queue
# never offers a PR that review-claim.ps1 -Claim would refuse. Pure
# functions, no GitHub call: scripts/review-queue.ps1 reads GitHub and
# applies them, scripts/test-review-queue.ps1 tests them.
#
# Order, highest first:
#   1. re-review: a maintainer reviewed it and its author answered since (a
#      commit of their own, a comment, a review reply; after an approval,
#      only a commit);
#   2. crash: not reviewed yet, and tied to a crash (a linked issue that the
#      crash triage signed, or whose title or the PR's says crash or panic);
#   3. fix: not reviewed yet, with the fix label or a "fix(area):" title;
#   4. the rest not reviewed yet.
# Inside a tier: crash before fix before the rest, then the longest waiting.
# A PR you claimed comes before all of them.
#
# What waits on you (-Pending), which the queue leaves out:
#   - to merge: your ✅ is the last review and the author committed nothing
#     since (a commit makes it a re-review), claimed or not: an approval
#     whose claim was dropped is still caught here;
#   - on a decision: your ⚠️ is the last review and nobody answered since.
#     Listed for you, still open to any maintainer.

. "$PSScriptRoot/review-claim.ps1"

# Labels that keep a PR out of the queue: put on hold by a human, waiting
# for a review slot (Review slots workflow), description incomplete or not
# tried in a viewer by its author yet (PR description workflow).
$ReviewQueueSkipLabels = @('on-hold', 'waiting-for-slot', 'needs-description', 'needs-viewer-test')

# What a maintainer's review comment asks: Approved (✅), Changes (the author
# has work to do: Changes requested, ❌, a "Maintainer review") or Decision
# (⚠️, or no verdict line: waiting on the team). $null for any other comment.
function Get-QueueReviewKind([string]$Body) {
    if (-not ($Body -match $ReviewHeading)) { return $null }
    $heading = $Matches[1]
    if ($heading -eq 'Changes requested') { return 'Changes' }
    if ($Body -match 'Verdict ?: ✅') { return 'Approved' }
    if ($heading -eq 'Maintainer review' -or $Body -match 'Verdict ?: ❌') { return 'Changes' }
    'Decision'
}

# A crash in a title: the word, not "crashpad", nor the crash window, its
# reports and their triage, nor a "panic button".
function Test-CrashTitle([string]$Title) {
    $Title -match '(?i)\b(crash(es|ed|ing)?|panic(s|ked)?|device lost)\b' -and
        $Title -notmatch '(?i)\bcrash (window|reports?|reporter|triage|handler)\b|\bpanic button'
}

# A fix: the fix label, or a conventional "fix(area):" title (an outside
# contributor cannot set labels).
function Test-FixPr([string[]]$Labels, [string]$Title) {
    ($Labels -contains 'fix') -or $Title -match '^\s*fix(\([^)]*\))?!?:'
}

# An issue tied to a crash: signed by the crash triage, or a crash title.
function Test-CrashIssue($Issue) {
    (@($Issue.Labels) -contains 'crash-triaged') -or (Test-CrashTitle ([string]$Issue.Title))
}

# The issue numbers a PR body names on its issue lines (AGENTS.md section 9:
# "Closes #n", "Refs #n"; also the other closing words GitHub reads).
function Get-BodyIssueNumbers([string]$Body) {
    $found = [regex]::Matches([string]$Body, '(?im)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?|refs?)\s*:?\s+#(\d{1,9})\b')
    @($found | ForEach-Object { [int]$_.Groups[1].Value } | Sort-Object -Unique)
}

# One pull request, from the fields review-queue.ps1 reads, to what the
# rules need: the claim item of review-claim.ps1 (Claim), its review events
# by kind, CI, labels and crash links. $Issues: a hashtable issue number ->
# @{ Title; Labels } for the issues its body names.
function ConvertTo-QueueItem($Node, $Issues) {
    $claim = ConvertTo-ClaimItem $Node
    $author = $claim.Author
    $labels = @($Node.labels.nodes | ForEach-Object { [string]$_.name })
    # the maintainers' reviews by kind, and the author's answers (the claim
    # item's events tell only an approval from the rest)
    $events = @($claim.Events | Where-Object { $_.Kind -in 'Answer', 'Commit' })
    foreach ($c in $Node.comments.nodes) {
        $by = [string]$c.author.login
        if (-not $by -or -not $c.createdAt -or $by -eq $author -or $by -eq 'github-actions') { continue }
        if (-not (Test-PrSlotTeam ([string]$c.authorAssociation))) { continue }
        $kind = Get-QueueReviewKind ([string]$c.body)
        if ($kind) { $events += [pscustomobject]@{ Kind = $kind; By = $by; At = (ConvertTo-UtcTime $c.createdAt) } }
    }
    foreach ($r in $Node.reviews.nodes) {
        $by = [string]$r.author.login
        if (-not $by -or -not $r.submittedAt -or $by -eq $author) { continue }
        if (-not (Test-PrSlotTeam ([string]$r.authorAssociation))) { continue }
        $kind = switch ([string]$r.state) { 'APPROVED' { 'Approved' } 'CHANGES_REQUESTED' { 'Changes' } default { $null } }
        if ($kind) { $events += [pscustomobject]@{ Kind = $kind; By = $by; At = (ConvertTo-UtcTime $r.submittedAt) } }
    }
    # CI: Fail (red), Approval (an outside contributor's run waits for "Approve
    # and run"), Run, Ok, or None (nothing ran yet)
    $commit = @($Node.commits.nodes)[0].commit
    $rollup = if ($commit -and $commit.statusCheckRollup) { [string]$commit.statusCheckRollup.state } else { '' }
    $waitsApproval = $commit -and [bool]@($commit.checkSuites.nodes | Where-Object { $_.conclusion -eq 'ACTION_REQUIRED' }).Count
    $ci = if ($rollup -in 'FAILURE', 'ERROR') { 'Fail' }
        elseif ($waitsApproval) { 'Approval' }
        elseif ($rollup -in 'PENDING', 'EXPECTED') { 'Run' }
        elseif ($rollup -eq 'SUCCESS') { 'Ok' }
        else { 'None' }
    # issues: those GitHub links (Closes) and those the body names (Refs)
    $linked = @{}
    foreach ($i in $Node.closingIssuesReferences.nodes) {
        $linked[[int]$i.number] = [pscustomobject]@{ Title = [string]$i.title; Labels = @($i.labels.nodes | ForEach-Object { [string]$_.name }) }
    }
    foreach ($n in Get-BodyIssueNumbers ([string]$Node.body)) {
        if (-not $linked.ContainsKey($n) -and $Issues -and $Issues.ContainsKey($n)) { $linked[$n] = $Issues[$n] }
    }
    $crashIssues = @($linked.Keys | Where-Object { Test-CrashIssue $linked[$_] } | Sort-Object)
    [pscustomobject]@{
        Claim = $claim
        Number = $claim.Number; Title = $claim.Title; Url = $claim.Url; Author = $author
        Bot = ([string]$Node.author.__typename -eq 'Bot') -or $author.EndsWith('[bot]') -or $author.StartsWith('app/')
        Draft = [bool]$Node.isDraft; Labels = $labels
        Queued = [bool]$Node.mergeQueueEntry -or [bool]$Node.autoMergeRequest
        Conflict = [string]$Node.mergeable -eq 'CONFLICTING'
        Ci = $ci; Created = (ConvertTo-UtcTime $Node.createdAt)
        Crash = [bool]$crashIssues.Count -or (Test-CrashTitle $claim.Title)
        CrashIssues = $crashIssues
        Fix = Test-FixPr $labels $claim.Title
        Events = @($events | Sort-Object At)
    }
}

# Where a PR stands in the review cycle, from its events:
#   Unreviewed  no maintainer review yet (Since: its creation)
#   ReReview    reviewed, and the author answered since (Since: their first
#               answer; after an approval, only a commit is an answer)
#   WaitAuthor  changes asked, no answer yet
#   Decision    a ⚠️ review, no answer yet: waiting on the team
#   Approved    a ✅, no commit since: to merge, not to review
# Reviewer: who wrote the last review. The same answers as the claims' hold
# (Get-ReReviewHold).
function Get-ReviewState($Item) {
    $reviews = @($Item.Events | Where-Object { $_.Kind -in 'Approved', 'Changes', 'Decision' })
    if (-not $reviews.Count) { return [pscustomobject]@{ State = 'Unreviewed'; Reviewer = $null; Since = $Item.Created } }
    $last = $reviews[-1]
    $answers = @($Item.Events | Where-Object {
        $_.At -gt $last.At -and ($_.Kind -eq 'Commit' -or ($_.Kind -eq 'Answer' -and $last.Kind -ne 'Approved'))
    })
    if ($answers.Count) { return [pscustomobject]@{ State = 'ReReview'; Reviewer = $last.By; Since = $answers[0].At } }
    $state = switch ($last.Kind) { 'Approved' { 'Approved' } 'Changes' { 'WaitAuthor' } default { 'Decision' } }
    [pscustomobject]@{ State = $state; Reviewer = $last.By; Since = $last.At }
}

# Every PR as maintainer $Me sees it at $Now: its Tier (1 to 4, 0 when it is
# not in the queue), why it is out (Skip, SkipKind) and notes.
function Get-ReviewQueue($Items, [string]$Me, [datetime]$Now) {
    foreach ($item in $Items) {
        $review = Get-ReviewState $item
        $mine = Test-ClaimedBy $item.Claim $Me
        # whose it is comes first, through the claims' own rule: a PR that
        # -Claim refuses is never offered
        $refusal = Get-ClaimRefusal $item.Claim $Me $Now
        $held = @($item.Labels | Where-Object { $ReviewQueueSkipLabels -contains $_ })
        $kind = $null; $skip = $null
        if ($item.Author -eq $Me) { $kind = 'Own'; $skip = 'your own PR' }
        elseif ($refusal) { $kind = 'Taken'; $skip = $refusal }
        elseif ($item.Bot) { $kind = 'Bot'; $skip = 'bot (dependency update: AGENTS.md section 13)' }
        elseif ($item.Draft) { $kind = 'Draft'; $skip = 'draft' }
        elseif ($held.Count) { $kind = 'Label'; $skip = $held -join ', ' }
        elseif ($item.Queued) { $kind = 'Queued'; $skip = 'in the merge queue' }
        elseif ($review.State -eq 'Approved') { $kind = 'Approved'; $skip = "approved by $($review.Reviewer), to merge" }
        elseif ($review.State -eq 'WaitAuthor') { $kind = 'WaitAuthor'; $skip = "changes asked by $($review.Reviewer), waiting on its author" }
        elseif ($review.State -eq 'Decision') { $kind = 'Decision'; $skip = "waiting on a decision ($($review.Reviewer)'s review)" }
        elseif ($item.Ci -eq 'Fail') { $kind = 'CiRed'; $skip = 'CI red: waiting on its author' }
        $tier = 0
        $notes = @()
        if (-not $skip) {
            $tier = if ($review.State -eq 'ReReview') { 1 } elseif ($item.Crash) { 2 } elseif ($item.Fix) { 3 } else { 4 }
            if ($mine) { $notes += 'claimed by you' }
            if ($review.State -eq 'ReReview' -and $review.Reviewer -ne $Me) { $notes += "last reviewed by $($review.Reviewer)" }
            if ($item.Ci -eq 'Approval') { $notes += 'CI waits for Approve and run' }
            elseif ($item.Ci -eq 'Run') { $notes += 'CI running' }
            elseif ($item.Ci -eq 'None') { $notes += 'no CI yet' }
            if ($item.Conflict) { $notes += 'conflict with main' }
            if ($item.CrashIssues.Count) { $notes += 'crash ' + (($item.CrashIssues | ForEach-Object { "#$_" }) -join ' ') }
        }
        [pscustomobject]@{
            Number = $item.Number; Title = $item.Title; Url = $item.Url; Author = $item.Author
            Tier = $tier; Kind = @('', 're-review', 'crash', 'fix', 'new')[$tier]
            Rank = $(if ($item.Crash) { 0 } elseif ($item.Fix) { 1 } else { 2 })
            Since = $review.Since; State = $review.State; Reviewer = $review.Reviewer
            Mine = $mine; Queued = $item.Queued; Skip = $skip; SkipKind = $kind; Notes = $notes
            Ci = $item.Ci; Conflict = $item.Conflict
        }
    }
}

# The queue in order: the PRs $Me already claimed first (finish what you
# started), then tier, crash / fix / rest, longest waiting, oldest number.
function Get-OrderedReviewQueue($Entries) {
    @($Entries | Where-Object { $_.Tier -gt 0 } | Sort-Object `
        @{ Expression = { -not $_.Mine } }, `
        @{ Expression = { $_.Tier } }, `
        @{ Expression = { $_.Rank } }, `
        @{ Expression = { $_.Since } }, `
        @{ Expression = { $_.Number } })
}

# What waits on $Me before anything new (-Pending), oldest first:
#   Merge     their ✅ is the last review, no commit since, not in the
#             merge queue, claimed or not (Mine tells which; one that is not
#             claimed slipped by: claim it before taking it further);
#   Decision  their ⚠️ is the last review, nobody answered since.
function Get-PendingReviews($Entries, [string]$Me) {
    $merge = @($Entries | Where-Object { $_.State -eq 'Approved' -and $_.Reviewer -eq $Me -and -not $_.Queued } | Sort-Object Since, Number)
    $decision = @($Entries | Where-Object { $_.State -eq 'Decision' -and $_.Reviewer -eq $Me } | Sort-Object Since, Number)
    [pscustomobject]@{ Merge = $merge; Decision = $decision }
}
