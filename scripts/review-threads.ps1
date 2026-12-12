<#
.SYNOPSIS
    CodeRabbit's review threads on a pull request (AGENTS.md section 11,
    HUMANS.md "CodeRabbit"): lists the open ones, shows one, and posts a reply
    in one. The main ruleset requires every review thread to be resolved
    before the merge; CodeRabbit resolves its own once the conversation
    settles it. The rules are in scripts/tools/review-threads.ps1; this
    script reads GitHub and only writes with -Reply, a reply in an open
    thread that CodeRabbit started on that pull request.

.EXAMPLE
    ./scripts/review-threads.ps1 -Pr 6379
    The open CodeRabbit threads of #6379: id, file and line, the finding, the
    replies so far. "None open" once CodeRabbit has resolved them all.

.EXAMPLE
    ./scripts/review-threads.ps1 -Pr 6379 -Show 4900227363
    The whole conversation of one thread, as text.

.EXAMPLE
    ./scripts/review-threads.ps1 -Pr 6379 -Reply 4900227363 -BodyFile .scratch/reply.md
    Posts the file's text as a reply in that thread; CodeRabbit answers in it.

.EXAMPLE
    ./scripts/review-threads.ps1 -Pr 6379 -All -Json
    Every CodeRabbit thread, resolved ones included, for an agent.
#>
param(
    [Parameter(Mandatory = $true)][int]$Pr,
    [long]$Show,
    [long]$Reply,
    [string]$BodyFile,
    [switch]$All,
    [switch]$Json
)
. "$PSScriptRoot/common.ps1"
. "$PSScriptRoot/tools/review-threads.ps1"
$ErrorActionPreference = 'Stop'
# gh writes UTF-8; the console decodes it with its OEM code page by default
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

if ($Reply -and -not $BodyFile) { throw 'Give the reply''s text with -BodyFile.' }
if ($BodyFile -and -not $Reply) { throw 'Give the thread to answer with -Reply.' }
if ($Reply -and $Show) { throw 'Give -Show or -Reply, not both.' }
$repo = Get-MainRepo $PSScriptRoot
if (-not $repo) { throw 'No remote names the main repository on GitHub.' }
$owner, $name = $repo -split '/', 2
function Invoke-Gh {
    $output = & gh @args
    if ($LASTEXITCODE -ne 0) { throw "gh $($args[0..1] -join ' ') failed." }
    $output
}

# No double quote in the query: PowerShell 5.1 drops the inner quotes of a
# native argument. The values go in as variables.
$query = @'
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 100) {
        pageInfo { hasNextPage }
        nodes {
          isResolved isOutdated path line
          comments(first: 100) { nodes { databaseId author { login } createdAt url body } }
        }
      }
    }
  }
}
'@
$data = (Invoke-Gh api graphql -f "query=$query" -f "owner=$owner" -f "name=$name" -F "number=$Pr") -join "`n" | ConvertFrom-Json
$pull = $data.data.repository.pullRequest
if (-not $pull) { throw "No pull request #$Pr in $repo." }
if ($pull.reviewThreads.pageInfo.hasNextPage) { Write-Warning "#$Pr has more than 100 review threads: only the first 100 are read." }
$threads = @($pull.reviewThreads.nodes | ForEach-Object { ConvertTo-ReviewThread $_ })

if ($Reply) {
    $refusal = Get-ReplyRefusal $threads $Reply
    if ($refusal) { throw "Not posted: $refusal" }
    if (-not (Test-Path -LiteralPath $BodyFile)) { throw "No file $BodyFile." }
    if (-not ([IO.File]::ReadAllText((Resolve-Path -LiteralPath $BodyFile).Path)).Trim()) { throw "$BodyFile is empty." }
    $url = Invoke-Gh api -X POST "repos/$owner/$name/pulls/$Pr/comments/$Reply/replies" -F "body=@$BodyFile" --jq .html_url
    Write-Host "Replied: $url"
    Write-Host 'CodeRabbit answers in the thread within a few minutes: list the threads again to read it.'
    return
}

if ($Show) {
    $thread = @($threads | Where-Object { $_.Id -eq $Show })
    if ($thread.Count -eq 0) { throw "No review thread of #$Pr starts with comment $Show." }
    $t = $thread[0]
    $state = 'open'
    if ($t.Resolved) { $state = 'resolved' }
    if ($t.Outdated) { $state += ', outdated' }
    if ($Json) { $t | ConvertTo-Json -Depth 5; return }
    Write-Host "$(Get-ThreadPlace $t) ($state) $($t.Comments[0].Url)"
    foreach ($c in $t.Comments) {
        Write-Host ''
        Write-Host "--- $($c.Author), $($c.At)" -ForegroundColor Cyan
        Write-Host (Format-ThreadBody $c.Body)
    }
    return
}

$selected = Select-BotThread $threads -IncludeResolved:$All
if ($Json) {
    @($selected | ForEach-Object {
        [pscustomobject]@{
            id = $_.Id; resolved = $_.Resolved; outdated = $_.Outdated; path = $_.Path; line = $_.Line
            title = Get-ThreadTitle $_.Comments[0].Body; replies = $_.Comments.Count - 1
            last_author = $_.Comments[-1].Author; url = $_.Comments[0].Url
        }
    }) | ConvertTo-Json -Depth 3
    return
}
$open = @(Select-BotThread $threads).Count
if ($selected.Count -eq 0) { Write-Host "#${Pr}: no CodeRabbit thread open."; return }
foreach ($t in $selected) {
    $flags = @()
    if ($t.Resolved) { $flags += 'resolved' }
    if ($t.Outdated) { $flags += 'outdated' }
    $note = ''
    if ($flags.Count) { $note = " [$($flags -join ', ')]" }
    $replies = $t.Comments.Count - 1
    Write-Host "$($t.Id)  $(Get-ThreadPlace $t)$note" -ForegroundColor Cyan
    Write-Host "    $(Get-ThreadTitle $t.Comments[0].Body)"
    if ($replies -gt 0) { Write-Host "    $replies repl$(if ($replies -eq 1) { 'y' } else { 'ies' }), last by $($t.Comments[-1].Author) at $($t.Comments[-1].At)" }
}
Write-Host ''
Write-Host "#${Pr}: $open CodeRabbit thread$(if ($open -ne 1) { 's' }) open."
