<#
.SYNOPSIS
    Tests the job hook of the self-hosted Windows runner
    (scripts/runner-job-hook.ps1, HUMANS.md "Self-hosted runners"). Each case
    of the table runs the hook as the runner does, in a new PowerShell that
    dot-sources it through -Command, with the job's variables set, and checks
    that it lets the job through or refuses it. Nothing leaves the PC.

    -Hook: the copy to test, for a runner's owner checking the one their
    runner reads (the repository's by default).
#>
param([string]$Hook = (Join-Path $PSScriptRoot 'runner-job-hook.ps1'))
$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Hook)) { throw "No hook at $Hook" }
$shell = (Get-Process -Id $PID).Path
$command = ". '{0}'" -f $Hook.Replace("'", "''")
$repo = 'Aurora-Viewer/Aurora-Viewer'
$queue = 'refs/heads/gh-readonly-queue/main/pr-5664-0123456789abcdef0123456789abcdef01234567'

# Run: whether the job may run. Repo: the repository's unless given ($null:
# the variable is missing). Event and Ref: $null when missing.
$cases = @(
    # --- what the workflows send to the runner
    @{ Name = 'merge queue entry'; Run = $true; Event = 'merge_group'; Ref = $queue }
    @{ Name = 'push to main'; Run = $true; Event = 'push'; Ref = 'refs/heads/main' }
    # --- a pull request runs its own workflow files
    @{ Name = 'pull request'; Run = $false; Event = 'pull_request'; Ref = 'refs/pull/5664/merge' }
    @{ Name = 'pull request on main''s ref'; Run = $false; Event = 'pull_request'; Ref = 'refs/heads/main' }
    @{ Name = 'pull_request_target'; Run = $false; Event = 'pull_request_target'; Ref = 'refs/heads/main' }
    @{ Name = 'pull request review'; Run = $false; Event = 'pull_request_review'; Ref = 'refs/pull/5664/merge' }
    # --- other events, never sent to the runner
    @{ Name = 'issue comment'; Run = $false; Event = 'issue_comment'; Ref = 'refs/heads/main' }
    @{ Name = 'workflow_run'; Run = $false; Event = 'workflow_run'; Ref = 'refs/heads/main' }
    @{ Name = 'manual run'; Run = $false; Event = 'workflow_dispatch'; Ref = 'refs/heads/main' }
    @{ Name = 'schedule'; Run = $false; Event = 'schedule'; Ref = 'refs/heads/main' }
    # --- a push or a queue of something else than main
    @{ Name = 'push to a branch'; Run = $false; Event = 'push'; Ref = 'refs/heads/chore/runner-job-hook' }
    @{ Name = 'push of a tag'; Run = $false; Event = 'push'; Ref = 'refs/tags/v1.0.0' }
    @{ Name = 'push to a branch named like main'; Run = $false; Event = 'push'; Ref = 'refs/heads/main-next' }
    @{ Name = 'queue of another branch'; Run = $false; Event = 'merge_group'; Ref = 'refs/heads/gh-readonly-queue/release/pr-1-0123' }
    @{ Name = 'queue of a branch named like main'; Run = $false; Event = 'merge_group'; Ref = 'refs/heads/gh-readonly-queue/mainx/pr-1-0123' }
    @{ Name = 'queue ref in capitals'; Run = $false; Event = 'merge_group'; Ref = $queue.ToUpperInvariant() }
    @{ Name = 'event in capitals'; Run = $false; Event = 'MERGE_GROUP'; Ref = $queue }
    # --- another repository
    @{ Name = 'fork, push to its main'; Run = $false; Repo = 'someone/Aurora-Viewer'; Event = 'push'; Ref = 'refs/heads/main' }
    @{ Name = 'fork, its merge queue'; Run = $false; Repo = 'someone/Aurora-Viewer'; Event = 'merge_group'; Ref = $queue }
    # GitHub's names are unique whatever their case
    @{ Name = 'repository in other case'; Run = $true; Repo = 'aurora-viewer/aurora-viewer'; Event = 'push'; Ref = 'refs/heads/main' }
    # --- a variable missing: refused
    @{ Name = 'no repository'; Run = $false; Repo = $null; Event = 'merge_group'; Ref = $queue }
    @{ Name = 'no event'; Run = $false; Event = $null; Ref = $queue }
    @{ Name = 'no ref'; Run = $false; Event = 'merge_group'; Ref = $null }
)

$names = 'GITHUB_REPOSITORY', 'GITHUB_EVENT_NAME', 'GITHUB_REF', 'GITHUB_WORKFLOW_REF'
$saved = @{}
foreach ($n in $names) { $saved[$n] = [Environment]::GetEnvironmentVariable($n, 'Process') }
$failed = 0
try {
    foreach ($c in $cases) {
        $r = if ($c.ContainsKey('Repo')) { $c.Repo } else { $repo }
        [Environment]::SetEnvironmentVariable('GITHUB_REPOSITORY', $r, 'Process')
        [Environment]::SetEnvironmentVariable('GITHUB_EVENT_NAME', $c.Event, 'Process')
        [Environment]::SetEnvironmentVariable('GITHUB_REF', $c.Ref, 'Process')
        [Environment]::SetEnvironmentVariable('GITHUB_WORKFLOW_REF', "$repo/.github/workflows/ci.yml@$($c.Ref)", 'Process')
        # what the hook writes on its error stream goes into the output, not
        # into an exception of Windows PowerShell's under 'Stop'
        $out = & { $ErrorActionPreference = 'Continue'; & $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command $command 2>&1 } | Out-String
        $code = $LASTEXITCODE
        $ran = $code -eq 0
        # the exit code decides, and the line must say the same: a hook that
        # stopped on an error before its verdict is not a refusal
        $line = if ($ran) { "Job let through by the runner's job hook" } else { "::error::Job refused by the runner's job hook" }
        if ($ran -ne $c.Run -or -not $out.Contains($line) -or ($code -ne 0 -and $code -ne 1)) {
            Write-Host ("FAIL {0}: expected {1}, exit code {2}`n{3}" -f $c.Name, $(if ($c.Run) { 'let through' } else { 'refused' }), $code, $out.Trim()) -ForegroundColor Red
            $failed++
        }
    }
} finally {
    foreach ($n in $names) { [Environment]::SetEnvironmentVariable($n, $saved[$n], 'Process') }
}
if ($failed) { Write-Host "$failed of $($cases.Count) runner job hook case(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "Runner job hook: $($cases.Count) cases as expected."
# the last case's refusal left its exit code behind, which check.ps1 reads
exit 0
