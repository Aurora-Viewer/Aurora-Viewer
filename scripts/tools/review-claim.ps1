# Rules of the review claims (AGENTS.md section 11, HUMANS.md "Review
# claims"): how two maintainers stay off each other's pull requests. Pure
# functions, no GitHub call: scripts/review-claim.ps1 reads GitHub and applies
# them, scripts/test-review-claim.ps1 tests them.
#
# A claim is an assignee of the PR other than its author. A maintainer
# assigns themselves before reading someone else's PR (review-claim.ps1
# -Claim) and removes themselves (-Release) once their review hands the PR
# on (a ❌ or ⚠️ verdict, a "## Changes requested") or when they stop without
# a review; a ✅ keeps the claim until the merge. A claim with no word from its
# maintainer for $ReviewClaimStaleDays days is shown as stale, and still
# respected: the human asks the claimer.
#
# Re-review hold: once the author answers a maintainer's review (a commit of
# their own, a comment, a review reply; after an approval, only a commit),
# the next round belongs to that reviewer for $ReviewClaimHoldDays days,
# then to anyone. Before the author answers, the PR waits on them and holds
# nothing.

. "$PSScriptRoot/pr-slots.ps1"

$ReviewClaimStaleDays = 3
$ReviewClaimHoldDays = 2

# A maintainer's review comment: its heading opens the comment. "Relecture"
# is the French heading of the PRs reviewed before the switch to English.
$ReviewHeading = '^\s*## (Review|Relecture|Maintainer review|Changes requested)\b'

# Whether a comment is a maintainer's review comment, and what it says:
# Approved (a ✅ verdict), or Other (anything that hands the PR on: ❌, ⚠️,
# Changes requested, no verdict line), or $null for any other comment.
function Get-ReviewCommentKind([string]$Body) {
    if (-not ($Body -match $ReviewHeading)) { return $null }
    if ($Matches[1] -ne 'Changes requested' -and $Body -match 'Verdict ?: ✅') { return 'Approved' }
    'Other'
}

# A GitHub time as UTC: ConvertFrom-Json of PowerShell 7 turns ISO strings
# into local times, 5.1 leaves them as strings.
function ConvertTo-UtcTime($Value) {
    if ($Value -is [datetime]) {
        if ($Value.Kind -eq [DateTimeKind]::Unspecified) { return [datetime]::SpecifyKind($Value, [DateTimeKind]::Utc) }
        return $Value.ToUniversalTime()
    }
    [datetime]::Parse([string]$Value, [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]'AdjustToUniversal, AssumeUniversal')
}

# One pull request, from the fields review-claim.ps1 reads, to what the rules
# need: its claims, oldest first (a claim whose time is unknown last), and
# who said something on it and when.
function ConvertTo-ClaimItem($Node) {
    $author = [string]$Node.author.login
    # who said something and when; events: maintainers' reviews and the
    # author's answers, for the re-review hold
    $said = @()
    $events = @()
    foreach ($c in $Node.comments.nodes) {
        $by = [string]$c.author.login
        if (-not $by -or -not $c.createdAt) { continue }
        $at = ConvertTo-UtcTime $c.createdAt
        $said += [pscustomobject]@{ By = $by; At = $at }
        if ($by -eq $author) { $events += [pscustomobject]@{ Kind = 'Answer'; By = $by; At = $at } }
        elseif ($by -ne 'github-actions' -and (Test-PrSlotTeam ([string]$c.authorAssociation))) {
            $kind = Get-ReviewCommentKind ([string]$c.body)
            if ($kind) { $events += [pscustomobject]@{ Kind = $kind; By = $by; At = $at } }
        }
    }
    foreach ($r in $Node.reviews.nodes) {
        $by = [string]$r.author.login
        if (-not $by -or -not $r.submittedAt) { continue }
        $at = ConvertTo-UtcTime $r.submittedAt
        $said += [pscustomobject]@{ By = $by; At = $at }
        if ($by -eq $author) { $events += [pscustomobject]@{ Kind = 'Answer'; By = $by; At = $at } }
        elseif (Test-PrSlotTeam ([string]$r.authorAssociation)) {
            $kind = switch ([string]$r.state) { 'APPROVED' { 'Approved' } 'CHANGES_REQUESTED' { 'Other' } default { $null } }
            if ($kind) { $events += [pscustomobject]@{ Kind = $kind; By = $by; At = $at } }
        }
    }
    # the author's own commits answer a review; a merge of main does not
    foreach ($c in $Node.authored.nodes) {
        if ($c.commit.committedDate -and $c.commit.parents.totalCount -lt 2) {
            $events += [pscustomobject]@{ Kind = 'Commit'; By = $author; At = (ConvertTo-UtcTime $c.commit.committedDate) }
        }
    }
    # the time of a claim is its last assignment event; the PR's author
    # assigned to it claims nothing
    $claims = @()
    foreach ($a in $Node.assignees.nodes) {
        $login = [string]$a.login
        if (-not $login -or $login -eq $author) { continue }
        $since = $null
        foreach ($e in $Node.timelineItems.nodes) {
            if ($e.assignee.login -eq $login -and $e.createdAt) { $since = (ConvertTo-UtcTime $e.createdAt) }
        }
        $claims += [pscustomobject]@{ Login = $login; Since = $since }
    }
    [pscustomobject]@{
        Number = [int]$Node.number; Title = [string]$Node.title; Url = [string]$Node.url
        Author = $author; State = [string]$Node.state
        Claims = @($claims | Sort-Object @{ Expression = { $null -eq $_.Since } }, @{ Expression = { $_.Since } }, @{ Expression = { $_.Login } })
        Said = $said
        Events = @($events | Sort-Object At)
    }
}

# The re-review hold of the PR at $Now, or $null: the reviewer of the last
# maintainer review, the author's first answer since (Since) and when the
# hold ends (Until).
function Get-ReReviewHold($Item, [datetime]$Now) {
    $reviews = @($Item.Events | Where-Object { $_.Kind -in 'Approved', 'Other' })
    if (-not $reviews.Count) { return $null }
    $last = $reviews[-1]
    # after an approval only a new commit reopens the review: a "thanks" does not
    $answer = @($Item.Events | Where-Object {
        $_.At -gt $last.At -and ($_.Kind -eq 'Commit' -or ($_.Kind -eq 'Answer' -and $last.Kind -ne 'Approved'))
    }) | Select-Object -First 1
    if (-not $answer) { return $null }
    $until = $answer.At.AddDays($ReviewClaimHoldDays)
    if ($Now -ge $until) { return $null }
    [pscustomobject]@{ Reviewer = $last.By; Since = $answer.At; Until = $until }
}

# Whether $Me holds a claim on the PR.
function Test-ClaimedBy($Item, [string]$Me) {
    [bool]@($Item.Claims | Where-Object { $_.Login -eq $Me }).Count
}

# Why $Me may not claim a PR at $Now, or $null: their own PR, a PR another
# maintainer has claimed (never taken from them: the human asks them), or a
# re-review held for its previous reviewer.
function Get-ClaimRefusal($Item, [string]$Me, [datetime]$Now) {
    if ($Item.Author -eq $Me) { return 'it is your own PR' }
    if (Test-ClaimedBy $Item $Me) { return $null }
    $other = @($Item.Claims)[0]
    if ($other) { return "claimed by $($other.Login); ask them before taking it" }
    $hold = Get-ReReviewHold $Item $Now
    if ($hold -and $hold.Reviewer -ne $Me) {
        $hours = [int][Math]::Ceiling(($hold.Until - $Now).TotalHours)
        return "re-review for $($hold.Reviewer), open to anyone in $hours h"
    }
    $null
}

# After $Me assigned themselves: the maintainer whose claim came first, if it
# is not $Me (two claims a few seconds apart: the later one backs off), else
# $null.
function Get-EarlierClaim($Item, [string]$Me) {
    $first = @($Item.Claims)[0]
    if (-not $first -or $first.Login -eq $Me) { return $null }
    $first.Login
}

# Each claim of the PR with the last word of its maintainer (their claim, a
# comment, a review) and whether it is stale. $Now: the time the rules
# compare with (a fixed one in the tests).
function Get-ClaimStatus($Item, [datetime]$Now) {
    foreach ($c in $Item.Claims) {
        $login = $c.Login
        $last = @(@($Item.Said | Where-Object { $_.By -eq $login } | ForEach-Object { $_.At }) + @($c.Since) | Where-Object { $_ } | Sort-Object) | Select-Object -Last 1
        $days = if ($last) { [int][Math]::Floor(($Now - $last).TotalDays) } else { $null }
        [pscustomobject]@{
            Login = $login; Since = $c.Since; LastWord = $last; Days = $days
            Stale = ($null -ne $days -and $days -ge $ReviewClaimStaleDays)
        }
    }
}
