<#
.SYNOPSIS
    Tests which pull requests build-release.ps1 -Pr builds on a maintainer's
    PC (Get-PrBuildRefusal, common.ps1): building a PR runs its code there, so
    only the PR of a branch of the main repository or of a team member's own
    fork is built. A table of PRs as GitHub's API describes them: no GitHub
    call, no fetch, no build.
#>
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
$ErrorActionPreference = 'Stop'

$main = 'Aurora-Viewer/Aurora-Viewer'

# Build: whether the PR may be built. Repo, Owner: its head repository and
# that repository's owner ($null: the fork was deleted). Author and
# Association: the PR's author and author_association.
$cases = @(
    # --- a branch of the main repository: only those with write access push to it
    @{ Name = 'member, branch of the repository'; Build = $true; Repo = $main; Owner = 'Aurora-Viewer'; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'repository name in other case'; Build = $true; Repo = 'aurora-viewer/aurora-viewer'; Owner = 'aurora-viewer'; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'Dependabot, branch of the repository'; Build = $true; Repo = $main; Owner = 'Aurora-Viewer'; Author = 'dependabot[bot]'; Association = 'NONE' }
    @{ Name = 'outside author, branch of the repository'; Build = $true; Repo = $main; Owner = 'Aurora-Viewer'; Author = 'someone'; Association = 'CONTRIBUTOR' }
    # --- a team member's own fork
    @{ Name = 'member, own fork'; Build = $true; Repo = 'member1/Aurora-Viewer'; Owner = 'member1'; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'owner, own fork'; Build = $true; Repo = 'owner1/Aurora-Viewer'; Owner = 'owner1'; Author = 'owner1'; Association = 'OWNER' }
    @{ Name = 'collaborator, own fork'; Build = $true; Repo = 'collab1/Aurora-Viewer'; Owner = 'collab1'; Author = 'collab1'; Association = 'COLLABORATOR' }
    @{ Name = 'member, own fork, login in other case'; Build = $true; Repo = 'Member1/Aurora-Viewer'; Owner = 'Member1'; Author = 'member1'; Association = 'MEMBER' }
    # --- an outside contributor's fork
    @{ Name = 'contributor, own fork'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'CONTRIBUTOR' }
    @{ Name = 'first-time contributor, own fork'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'FIRST_TIME_CONTRIBUTOR' }
    @{ Name = 'first-timer, own fork'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'FIRST_TIMER' }
    @{ Name = 'no association, own fork'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'NONE' }
    @{ Name = 'mannequin, own fork'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'MANNEQUIN' }
    # --- a member's PR from a fork that is not theirs: its owner pushes to it
    @{ Name = 'member, fork of an outside contributor'; Build = $false; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'member, fork of an organisation'; Build = $false; Repo = 'other-org/Aurora-Viewer'; Owner = 'other-org'; Author = 'member1'; Association = 'MEMBER' }
    # --- a repository named like the main one, elsewhere
    @{ Name = 'repository of the same name, other owner'; Build = $false; Repo = 'Aurora-Viewer-x/Aurora-Viewer'; Owner = 'Aurora-Viewer-x'; Author = 'someone'; Association = 'NONE' }
    @{ Name = 'main repository name as a prefix'; Build = $false; Repo = 'Aurora-Viewer/Aurora-Viewer-fork'; Owner = 'Aurora-Viewer'; Author = 'someone'; Association = 'NONE' }
    # --- the association is compared exactly, and a missing field refuses
    @{ Name = 'association in lower case'; Build = $false; Repo = 'member1/Aurora-Viewer'; Owner = 'member1'; Author = 'member1'; Association = 'member' }
    @{ Name = 'no association'; Build = $false; Repo = 'member1/Aurora-Viewer'; Owner = 'member1'; Author = 'member1'; Association = $null }
    @{ Name = 'no author'; Build = $false; Repo = 'member1/Aurora-Viewer'; Owner = 'member1'; Author = $null; Association = 'MEMBER' }
    @{ Name = 'no owner'; Build = $false; Repo = 'member1/Aurora-Viewer'; Owner = $null; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'fork deleted'; Build = $false; Repo = $null; Owner = $null; Author = 'member1'; Association = 'MEMBER' }
    @{ Name = 'no main repository known'; Build = $false; Main = ''; Repo = 'someone/Aurora-Viewer'; Owner = 'someone'; Author = 'someone'; Association = 'NONE' }
)

$failed = 0
foreach ($c in $cases) {
    $info = [pscustomobject]@{ sha = 'f00d'; repo = $c.Repo; owner = $c.Owner; author = $c.Author; association = $c.Association }
    $m = if ($c.ContainsKey('Main')) { $c.Main } else { $main }
    $refusal = Get-PrBuildRefusal 42 $info $m
    $built = -not $refusal
    if ($built -ne $c.Build -or ($refusal -and -not "$refusal".StartsWith('PR #42: '))) {
        Write-Host ("FAIL {0}: expected {1}, got '{2}'" -f $c.Name, $(if ($c.Build) { 'built' } else { 'refused' }), $refusal) -ForegroundColor Red
        $failed++
    }
}
# -Out replaces a folder: only one that a build made (this stops before
# anything is asked or fetched)
$own = Join-Path ([IO.Path]::GetTempPath()) "aurora-test-build-release-$PID"
New-Item -ItemType Directory -Force -Path $own | Out-Null
try {
    [IO.File]::WriteAllText((Join-Path $own 'mine.txt'), 'mine')
    $said = try { & "$PSScriptRoot\build-release.ps1" -Pr 42 -Out $own; 'built' } catch { "$($_.Exception.Message)" }
    if ($said -notlike '*is not a folder this script made*' -or -not (Test-Path -LiteralPath (Join-Path $own 'mine.txt'))) { Write-Host "FAIL -Out on a folder of the user's: got '$said'" -ForegroundColor Red; $failed++ }
} finally { Remove-Item -LiteralPath $own -Recurse -Force }
if ($failed) { Write-Host "$failed of $($cases.Count) release build PR case(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "Release build of a PR: $($cases.Count) cases as expected."

# Invoke-Checked stops the build on a command that is not installed: such a
# command sets no exit code, and the last one's (0, from the git commands
# before the build) stood for it, so the release was packaged from the
# executable of an earlier build.
$checked = @(
    @{ Name = 'a command that works'; Run = { git --version | Out-Null }; Stops = $false }
    @{ Name = 'a command that fails'; Run = { git rev-parse --verify --quiet refs/heads/aurora-no-such-branch }; Stops = $true }
    @{ Name = 'a command that is not installed'; Run = { aurora-no-such-command build }; Stops = $true }
)
foreach ($c in $checked) {
    git --version | Out-Null
    $stopped = ''
    try { Invoke-Checked 'cargo build' $c.Run } catch { $stopped = "$($_.Exception.Message)" }
    $asExpected = if ($c.Stops) { $stopped.StartsWith('Failed: cargo build (') } else { -not $stopped }
    if (-not $asExpected) {
        Write-Host ("FAIL Invoke-Checked, {0}: got '{1}'" -f $c.Name, $stopped) -ForegroundColor Red
        $failed++
    }
}
if ($failed) { Write-Host "$failed Invoke-Checked case(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "Invoke-Checked: $($checked.Count) cases as expected."
exit 0
