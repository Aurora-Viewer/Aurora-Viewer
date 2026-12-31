<#
.SYNOPSIS
    PR description check (HUMANS.md "PR description check"), run by the PR
    description workflow: a pull request whose description misses a part of
    .github/pull_request_template.md gets one comment opening with
    "## Changes requested" and the needs-description label; both go away
    once the description is complete. An outside contributor's PR still
    incomplete 3 days after that comment is closed by the daily sweep; the
    team's PRs never are.

    Then the viewer test check (HUMANS.md "Viewer test check"), in the same
    way: a pull request whose description does not say that a person tried
    it in a viewer gets the needs-viewer-test label and its own comment, and
    an outside contributor's is closed 7 days later.

.EXAMPLE
    ./scripts/check-pr-description.ps1 -BodyFile .scratch/pr.md
    Local check of a draft description before `gh pr create`: lists what it
    misses, writes nothing to GitHub (exit code 1 when incomplete).

.EXAMPLE
    ./scripts/check-pr-description.ps1 -Pr 2892
    ./scripts/check-pr-description.ps1 -Sweep
    (the workflow; GH_TOKEN with the issues and pull-requests permissions)

.EXAMPLE
    ./scripts/check-pr-description.ps1 -Pr 2892 -DryRun
    What the workflow would do with that PR: writes nothing to GitHub.
#>
param(
    [int]$Pr,
    [switch]$Sweep,
    [switch]$DryRun,
    [string]$BodyFile
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-viewer-test.ps1"   # with tools/pr-description.ps1
. "$PSScriptRoot/tools/pr-slots.ps1"         # Test-PrSlotTeamPermission

if ($BodyFile) {
    # A relative path is taken from PowerShell's location: .NET would read it
    # from the process's directory, which Set-Location does not move, and
    # check the file of another folder.
    $path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BodyFile)
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Description file not found: $path" }
    $body = [IO.File]::ReadAllText($path)
    $problems = @(Get-PrDescriptionProblems $body)
    $viewerTest = Get-PrViewerTestProblem $body
    if ($viewerTest) { $problems += "**Viewer test**: $viewerTest Complete the ``Validated by the human`` line of the template: the date, demo mode or the grid, and what was tried (``not applicable`` when the change has no effect on the viewer)." }
    if (-not $problems.Count) { Write-Host 'The description is complete.'; exit 0 }
    Write-Host 'The description misses:'
    $problems | ForEach-Object { Write-Host "- $_" }
    exit 1
}
if (-not $Pr -and -not $Sweep) { throw 'Give -Pr, -Sweep, or -BodyFile for a local check.' }

$repo = $env:GITHUB_REPOSITORY
if (-not $repo -and $DryRun) { $repo = 'Aurora-Viewer/Aurora-Viewer' }
if (-not $repo) { throw 'GITHUB_REPOSITORY is not set.' }
$templateUrl = "https://github.com/$repo/blob/main/.github/pull_request_template.md"
$bot = 'github-actions[bot]'
# the labels the workflow creates when they are missing (setup-labels.ps1
# holds the same texts; GitHub refuses one over 100 characters)
$PrCheckLabels = @{
    $PrDescriptionLabel = 'PR description incomplete: not reviewed until it follows the template'
    $PrViewerTestLabel  = 'Not tried in a viewer by its author yet: not reviewed until the description says so'
}
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args -join ' ') failed." }
    $output
}
# Deletes a comment or a label. Already gone (HTTP 404) is as good: another
# run of the workflow, or a maintainer, was faster.
function Remove-FromPr([string]$Path) {
    # gh writes its error to stderr: read it without stopping on it
    $ErrorActionPreference = 'Continue'
    $out = @(& gh api -X DELETE $Path 2>&1 | ForEach-Object { "$_" }) -join ' '
    if ($LASTEXITCODE -ne 0 -and $out -notmatch 'HTTP 404') { throw "gh api -X DELETE $Path failed: $out" }
}
# A body goes to the API through a file: never through a command line.
function Send-Body([string]$Method, [string]$Path, [string]$Body) {
    if ($DryRun) { Write-Host "  would $Method $Path"; Write-Host ($Body -replace '(?m)^', '  | '); return }
    $file = [IO.Path]::GetTempFileName()
    try {
        [IO.File]::WriteAllText($file, $Body)
        Invoke-Gh api -X $Method $Path -F "body=@$file" | Out-Null
    } finally {
        Remove-Item $file -ErrorAction SilentlyContinue
    }
}
# The requests of the two checks still on a PR (a closing comment is not one).
function Get-CheckComments([int]$Number) {
    # one JSON object per line (@json), whatever the pages; no quote in the
    # filter (PowerShell 5.1 drops the inner quotes of a native argument)
    $lines = @(Invoke-Gh api "repos/$repo/issues/$Number/comments" --paginate --jq '.[] | {id, created_at, body, login: .user.login} | @json')
    $lines | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json } |
        Where-Object { $_.login -eq $bot -and $_.body.TrimStart().StartsWith('## Changes requested') -and
            ($_.body.Contains($PrDescriptionMarker) -or $_.body.Contains($PrViewerTestMarker)) }
}
function Remove-Comment($Comment) {
    if ($DryRun) { Write-Host "  would delete the comment $($Comment.id)"; return }
    Remove-FromPr "repos/$repo/issues/comments/$($Comment.id)"
}
function Close-Pr([int]$Number) {
    if ($DryRun) { Write-Host "  would close #$Number"; return }
    Invoke-Gh api -X PATCH "repos/$repo/pulls/$Number" -f 'state=closed' | Out-Null
}
function Set-Label([int]$Number, [bool]$On, $Labels, [string]$Label) {
    $has = [bool]@($Labels | Where-Object { $_.name -eq $Label }).Count
    if ($On -eq $has) { return }
    if ($DryRun) { Write-Host "  would $(if ($On) { 'add' } else { 'remove' }) the $Label label"; return }
    if ($On) {
        & gh api "repos/$repo/labels/$Label" --silent 2>$null
        if ($LASTEXITCODE -ne 0) {
            $about = $PrCheckLabels[$Label]
            Invoke-Gh api "repos/$repo/labels" -f "name=$Label" -f 'color=94A3B8' -f "description=$about" | Out-Null
        }
        Invoke-Gh api -X POST "repos/$repo/issues/$Number/labels" -f "labels[]=$Label" | Out-Null
    } else {
        Remove-FromPr "repos/$repo/issues/$Number/labels/$Label"
    }
}
# The team is never given a date nor closed. The workflow's token does not see
# a private organisation membership, so the author's access to the repository
# is asked too, as the review slots do (Test-PrSlotTeamPermission).
function Test-TeamAuthor([string]$Login, [string]$Association) {
    if (Test-PrTeamAuthor $Association) { return $true }
    # gh writes its error to stderr: read it without stopping on it
    $ErrorActionPreference = 'Continue'
    $out = @(& gh api "repos/$repo/collaborators/$Login/permission" --jq .permission 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE -eq 0) { return (Test-PrSlotTeamPermission ($out | Select-Object -Last 1)) }
    if (($out -join ' ') -match 'HTTP 404') { return $false }
    throw "Could not read the repository permission of ${Login}: $($out -join ' ')"
}

# The date a check's comment gives an outside contributor: $Days after it was
# posted (from now for one about to be).
function Get-Deadline($Comment, [int]$Days) {
    $asked = [datetime]::UtcNow
    if ($Comment) { $asked = ConvertTo-PrUtc $Comment.created_at }
    $asked.AddDays($Days)
}
# Posts the comment, or updates it when its text changed.
function Set-CheckComment([int]$Number, $Comment, [string]$Body) {
    if (-not $Comment) {
        Send-Body POST "repos/$repo/issues/$Number/comments" $Body
    } elseif ($Comment.body -ne $Body) {
        Send-Body PATCH "repos/$repo/issues/comments/$($Comment.id)" $Body
    }
}

# The description check of one open PR. Returns 'complete', 'incomplete' or
# 'closed'.
function Update-Description($Data, $Comment, [bool]$MayClose) {
    $number = [int]$Data.number
    $problems = @(Get-PrDescriptionProblems ([string]$Data.body) (Test-PrTestStepsDue $Data.created_at))
    if (-not $problems.Count) {
        if ($Comment) { Remove-Comment $Comment }
        Set-Label $number $false $Data.labels $PrDescriptionLabel
        Write-Host "#${number}: the description is complete."
        return 'complete'
    }
    $team = Test-TeamAuthor $Data.user.login $Data.author_association
    $deadline = Get-Deadline $Comment $PrDescriptionGraceDays
    $deadlineText = $null
    if (-not $team) { $deadlineText = $deadline.ToString('yyyy-MM-dd') }
    Set-CheckComment $number $Comment (Format-PrDescriptionComment $problems $templateUrl $deadlineText $Data.user.login)
    Set-Label $number $true $Data.labels $PrDescriptionLabel
    Write-Host "#${number} ($($Data.user.login), $($Data.author_association)): the description misses $($problems.Count) part(s)."
    $problems | ForEach-Object { Write-Host "  - $_" }
    if ($MayClose -and -not $team -and $Comment -and [datetime]::UtcNow -gt $deadline) {
        Send-Body POST "repos/$repo/issues/$number/comments" (Format-PrDescriptionClose $templateUrl $Data.user.login)
        Close-Pr $number
        Write-Host "#${number}: closed, its description still incomplete."
        return 'closed'
    }
    'incomplete'
}

# The viewer test check of one open PR (scripts/tools/pr-viewer-test.ps1).
# A draft or a PR on hold is not asked, and a comment it already had goes:
# its date starts again once the PR is ready. An incomplete description is
# asked for first; a viewer test already asked for keeps its date, whatever
# happens to the description afterwards.
function Update-ViewerTest($Data, $Comments, [bool]$Described, [bool]$MayClose) {
    $number = [int]$Data.number
    # two runs at once (an event and the sweep) can each have posted a
    # request: the oldest one stays, with its date
    $Comment = $Comments | Select-Object -First 1
    $Comments | Select-Object -Skip 1 | ForEach-Object { Remove-Comment $_ }
    $paused = $Data.draft -or [bool]@($Data.labels | Where-Object { $_.name -eq 'on-hold' }).Count
    $problem = $null
    if (-not $paused -and (Test-PrViewerTestDue $Data.created_at)) { $problem = Get-PrViewerTestProblem ([string]$Data.body) }
    if (-not $problem) {
        if ($Comment) { Remove-Comment $Comment }
        Set-Label $number $false $Data.labels $PrViewerTestLabel
        Write-Host "#${number}: no viewer test to ask for."
        return
    }
    if (-not $Described -and -not $Comment) { Write-Host "#${number}: asked for its viewer test once the description is complete."; return }
    $team = Test-TeamAuthor $Data.user.login $Data.author_association
    $deadline = Get-Deadline $Comment $PrViewerTestGraceDays
    $deadlineText = $null
    if (-not $team) { $deadlineText = $deadline.ToString('yyyy-MM-dd') }
    Set-CheckComment $number $Comment (Format-PrViewerTestComment $problem $templateUrl $deadlineText $Data.user.login)
    Set-Label $number $true $Data.labels $PrViewerTestLabel
    Write-Host "#${number} ($($Data.user.login), $($Data.author_association)): $problem"
    if ($MayClose -and -not $team -and $Comment -and [datetime]::UtcNow -gt $deadline) {
        # completed, or made a draft, since it was read above: left alone
        $now = Invoke-Gh api "repos/$repo/pulls/$number" | Out-String | ConvertFrom-Json
        if ($now.state -ne 'open' -or $now.draft -or [string]$now.body -cne [string]$Data.body) {
            Write-Host "#${number}: changed in the meantime, not closed."
            return
        }
        # The old request goes first: a PR reopened without its test then gets
        # a new one and a new date, instead of being closed again at the next
        # sweep, and so does one that a failure below leaves open.
        Remove-Comment $Comment
        Send-Body POST "repos/$repo/issues/$number/comments" (Format-PrViewerTestClose $templateUrl $Data.user.login)
        Close-Pr $number
        Write-Host "#${number}: closed, still without its viewer test."
    }
}

function Update-Pr([int]$Number, [bool]$MayClose) {
    $data = Invoke-Gh api "repos/$repo/pulls/$Number" | Out-String | ConvertFrom-Json
    if ($data.state -ne 'open') { Write-Host "#${Number}: $($data.state), nothing to do."; return }
    if ($data.user.type -eq 'Bot') { Write-Host "#${Number}: opened by $($data.user.login), not checked."; return }
    $comments = @(Get-CheckComments $Number)
    $viewerComments = @($comments | Where-Object { $_.body.Contains($PrViewerTestMarker) })
    $described = 'complete'
    if ($data.draft) {
        Write-Host "#${Number}: draft, its description is checked once it is ready for review."
    } else {
        $comment = $comments | Where-Object { $_.body.Contains($PrDescriptionMarker) } | Select-Object -First 1
        $described = Update-Description $data $comment $MayClose
    }
    if ($described -ne 'closed') { Update-ViewerTest $data $viewerComments ($described -eq 'complete') $MayClose }
}

if ($Pr) { Update-Pr $Pr $false; exit 0 }

# The sweep: the open PRs that carry one of the two labels (one per line).
$numbers = @(foreach ($label in $PrDescriptionLabel, $PrViewerTestLabel) {
    $with = @(Invoke-Gh api "repos/$repo/issues?state=open&labels=$label&per_page=100" --paginate --jq '.[] | select(.pull_request) | .number')
    Write-Host "$($with.Count) open pull request(s) with $label."
    $with
}) | Sort-Object -Unique
$failed = 0
foreach ($n in ($numbers | Where-Object { $_ })) {
    # one PR that fails (deleted meanwhile, API hiccup) does not stop the others
    try { Update-Pr ([int]$n) $true } catch { $failed++; Write-Warning "#${n}: $($_.Exception.Message)" }
}
if ($failed) { exit 1 }
exit 0   # not the exit code of a deletion that found nothing
