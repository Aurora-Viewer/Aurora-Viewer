# Review claim fixtures (scripts/tools/review-claim.ps1): pull requests as
# GitHub's GraphQL gives them, and what the rules make of their claims. No
# GitHub call; check.ps1 and the CI run it.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/review-claim.ps1"
$failures = 0
function Assert-Claim([bool]$Condition, [string]$Message) {
    if (-not $Condition) { Write-Host "FAIL: $Message" -ForegroundColor Red; $script:failures++ }
}

$now = [datetime]::SpecifyKind([datetime]'2026-11-27T12:00:00', [DateTimeKind]::Utc)
function At([double]$HoursAgo) { $now.AddHours(-$HoursAgo).ToString('yyyy-MM-ddTHH:mm:ssZ') }

# A GraphQL pullRequest node. -Assigned: @(login, hours ago) per assignment
# event; -Comments: @(login, hours ago[, association, body]); -Reviews:
# @(login, hours ago[, association, state]); -Commits: @(hours ago, parents).
function New-Node([int]$Number = 1, [string]$Author = 'alice', [string[]]$Assignees = @(),
    [object[]]$Assigned = @(), [object[]]$Comments = @(), [object[]]$Reviews = @(), [object[]]$Commits = @()) {
    [pscustomobject]@{
        number = $Number; title = 'feat(ui): something'; url = "https://example.invalid/pull/$Number"; state = 'OPEN'
        author = [pscustomobject]@{ login = $Author }
        assignees = [pscustomobject]@{ nodes = @($Assignees | ForEach-Object { [pscustomobject]@{ login = $_ } }) }
        timelineItems = [pscustomobject]@{ nodes = @($Assigned | ForEach-Object { [pscustomobject]@{ createdAt = (At $_[1]); assignee = [pscustomobject]@{ login = $_[0] } } }) }
        comments = [pscustomobject]@{ nodes = @($Comments | ForEach-Object { [pscustomobject]@{ author = [pscustomobject]@{ login = $_[0] }; createdAt = (At $_[1])
            authorAssociation = $(if ($_.Count -gt 2) { $_[2] } else { 'CONTRIBUTOR' }); body = $(if ($_.Count -gt 3) { $_[3] } else { 'A comment.' }) } }) }
        reviews = [pscustomobject]@{ nodes = @($Reviews | ForEach-Object { [pscustomobject]@{ author = [pscustomobject]@{ login = $_[0] }; submittedAt = (At $_[1])
            authorAssociation = $(if ($_.Count -gt 2) { $_[2] } else { 'CONTRIBUTOR' }); state = $(if ($_.Count -gt 3) { $_[3] } else { 'COMMENTED' }) } }) }
        authored = [pscustomobject]@{ nodes = @($Commits | ForEach-Object { [pscustomobject]@{ commit = [pscustomobject]@{ committedDate = (At $_[0]); parents = [pscustomobject]@{ totalCount = $_[1] } } } }) }
    }
}

# --- what a claim is ---------------------------------------------------------
$i = ConvertTo-ClaimItem (New-Node)
Assert-Claim ($i.Claims.Count -eq 0 -and -not (Get-ClaimRefusal $i 'maya' $now)) 'no assignee: no claim, free to claim'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'alice' -Assigned @(, @('alice', 10)))
Assert-Claim ($i.Claims.Count -eq 0 -and -not (Get-ClaimRefusal $i 'maya' $now)) 'the author assigned to their own PR claims nothing'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 10)))
$r = Get-ClaimRefusal $i 'maya' $now
Assert-Claim ($r -and $r -match 'tom') 'another maintainer''s claim is refused, naming them'
Assert-Claim (-not (Test-ClaimedBy $i 'maya')) 'another maintainer''s claim is not yours'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'maya' -Assigned @(, @('maya', 10)))
Assert-Claim ((Test-ClaimedBy $i 'maya') -and -not (Get-ClaimRefusal $i 'maya' $now)) 'your own claim: yours, nothing refused'
$i = ConvertTo-ClaimItem (New-Node -Author 'maya')
Assert-Claim ((Get-ClaimRefusal $i 'maya' $now) -match 'own PR') 'your own PR is refused'

# --- two claims a few seconds apart -------------------------------------------
$i = ConvertTo-ClaimItem (New-Node -Assignees 'maya', 'tom' -Assigned @(@('tom', 0.01), @('maya', 0.005)))
Assert-Claim ((Get-EarlierClaim $i 'maya') -eq 'tom') 'the later claim backs off before the earlier one'
Assert-Claim (-not (Get-EarlierClaim $i 'tom')) 'the earlier claim stays'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'tom', 'maya' -Assigned @(, @('maya', 1)))
Assert-Claim ($i.Claims[0].Login -eq 'maya' -and -not (Get-EarlierClaim $i 'maya')) 'a claim whose time is unknown comes after a dated one'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'maya' -Assigned @(@('maya', 50), @('maya', 2)))
Assert-Claim ($i.Claims[0].Since -eq [datetime]::Parse((At 2), [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]'AdjustToUniversal, AssumeUniversal')) 'a claim takes the time of its last assignment'

# --- stale claims -------------------------------------------------------------
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 100)))) $now)
Assert-Claim ($s[0].Stale -and $s[0].Days -eq 4) 'nothing from the claimer for 4 days: stale'
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 100)) -Comments @(, @('tom', 20)))) $now)
Assert-Claim (-not $s[0].Stale) 'a comment of the claimer keeps the claim fresh'
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 100)) -Reviews @(, @('tom', 20)))) $now)
Assert-Claim (-not $s[0].Stale) 'a review of the claimer keeps the claim fresh'
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 100)) -Comments @(, @('alice', 1)))) $now)
Assert-Claim ($s[0].Stale) 'someone else''s comment does not keep the claim fresh'
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom' -Assigned @(, @('tom', 30)))) $now)
Assert-Claim (-not $s[0].Stale) 'a claim of a day ago is fresh'
$s = @(Get-ClaimStatus (ConvertTo-ClaimItem (New-Node -Assignees 'tom')) $now)
Assert-Claim (-not $s[0].Stale -and $null -eq $s[0].Days) 'a claim with no known time is not called stale'

# --- re-review hold -----------------------------------------------------------
$changes = "## Changes requested`n`nTwo points."
$approved = "## Review`n`n**Verdict: ✅ ready to merge**"
$warn = "## Review`n`n**Verdict: ⚠️ needs the macOS hand test**"
$review = @('tom', 100, 'MEMBER', $changes)
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review))
Assert-Claim (-not (Get-ReReviewHold $i $now) -and -not (Get-ClaimRefusal $i 'maya' $now)) 'changes asked, no answer yet: no hold'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review) -Commits @(, @(10, 1)))
$h = Get-ReReviewHold $i $now
Assert-Claim ($h -and $h.Reviewer -eq 'tom') 'a commit of the author after changes asked holds the re-review for its reviewer'
$r = Get-ClaimRefusal $i 'maya' $now
Assert-Claim ($r -match 'tom' -and $r -match '38 h') 'another maintainer is refused during the hold, with the hours left'
Assert-Claim (-not (Get-ClaimRefusal $i 'tom' $now)) 'the previous reviewer may claim their re-review'
$i = ConvertTo-ClaimItem (New-Node -Comments @($review, @('alice', 10)))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'tom') 'an author comment is an answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review) -Reviews @(, @('alice', 10, 'CONTRIBUTOR', 'COMMENTED')))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'tom') 'an author review reply is an answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review) -Commits @(, @(60, 1)))
Assert-Claim (-not (Get-ReReviewHold $i $now) -and -not (Get-ClaimRefusal $i 'maya' $now)) 'the hold ends 2 days after the answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review) -Commits @(, @(10, 2)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'a merge of main is no answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, $review) -Commits @(, @(150, 1)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'a commit before the review is no answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(@('tom', 100, 'MEMBER', $approved), @('alice', 10)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'after an approval a comment is no answer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, @('tom', 100, 'MEMBER', $approved)) -Commits @(, @(10, 1)))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'tom') 'after an approval a new commit holds the re-review'
$i = ConvertTo-ClaimItem (New-Node -Comments @(@('tom', 100, 'MEMBER', $warn), @('alice', 10)))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'tom') 'an answer to a ⚠️ review holds it too'
$i = ConvertTo-ClaimItem (New-Node -Reviews @(, @('tom', 100, 'MEMBER', 'CHANGES_REQUESTED')) -Commits @(, @(10, 1)))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'tom') 'a GitHub review asking for changes counts as a review'
$i = ConvertTo-ClaimItem (New-Node -Comments @(@('tom', 100, 'MEMBER', $changes), @('sam', 50, 'MEMBER', $changes)) -Commits @(, @(10, 1)))
Assert-Claim ((Get-ReReviewHold $i $now).Reviewer -eq 'sam') 'the hold goes to the last reviewer'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, @('bob', 100, 'CONTRIBUTOR', $changes)) -Commits @(, @(10, 1)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'an outsider''s review comment holds nothing'
$i = ConvertTo-ClaimItem (New-Node -Comments @(, @('github-actions', 100, 'MEMBER', $changes)) -Commits @(, @(10, 1)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'the description workflow''s comment is not a review'
$i = ConvertTo-ClaimItem (New-Node -Comments @(@('tom', 100, 'MEMBER', 'Looks fine to me.')) -Commits @(, @(10, 1)))
Assert-Claim (-not (Get-ReReviewHold $i $now)) 'a maintainer comment without a review heading is no review'
$i = ConvertTo-ClaimItem (New-Node -Assignees 'sam' -Assigned @(, @('sam', 5)) -Comments @(, $review) -Commits @(, @(10, 1)))
Assert-Claim ((Get-ClaimRefusal $i 'maya' $now) -match 'claimed by sam') 'a claim is named before a hold'

# --- times --------------------------------------------------------------------
$t = ConvertTo-UtcTime '2026-11-27T10:00:00Z'
Assert-Claim ($t.Kind -eq [DateTimeKind]::Utc -and $t.Hour -eq 10) 'an ISO string is read as UTC'
$t = ConvertTo-UtcTime ([datetime]::SpecifyKind([datetime]'2026-11-27T10:00:00', [DateTimeKind]::Unspecified))
Assert-Claim ($t.Kind -eq [DateTimeKind]::Utc -and $t.Hour -eq 10) 'an unspecified time is taken as UTC'

if ($failures) { Write-Host "$failures review claim test(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Review claim rules: all tests pass.' -ForegroundColor Green
