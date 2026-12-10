<#
.SYNOPSIS
    Bugfix freeze (HUMANS.md "Bugfix freeze"), run by the PR description
    workflow while the repository variable BUGFIX_FREEZE is not 'off': a
    pull request that is not a bugfix gets the on-hold label and one comment
    saying why. A bugfix is a PR whose title starts with fix, perf or revert,
    unless it links a Feature or Epic issue and no Bug issue. A PR that
    already has a freeze comment is left alone: a maintainer who removed the
    label has decided. Bots' PRs (Dependabot) are not checked.

.EXAMPLE
    ./scripts/pr-freeze.ps1 -Pr 6130 -DryRun
    Says what the workflow would do with a PR, and changes nothing.

.EXAMPLE
    ./scripts/pr-freeze.ps1 -Pr 6130
    (the workflow; GH_TOKEN with the issues and pull-requests permissions)
#>
param(
    [Parameter(Mandatory = $true)][int]$Pr,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/pr-freeze.ps1"

$repo = $env:GITHUB_REPOSITORY
if (-not $repo) { $repo = 'Aurora-Viewer/Aurora-Viewer' }
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args -join ' ') failed." }
    $output
}
# A body goes to the API through a file: never through a command line.
function Send-Body([string]$Path, [string]$Body) {
    $file = [IO.Path]::GetTempFileName()
    try {
        [IO.File]::WriteAllText($file, $Body)
        Invoke-Gh api -X POST $Path -F "body=@$file" | Out-Null
    } finally {
        Remove-Item $file -ErrorAction SilentlyContinue
    }
}

$data = Invoke-Gh api "repos/$repo/pulls/$Pr" | Out-String | ConvertFrom-Json
if ($data.state -ne 'open') { Write-Host "#${Pr}: $($data.state), nothing to do."; exit 0 }
if ($data.user.type -eq 'Bot') { Write-Host "#${Pr}: opened by $($data.user.login), not checked."; exit 0 }
if (@($data.labels | Where-Object { $_.name -eq $PrFreezeLabel }).Count) { Write-Host "#${Pr}: already $PrFreezeLabel."; exit 0 }

# one JSON object per line (@json), whatever the pages; no quote in the
# filter (PowerShell 5.1 drops the inner quotes of a native argument)
$comments = @(Invoke-Gh api "repos/$repo/issues/$Pr/comments" --paginate --jq '.[] | {body, login: .user.login, association: .author_association} | @json')
$held = $comments | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { Test-PrFreezeComment $_.body $_.login $_.association } | Select-Object -First 1
if ($held) { Write-Host "#${Pr}: had a freeze comment, its label was removed by hand: left as it is."; exit 0 }

$types = @(foreach ($n in @(Get-PrFreezeIssueNumbers ([string]$data.body) $repo)) {
    # an issue deleted, moved or out of reach counts as one with no type
    try {
        $issue = Invoke-Gh api "repos/$repo/issues/$n" | Out-String | ConvertFrom-Json
        if (-not $issue.pull_request -and $issue.type) { [string]$issue.type.name } else { '' }
    } catch { Write-Warning "#${n}: $($_.Exception.Message)"; '' }
})
$verdict = Get-PrFreezeVerdict ([string]$data.title) $types
if (-not $verdict.Hold) { Write-Host "#${Pr}: bugfix ($($verdict.Reason))."; exit 0 }
if ($DryRun) { Write-Host "#${Pr}: would be put $PrFreezeLabel ($($verdict.Reason))."; exit 0 }

Invoke-Gh api -X POST "repos/$repo/issues/$Pr/labels" -f "labels[]=$PrFreezeLabel" | Out-Null
Send-Body "repos/$repo/issues/$Pr/comments" (Format-PrFreezeComment $data.user.login)
Write-Host "#${Pr} ($($data.user.login)): put $PrFreezeLabel ($($verdict.Reason))."
