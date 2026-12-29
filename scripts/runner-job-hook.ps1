<#
.SYNOPSIS
    Job hook of the team's self-hosted Windows runner (HUMANS.md, "Self-hosted
    runners"). The runner starts it before each job, through the
    ACTIONS_RUNNER_HOOK_JOB_STARTED line of its .env file, and the job fails
    before its first step when it exits with an error.

    It lets through the jobs of this repository's merge queue and of pushes
    to its main branch, and refuses every other one. The workflows only send
    those two to the runner (windows-runner in ci.yml), but a pull request
    runs the workflow files of its own branch: one that named the runner's
    label in its own copy would otherwise reach it. What the queue and main
    run has been reviewed, and a change to .github/ approved by a code owner.

    The runner reads a copy kept outside its own folder, never the one of a
    checkout, which a job could change. A variable that is missing refuses
    the job. The runner dot-sources the script (-command ". 'file'"), so it
    has no mode of its own: scripts/test-runner-job-hook.ps1 runs it the same
    way.
#>
# GitHub's names are unique whatever their case; event names and refs are
# compared exactly (a branch MAIN is not main)
$hookRepository = 'Aurora-Viewer/Aurora-Viewer'
$hookEvent = [string]$env:GITHUB_EVENT_NAME
$hookRef = [string]$env:GITHUB_REF
$hookRefusal = $null
if ([string]$env:GITHUB_REPOSITORY -ne $hookRepository) {
    $hookRefusal = "the repository is '$env:GITHUB_REPOSITORY', not $hookRepository"
} elseif ($hookEvent -ceq 'merge_group') {
    if (-not $hookRef.StartsWith('refs/heads/gh-readonly-queue/main/', [StringComparison]::Ordinal)) {
        $hookRefusal = "the merge queue ref '$hookRef' is not main's"
    }
} elseif ($hookEvent -ceq 'push') {
    if ($hookRef -cne 'refs/heads/main') {
        $hookRefusal = "the push is to '$hookRef', not to main"
    }
} else {
    $hookRefusal = "the event '$hookEvent' is neither the merge queue nor a push to main"
}
if ($hookRefusal) {
    Write-Output "::error::Job refused by the runner's job hook: $hookRefusal (workflow $env:GITHUB_WORKFLOW_REF)."
    exit 1
}
Write-Output "Job let through by the runner's job hook: $hookEvent on $hookRef."
exit 0
