<#
.SYNOPSIS
    Tests the rule of the Issue reopen workflow (scripts/issue-reopen.ps1,
    HUMANS.md "Issue reopen"): each case below is an event the workflow could
    get, and must reopen the issue or leave it alone. A stand-in replaces gh:
    nothing leaves the PC.
#>
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'issue-reopen.ps1'
$eventFile = [IO.Path]::GetTempFileName()
$savedRepo = $env:GITHUB_REPOSITORY
$failed = 0

# The stand-in is a global function, found before the gh program; its state is
# global too, since the script runs in its own scope.
$global:ReopenTest = @{ Calls = (New-Object Collections.Generic.List[string]) }
function global:gh {
    $t = $global:ReopenTest
    $line = @($args | ForEach-Object { [string]$_ }) -join ' '
    $global:LASTEXITCODE = 0
    if ($line -like 'api -X PATCH repos/o/r/issues/7 -f state=open*') {
        $t.Calls.Add('reopen')
        if ($t.ReopenFails) { $global:LASTEXITCODE = 1; return }
        return 'open'
    }
    if ($line -like 'api -X POST repos/o/r/issues/7/comments *') { $t.Calls.Add('tell'); $t.Said = $line; return '{}' }
    if ($line -like 'api repos/o/r/issues/7/events*') { $t.Calls.Add('events'); return $t.Events }
    if ($line -eq 'api repos/o/r/issues/7') { $t.Calls.Add('issue'); return ($t.Now | ConvertTo-Json -Depth 5) }
    $t.Calls.Add("unexpected: $line")
    $global:LASTEXITCODE = 1
}

# An issue of the reporter (id 1), closed by the team (id 2) as not planned at
# noon. $Set replaces some of its fields.
function New-Issue($Set) {
    $row = @{ number = 7; state = 'closed'; state_reason = 'not_planned'; closed_at = '2026-12-01T12:00:00Z'
        user = @{ id = 1; login = 'reporter' }; closed_by = @{ id = 2; login = 'maintainer'; type = 'User' }; author_association = 'NONE' }
    if ($Set) { foreach ($k in $Set.Keys) { $row[$k] = $Set[$k] } }
    $row
}

# $Case: By (who comments, the reporter by default), Association, At, Then (the
# issue in the event), Now (the issue when the script reads it; Then by
# default), Events, ReopenFails.
function Test-Reopen([string]$Name, $Case, [string]$Calls, [int]$Code = 0) {
    $t = $global:ReopenTest
    $t.Calls.Clear()
    $t.Said = ''
    $t.ReopenFails = [bool]$Case.ReopenFails
    $t.Events = @('"closed","maintainer"', '"labeled",') + @($Case.Events | Where-Object { $_ })
    $then = New-Issue $Case.Then
    $t.Now = if ($Case.Now) { New-Issue $Case.Now } else { $then }
    $by = if ($Case.By) { $Case.By } else { 1 }
    $association = if ($Case.Association) { $Case.Association } else { 'NONE' }
    $at = if ($Case.At) { $Case.At } else { '2026-12-02T08:00:00Z' }
    $comment = @{ user = @{ id = $by }; author_association = $association; created_at = $at; body = 'Still there. $(throw 1) `n' }
    [IO.File]::WriteAllText($eventFile, (@{ action = 'created'; comment = $comment; issue = $then } | ConvertTo-Json -Depth 6))
    $global:LASTEXITCODE = 0
    try { & $script -EventPath $eventFile *> $null; $got = $LASTEXITCODE } catch { $got = -1 }
    $made = $t.Calls -join ' '
    if ($got -ne $Code -or $made -ne $Calls) {
        Write-Host "FAILED: $Name. Expected '$Calls' ($Code), got '$made' ($got)." -ForegroundColor Red
        $script:failed++
    }
}

$count = 0
try {
    $env:GITHUB_REPOSITORY = 'o/r'
    $yes = 'issue events reopen tell'
    foreach ($c in @(
            @('the reporter answers', @{}, $yes),
            @('a reporter with a merged pull request answers', @{ Association = 'CONTRIBUTOR' }, $yes),
            @('GitHub no longer knows who closed it', @{ Then = @{ closed_by = $null } }, $yes),
            @('a maintainer reopened it once by hand', @{ Events = '"reopened","maintainer"' }, $yes),
            @('someone else comments', @{ By = 3 }, ''),
            @('the issue was open when the comment was written', @{ Then = @{ state = 'open'; state_reason = $null }; Now = @{ closed_at = '2026-12-02T08:00:05Z' } }, ''),
            @('a maintainer was faster', @{ Now = @{ state = 'open'; state_reason = 'reopened' } }, 'issue'),
            @('closed as completed', @{ Then = @{ state_reason = 'completed' } }, 'issue'),
            @('closed as a duplicate', @{ Then = @{ state_reason = 'duplicate' } }, 'issue'),
            @('a pull request', @{ Then = @{ pull_request = @{ url = 'x' } } }, 'issue'),
            @('a reporter of the team', @{ Association = 'MEMBER' }, 'issue'),
            @('the reporter closed it', @{ Then = @{ closed_by = @{ id = 1 } } }, 'issue'),
            @('Crash triage closed it', @{ Then = @{ closed_by = @{ id = 4; type = 'Bot' } } }, 'issue'),
            @('closed again after the comment', @{ Now = @{ closed_at = '2026-12-02T08:00:05Z' } }, 'issue'),
            @('reopened by the workflow before', @{ Events = '"reopened","github-actions[bot]"' }, 'issue events'),
            @('GitHub refuses to reopen it', @{ ReopenFails = $true }, 'issue events reopen', -1)
        )) {
        $code = if ($c.Count -gt 3) { $c[3] } else { 0 }
        Test-Reopen $c[0] $c[1] $c[2] $code
        $count++
    }
    Test-Reopen 'what the reporter is told' @{} $yes
    if ($global:ReopenTest.Said -notlike '*body=Thank you*open again*') { Write-Host 'FAILED: the comment does not say the issue is open again.' -ForegroundColor Red; $failed++ }

    # report only: reads, never writes
    $global:ReopenTest.Calls.Clear()
    & $script -Issue 7 *> $null
    $made = $global:ReopenTest.Calls -join ' '
    if ($LASTEXITCODE -ne 0 -or $made -ne 'issue events') { Write-Host "FAILED: -Issue only reads, got '$made'." -ForegroundColor Red; $failed++ }
} finally {
    Remove-Item function:gh -ErrorAction SilentlyContinue
    Remove-Variable ReopenTest -Scope Global -ErrorAction SilentlyContinue
    if ($null -eq $savedRepo) { Remove-Item env:GITHUB_REPOSITORY -ErrorAction SilentlyContinue } else { $env:GITHUB_REPOSITORY = $savedRepo }
    Remove-Item -LiteralPath $eventFile -ErrorAction SilentlyContinue
    $global:LASTEXITCODE = 0
}

if ($failed) { Write-Host "Issue reopen: $failed check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host "Issue reopen: $count events reopen their issue or leave it alone as expected."
