# PR panel fixtures (scripts/tools/prs.ps1): which comments decide a pull
# request's review state and whether it waits on its author. No GitHub call;
# check.ps1 and the CI run it.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/prs.ps1"
$failures = 0
function Assert-Pr([bool]$Condition, [string]$Message) {
    if (-not $Condition) { Write-Host "FAIL: $Message" -ForegroundColor Red; $script:failures++ }
}

$now = [datetime]::SpecifyKind([datetime]'2026-12-12T12:00:00', [DateTimeKind]::Utc)
function At([double]$HoursAgo) { $now.AddHours(-$HoursAgo).ToString('yyyy-MM-ddTHH:mm:ssZ') }

# An open pullRequest node of the panel's query: green CI, one commit 10 hours
# ago. -Comments: @(login, association, hours ago, body), oldest first.
function New-Node([int]$Number, [object[]]$Comments = @()) {
    $commit = [pscustomobject]@{ committedDate = (At 10); parents = [pscustomobject]@{ totalCount = 1 }
        statusCheckRollup = [pscustomobject]@{ state = 'SUCCESS'; contexts = [pscustomobject]@{ nodes = @() } } }
    [pscustomobject]@{
        number = $Number; title = 'feat(ui): something'; url = "https://example.invalid/pull/$Number"
        isDraft = $false; additions = 1; deletions = 0; reviewDecision = $null
        author = [pscustomobject]@{ login = 'alice' }
        labels = [pscustomobject]@{ nodes = @() }
        mergeQueueEntry = $null; autoMergeRequest = $null
        commits = [pscustomobject]@{ nodes = @([pscustomobject]@{ commit = $commit }) }
        authored = [pscustomobject]@{ nodes = @([pscustomobject]@{ commit = $commit }) }
        comments = [pscustomobject]@{ nodes = @($Comments | ForEach-Object {
            [pscustomobject]@{ author = [pscustomobject]@{ login = $_[0] }; authorAssociation = $_[1]; createdAt = (At $_[2]); body = $_[3] } }) }
    }
}
function Get-Row($Node) {
    $GitHub.Data = [pscustomobject]@{ data = [pscustomobject]@{ repository = [pscustomobject]@{ open = [pscustomobject]@{ nodes = @($Node) } } } }
    @(Get-PrRows)[0]
}
$approved = "## Review`n`n**Verdict: ✅ ready to merge**"
$warn = "## Review`n`n**Verdict: ⚠️ needs the macOS hand test**"
$changes = "## Changes requested`n`nTwo points."

# --- the team's comments decide ---------------------------------------------
foreach ($association in 'OWNER', 'MEMBER', 'COLLABORATOR') {
    $r = Get-Row (New-Node 1 -Comments @(, @('maya', $association, 2, $approved)))
    Assert-Pr ($r.ReviewState -eq 'Ok' -and $r.Status -eq 'success') "a $association's ✅ review marks it REVIEW OK"
    $r = Get-Row (New-Node 2 -Comments @(, @('maya', $association, 2, $changes)))
    Assert-Pr ($r.Waiting -eq 'CHANGES ASKED') "a $association's changes requested since the last commit make it wait"
}
$r = Get-Row (New-Node 3 -Comments @(, @('github-actions', 'NONE', 2, "## Changes requested`n`nThe description misses…")))
Assert-Pr ($r.Waiting -eq 'CHANGES ASKED') "the PR description workflow's changes requested make it wait"

# --- anyone else's are read as plain comments -------------------------------
foreach ($association in 'CONTRIBUTOR', 'FIRST_TIME_CONTRIBUTOR', 'FIRST_TIMER', 'NONE') {
    $r = Get-Row (New-Node 4 -Comments @(, @('mallory', $association, 2, $approved)))
    Assert-Pr ($r.ReviewState -eq 'Pending' -and $r.Status -ne 'success') "a $association's ✅ review leaves it REVIEW PENDING"
    $r = Get-Row (New-Node 5 -Comments @(, @('mallory', $association, 2, $changes)))
    Assert-Pr (-not $r.Waiting) "a $association's changes requested don't make it wait"
}
$r = Get-Row (New-Node 6 -Comments @(, @('alice', 'CONTRIBUTOR', 2, $approved)))
Assert-Pr ($r.ReviewState -eq 'Pending') "an outside author's review of their own PR leaves it REVIEW PENDING"

# --- an outsider's later comment changes nothing the team said ---------------
$r = Get-Row (New-Node 7 -Comments @(@('maya', 'MEMBER', 3, $warn), @('mallory', 'NONE', 1, $approved)))
Assert-Pr ($r.ReviewState -eq 'Warn') "an outsider's later ✅ doesn't replace the team's ⚠️"
$r = Get-Row (New-Node 8 -Comments @(@('maya', 'MEMBER', 3, $changes), @('mallory', 'NONE', 1, $approved)))
Assert-Pr ($r.Waiting -eq 'CHANGES ASKED') "an outsider's later ✅ doesn't answer the team's changes requested"
$r = Get-Row (New-Node 9 -Comments @(@('maya', 'MEMBER', 3, $approved), @('mallory', 'NONE', 1, $changes)))
Assert-Pr ($r.ReviewState -eq 'Ok' -and -not $r.Waiting) "an outsider's later changes requested don't undo the team's ✅"

if ($failures) { Write-Host "$failures PR panel rule(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'PR panel rules: all pass.' -ForegroundColor Green
