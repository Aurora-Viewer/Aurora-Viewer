# Review queue fixtures (scripts/tools/review-queue.ps1): pull requests as
# GitHub's GraphQL gives them, and where the rules put them. No GitHub call;
# check.ps1 and the CI run it.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/review-queue.ps1"
$failures = 0
function Assert-Queue([bool]$Condition, [string]$Message) {
    if (-not $Condition) { Write-Host "FAIL: $Message" -ForegroundColor Red; $script:failures++ }
}

$now = [datetime]::SpecifyKind([datetime]'2026-11-27T12:00:00', [DateTimeKind]::Utc)
function At([double]$HoursAgo) { $now.AddHours(-$HoursAgo).ToString('yyyy-MM-ddTHH:mm:ssZ') }

# A GraphQL pullRequest node. -Comments: @(login, association, hours ago,
# body); -Reviews: @(login, association, hours ago, state); -Commits:
# @(hours ago, parents); -Assigned: @(login, hours ago); -Closing: @(number,
# title, labels). Defaults: an outside contributor's PR, green CI, nothing said.
function New-Node([int]$Number, [string]$Title = 'feat(ui): something', [string]$Author = 'alice',
    [string[]]$Labels = @(), [object[]]$Comments = @(), [object[]]$Reviews = @(), [object[]]$Commits = @(, @(200, 1)),
    [string]$Rollup = 'SUCCESS', [string[]]$Suites = @('SUCCESS'), [string]$Body = 'No issue',
    [object[]]$Closing = @(), [string[]]$Assignees = @(), [object[]]$Assigned = @(),
    [switch]$Draft, [switch]$Queued, [switch]$Bot, [switch]$Conflict, [double]$CreatedHoursAgo = 300) {
    [pscustomobject]@{
        number = $Number; title = $Title; url = "https://example.invalid/pull/$Number"; body = $Body; state = 'OPEN'
        isDraft = [bool]$Draft; createdAt = (At $CreatedHoursAgo); mergeable = $(if ($Conflict) { 'CONFLICTING' } else { 'MERGEABLE' })
        author = [pscustomobject]@{ __typename = $(if ($Bot) { 'Bot' } else { 'User' }); login = $Author }
        labels = [pscustomobject]@{ nodes = @($Labels | ForEach-Object { [pscustomobject]@{ name = $_ } }) }
        mergeQueueEntry = $(if ($Queued) { [pscustomobject]@{ id = 'q' } } else { $null }); autoMergeRequest = $null
        assignees = [pscustomobject]@{ nodes = @($Assignees | ForEach-Object { [pscustomobject]@{ login = $_ } }) }
        timelineItems = [pscustomobject]@{ nodes = @($Assigned | ForEach-Object { [pscustomobject]@{ createdAt = (At $_[1]); assignee = [pscustomobject]@{ login = $_[0] } } }) }
        closingIssuesReferences = [pscustomobject]@{ nodes = @($Closing | ForEach-Object {
            [pscustomobject]@{ number = $_[0]; title = $_[1]; labels = [pscustomobject]@{ nodes = @($_[2] | Where-Object { $_ } | ForEach-Object { [pscustomobject]@{ name = $_ } }) } } }) }
        commits = [pscustomobject]@{ nodes = @([pscustomobject]@{ commit = [pscustomobject]@{
            statusCheckRollup = $(if ($Rollup) { [pscustomobject]@{ state = $Rollup } } else { $null })
            checkSuites = [pscustomobject]@{ nodes = @($Suites | ForEach-Object { [pscustomobject]@{ conclusion = $_ } }) } } }) }
        authored = [pscustomobject]@{ nodes = @($Commits | ForEach-Object { [pscustomobject]@{ commit = [pscustomobject]@{ committedDate = (At $_[0]); parents = [pscustomobject]@{ totalCount = $_[1] } } } }) }
        comments = [pscustomobject]@{ nodes = @($Comments | ForEach-Object { [pscustomobject]@{ author = [pscustomobject]@{ login = $_[0] }; authorAssociation = $_[1]; createdAt = (At $_[2]); body = $_[3] } }) }
        reviews = [pscustomobject]@{ nodes = @($Reviews | ForEach-Object { [pscustomobject]@{ author = [pscustomobject]@{ login = $_[0] }; authorAssociation = $_[1]; submittedAt = (At $_[2]); state = $_[3] } }) }
    }
}
function Get-Entry($Node, [string]$Me = 'maya', $Issues = @{}) {
    Get-ReviewQueue @(ConvertTo-QueueItem $Node $Issues) $Me $now
}
$changes = "## Changes requested`n`nTwo points."
$approved = "## Review`n`n**Verdict: ✅ ready to merge**`n`n| Check | Result |`n|---|---|`n| CI | ✅ |"
$warn = "## Review`n`n**Verdict: ⚠️ needs the macOS hand test**`n`n| CI | ✅ |"
$blocked = "## Review`n`n**Verdict: ❌ blocked**"

# --- the four tiers --------------------------------------------------------
$e = Get-Entry (New-Node 1)
Assert-Queue ($e.Tier -eq 4 -and $e.Kind -eq 'new') 'an untouched PR is new (tier 4)'
$e = Get-Entry (New-Node 2 -Labels 'fix')
Assert-Queue ($e.Tier -eq 3) 'the fix label is tier 3'
$e = Get-Entry (New-Node 2 -Title 'fix(chat): keep the tab')
Assert-Queue ($e.Tier -eq 3) 'a fix(area): title is tier 3'
$e = Get-Entry (New-Node 3 -Title 'fix(render): no crash when the GPU is lost' -Labels 'fix')
Assert-Queue ($e.Tier -eq 2) 'a crash in the title is tier 2, before fix'
$e = Get-Entry (New-Node 4 -Body 'Closes #900' -Closing @(, @(900, 'Viewer stops at login', @('crash-triaged'))))
Assert-Queue ($e.Tier -eq 2 -and ($e.Notes -join ' ') -match '#900') 'a linked issue signed by the crash triage is tier 2, named in the notes'
$e = Get-Entry (New-Node 5 -Body "Refs #901`n")
Assert-Queue ($e.Tier -eq 4) 'a Refs to an unknown issue changes nothing'
$e = Get-Entry (New-Node 5 -Body "Refs #901`n") 'maya' @{ 901 = [pscustomobject]@{ Title = 'Panic in the mesh loader'; Labels = @() } }
Assert-Queue ($e.Tier -eq 2) 'a Refs to a crash issue is tier 2'
$e = Get-Entry (New-Node 6 -Title 'feat(ui): a crash window with more details')
Assert-Queue ($e.Tier -eq 4) 'the crash window is no crash'
$e = Get-Entry (New-Node 7 -Comments @(, @('maya', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(50, 1)))
Assert-Queue ($e.Tier -eq 1 -and $e.Kind -eq 're-review') 'your own re-review: a commit of the author after your changes asked (tier 1)'

# --- what counts as a review and as an answer ------------------------------
$e = Get-Entry (New-Node 10 -Comments @(, @('maya', 'MEMBER', 100, $changes)))
Assert-Queue ($e.SkipKind -eq 'WaitAuthor') 'changes asked with no answer: waiting on the author'
$e = Get-Entry (New-Node 10 -Comments @(, @('maya', 'MEMBER', 100, $blocked)))
Assert-Queue ($e.SkipKind -eq 'WaitAuthor') 'a ❌ verdict waits on the author'
$e = Get-Entry (New-Node 11 -Comments @(@('maya', 'MEMBER', 100, $changes), @('alice', 'CONTRIBUTOR', 20, 'Thanks, done.')))
Assert-Queue ($e.Tier -eq 1) 'an author comment after changes asked is an answer'
$e = Get-Entry (New-Node 12 -Comments @(, @('maya', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(50, 2)))
Assert-Queue ($e.SkipKind -eq 'WaitAuthor') 'a merge of main is no answer'
$e = Get-Entry (New-Node 13 -Comments @(, @('alice', 'CONTRIBUTOR', 100, $approved)))
Assert-Queue ($e.Tier -eq 4) 'the author''s own review comment is not a maintainer review'
$e = Get-Entry (New-Node 14 -Comments @(, @('github-actions', 'NONE', 100, "## Changes requested`n`nThe description misses…")))
Assert-Queue ($e.Tier -eq 4) 'the description workflow''s comment is not a review'
$e = Get-Entry (New-Node 15 -Comments @(, @('bob', 'CONTRIBUTOR', 100, $changes)))
Assert-Queue ($e.Tier -eq 4) 'an outsider''s review comment is not a maintainer review'
$e = Get-Entry (New-Node 16 -Reviews @(, @('maya', 'MEMBER', 100, 'CHANGES_REQUESTED')))
Assert-Queue ($e.SkipKind -eq 'WaitAuthor') 'a GitHub review asking for changes is a review'
$e = Get-Entry (New-Node 17 -Comments @(@('maya', 'MEMBER', 100, $approved), @('alice', 'CONTRIBUTOR', 20, 'Thanks!')))
Assert-Queue ($e.SkipKind -eq 'Approved') 'after an approval a comment is no answer'
$e = Get-Entry (New-Node 18 -Comments @(, @('maya', 'MEMBER', 100, $approved)) -Commits @(@(200, 1), @(20, 1)))
Assert-Queue ($e.Tier -eq 1) 'after an approval a new commit makes a re-review'

# --- left out ----------------------------------------------------------------
$e = Get-Entry (New-Node 20 -Author 'maya')
Assert-Queue ($e.SkipKind -eq 'Own') 'your own PR is left out'
$e = Get-Entry (New-Node 21 -Author 'dependabot[bot]' -Bot)
Assert-Queue ($e.SkipKind -eq 'Bot') 'a bot''s PR is left out'
$e = Get-Entry (New-Node 22 -Draft)
Assert-Queue ($e.SkipKind -eq 'Draft') 'a draft is left out'
foreach ($l in 'on-hold', 'waiting-for-slot', 'needs-description', 'needs-viewer-test') {
    $e = Get-Entry (New-Node 23 -Labels $l)
    Assert-Queue ($e.SkipKind -eq 'Label') "the $l label is left out"
}
$e = Get-Entry (New-Node 24 -Queued)
Assert-Queue ($e.SkipKind -eq 'Queued') 'a PR in the merge queue is left out'
$e = Get-Entry (New-Node 25 -Rollup 'FAILURE')
Assert-Queue ($e.SkipKind -eq 'CiRed') 'red CI is left out'
$e = Get-Entry (New-Node 26 -Comments @(, @('tom', 'MEMBER', 100, $warn)))
Assert-Queue ($e.SkipKind -eq 'Decision') 'a ⚠️ review with no answer waits on a decision'
$e = Get-Entry (New-Node 27 -Rollup 'PENDING' -Suites 'ACTION_REQUIRED')
Assert-Queue ($e.Tier -eq 4 -and ($e.Notes -join ' ') -match 'Approve and run') 'CI waiting for Approve and run stays in, with a note'
$e = Get-Entry (New-Node 28 -Conflict)
Assert-Queue ($e.Tier -eq 4 -and ($e.Notes -join ' ') -match 'conflict') 'a conflict stays in, with a note'

# --- with the claims (review-claim.ps1's own rules) ---------------------------
$e = Get-Entry (New-Node 30 -Assignees 'tom' -Assigned @(, @('tom', 10)))
Assert-Queue ($e.SkipKind -eq 'Taken' -and $e.Skip -match 'tom') 'another maintainer''s claim is left out, naming them'
$e = Get-Entry (New-Node 31 -Assignees 'maya' -Assigned @(, @('maya', 10)))
Assert-Queue ($e.Mine -and $e.Tier -gt 0 -and ($e.Notes -join ' ') -match 'claimed by you') 'your claim stays in, noted'
$e = Get-Entry (New-Node 32 -Comments @(, @('tom', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(10, 1)))
Assert-Queue ($e.SkipKind -eq 'Taken' -and $e.Skip -match 're-review for tom') 'a re-review held for another reviewer is left out'
$e = Get-Entry (New-Node 33 -Comments @(, @('tom', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(60, 1)))
Assert-Queue ($e.Tier -eq 1 -and ($e.Notes -join ' ') -match 'last reviewed by tom') 'after the hold, anyone''s re-review, naming the last reviewer'
$e = Get-Entry (New-Node 34 -Comments @(, @('tom', 'MEMBER', 100, $warn)) -Commits @(@(200, 1), @(10, 1)))
Assert-Queue ($e.SkipKind -eq 'Taken') 'an answer to a ⚠️ is held for its reviewer, as the claims say'
$e = Get-Entry (New-Node 35 -Author 'alice' -Assignees 'alice')
Assert-Queue ($e.Tier -eq 4) 'the author assigned to their own PR claims nothing'

# --- order ---------------------------------------------------------------------
$items = @(
    (New-Node 40 -CreatedHoursAgo 500),
    (New-Node 41 -Labels 'fix' -CreatedHoursAgo 100),
    (New-Node 42 -Title 'fix(net): crash on teleport' -CreatedHoursAgo 50),
    (New-Node 43 -Comments @(, @('maya', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(5, 1))),
    (New-Node 44 -Assignees 'maya' -Assigned @(, @('maya', 1)) -CreatedHoursAgo 10),
    (New-Node 45 -CreatedHoursAgo 900)
) | ForEach-Object { ConvertTo-QueueItem $_ @{} }
$order = @(Get-OrderedReviewQueue @(Get-ReviewQueue $items 'maya' $now) | ForEach-Object { $_.Number })
Assert-Queue (($order -join ',') -eq '44,43,42,41,45,40') "order: claimed, re-review, crash, fix, then the longest waiting (got $($order -join ','))"
$rr = @(
    (New-Node 50 -Title 'feat(ui): a' -Comments @(, @('maya', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(5, 1))),
    (New-Node 51 -Title 'fix(ui): b' -Comments @(, @('maya', 'MEMBER', 100, $changes)) -Commits @(@(200, 1), @(4, 1)))
) | ForEach-Object { ConvertTo-QueueItem $_ @{} }
$order = @(Get-OrderedReviewQueue @(Get-ReviewQueue $rr 'maya' $now) | ForEach-Object { $_.Number })
Assert-Queue (($order -join ',') -eq '51,50') 'inside a tier, a fix before the rest'

# --- what waits on you (-Pending) ------------------------------------------------
$pendingItems = @(
    (New-Node 60 -Comments @(, @('maya', 'MEMBER', 100, $approved)) -Assignees 'maya' -Assigned @(, @('maya', 120))),
    (New-Node 61 -Comments @(, @('maya', 'MEMBER', 100, $approved)) -Assignees 'maya' -Assigned @(, @('maya', 120)) -Commits @(@(200, 1), @(20, 1))),
    (New-Node 62 -Comments @(, @('maya', 'MEMBER', 100, $approved)) -Assignees 'maya' -Assigned @(, @('maya', 120)) -Queued),
    (New-Node 63 -Comments @(, @('maya', 'MEMBER', 100, $approved))),
    (New-Node 64 -Comments @(, @('tom', 'MEMBER', 100, $approved)) -Assignees 'tom' -Assigned @(, @('tom', 120))),
    (New-Node 65 -Comments @(, @('maya', 'MEMBER', 100, $warn))),
    (New-Node 66 -Comments @(@('maya', 'MEMBER', 100, $warn), @('alice', 'CONTRIBUTOR', 20, 'Tested, it works.'))),
    (New-Node 67 -Comments @(, @('tom', 'MEMBER', 100, $warn))),
    (New-Node 68 -Comments @(, @('maya', 'MEMBER', 100, $changes)))
) | ForEach-Object { ConvertTo-QueueItem $_ @{} }
$pend = Get-PendingReviews @(Get-ReviewQueue $pendingItems 'maya' $now) 'maya'
$merge = @($pend.Merge | ForEach-Object { $_.Number })
$decision = @($pend.Decision | ForEach-Object { $_.Number })
Assert-Queue (($merge -join ',') -eq '60,63') "to merge: your ✅ with no commit since, not queued, claimed or not (got $($merge -join ','))"
Assert-Queue ((@($pend.Merge | Where-Object { $_.Number -eq 60 })[0].Mine) -and -not (@($pend.Merge | Where-Object { $_.Number -eq 63 })[0].Mine)) 'an approval not claimed is told apart'
Assert-Queue (($decision -join ',') -eq '65') "on a decision: your ⚠️ with no answer since (got $($decision -join ','))"
$e = Get-Entry (New-Node 67 -Comments @(, @('tom', 'MEMBER', 100, $warn)))
Assert-Queue ($e.SkipKind -eq 'Decision' -and -not (Get-ClaimRefusal (ConvertTo-ClaimItem (New-Node 67 -Comments @(, @('tom', 'MEMBER', 100, $warn)))) 'maya' $now)) 'another reviewer''s ⚠️ stays open to claim'

if ($failures) { Write-Host "$failures review queue test(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Review queue rules: all tests pass.' -ForegroundColor Green
