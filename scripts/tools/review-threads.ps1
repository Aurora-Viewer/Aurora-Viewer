# Rules of the conversation with CodeRabbit (AGENTS.md section 11, HUMANS.md
# "CodeRabbit"): which review threads of a pull request are CodeRabbit's, which
# are still open, and in which one a reply may be posted. Pure functions, no
# GitHub call: scripts/review-threads.ps1 reads GitHub and applies them,
# scripts/test-review-threads.ps1 tests them.
#
# The main ruleset requires every review thread to be resolved before the
# merge. CodeRabbit opens one thread per finding; the author's agent answers in
# the thread (a fix, or the reason to leave it) and talks with it until
# CodeRabbit resolves the thread itself. The script only ever writes a reply,
# and only in an open thread that CodeRabbit started on that pull request.
#
# The ruleset does not wait for CodeRabbit's review, only for its open
# threads: scripts/merge-pr.ps1 also refuses to queue a PR until the
# CodeRabbit check of its head has passed (Get-MergeGateRefusal).

# GitHub's login of the CodeRabbit app, as GraphQL gives it (without [bot]).
$ReviewThreadsBot = 'coderabbitai'

# Where a thread sits: file:line, or the file alone once its line is gone.
function Get-ThreadPlace($Thread) {
    if ($null -eq $Thread.Line -or "$($Thread.Line)" -eq '') { return $Thread.Path }
    "$($Thread.Path):$($Thread.Line)"
}

# A GraphQL reviewThread node as an object the rules read. Id is the thread's
# first comment's number: the one the replies endpoint takes.
function ConvertTo-ReviewThread($Node) {
    $comments = @($Node.comments.nodes | ForEach-Object {
        $author = ''
        if ($_.author) { $author = [string]$_.author.login }
        [pscustomobject]@{
            Id = [long]$_.databaseId; Author = $author; At = [string]$_.createdAt
            Url = [string]$_.url; Body = [string]$_.body
        }
    })
    $starter = ''
    $id = [long]0
    if ($comments.Count -gt 0) { $starter = $comments[0].Author; $id = $comments[0].Id }
    [pscustomobject]@{
        Id = $id; Resolved = [bool]$Node.isResolved; Outdated = [bool]$Node.isOutdated
        Path = [string]$Node.path; Line = $Node.line; Starter = $starter; Comments = $comments
    }
}

# The threads CodeRabbit started, the open ones only unless -IncludeResolved.
function Select-BotThread([object[]]$Threads, [switch]$IncludeResolved) {
    @($Threads | Where-Object { $_.Starter -eq $ReviewThreadsBot -and ($IncludeResolved -or -not $_.Resolved) })
}

# A comment's text without what only GitHub draws: the HTML comments, the
# pictures, the block of instructions written for coding agents.
function Format-ThreadBody([string]$Body) {
    $text = $Body -replace '(?s)<!-- ai-agent-prompt:start -->.*?<!-- ai-agent-prompt:end -->', ''
    $text = $text -replace '(?s)<!--.*?-->', ''
    $text = $text -replace '(?s)<picture>.*?</picture>', ''
    $text = $text -replace '<img[^>]*>', ''
    $text = $text -replace "`r", ''
    $text = $text -replace '\n{3,}', "`n`n"
    $text.Trim()
}

# The finding's title: its first bold line that is not the severity line
# ("Minor · Functional Correctness"), else its first line of text.
function Get-ThreadTitle([string]$Body) {
    $lines = @((Format-ThreadBody $Body) -split '\n' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    foreach ($line in $lines) {
        if ($line -match '^\*\*([^*]+)\*\*$' -and $line -notmatch '·') { return $Matches[1].Trim() }
    }
    if ($lines.Count -eq 0) { return '' }
    $first = $lines[0] -replace '[*_`]', ''
    if ($first.Length -gt 100) { $first = $first.Substring(0, 100) + '…' }
    $first
}

# Why a reply to thread $Id may not be posted, or $null: it must be an open
# thread that CodeRabbit started on this pull request.
function Get-ReplyRefusal([object[]]$Threads, [long]$Id) {
    $thread = @($Threads | Where-Object { $_.Id -eq $Id })
    if ($thread.Count -eq 0) { return "no review thread of this PR starts with comment $Id (the ids are listed without -Reply)." }
    if ($thread[0].Starter -ne $ReviewThreadsBot) {
        $who = $thread[0].Starter
        if (-not $who) { $who = 'a deleted account' }
        return "thread $Id was started by $who, not CodeRabbit: this script only answers CodeRabbit."
    }
    if ($thread[0].Resolved) { return "thread $Id is already resolved." }
    $null
}

# A commit's checks (GraphQL statusCheckRollup contexts: CheckRun or
# StatusContext nodes) as Name and State: a check run not completed yet is
# PENDING, a completed one its conclusion; a commit status its state.
function ConvertTo-CheckContext([object[]]$Nodes) {
    @($Nodes | Where-Object { $_ } | ForEach-Object {
        if ($_.PSObject.Properties['context']) {
            [pscustomobject]@{ Name = [string]$_.context; State = [string]$_.state }
        } else {
            $state = [string]$_.conclusion
            if ([string]$_.status -ne 'COMPLETED' -or -not $state) { $state = 'PENDING' }
            [pscustomobject]@{ Name = [string]$_.name; State = $state }
        }
    })
}

# Why merge-pr.ps1 may not queue the PR yet, or $null: CodeRabbit must have
# finished its review of the head commit $Head (its check run or commit
# status named CodeRabbit passed) and left no thread open. Only SUCCESS is a
# review: CodeRabbit ends a rate-limited or failed review NEUTRAL.
function Get-MergeGateRefusal([object[]]$Contexts, [int]$OpenThreads, [string]$Head) {
    $short = $Head
    if ($short.Length -gt 9) { $short = $short.Substring(0, 9) }
    $ours = @($Contexts | Where-Object { $_.Name -eq 'CodeRabbit' })
    if ($ours.Count -eq 0) {
        return "CodeRabbit has not reported on $short yet: wait for its check (gh pr checks --watch, then look for CodeRabbit), or comment '@coderabbitai review' if it never reviewed this PR."
    }
    if (@($ours | Where-Object { $_.State -in @('PENDING', 'EXPECTED', 'QUEUED', 'IN_PROGRESS', 'WAITING', 'REQUESTED') }).Count) {
        return "CodeRabbit is still reviewing ${short}: wait for its check."
    }
    $failed = @($ours | Where-Object { $_.State -ne 'SUCCESS' })
    if ($failed.Count) {
        return "CodeRabbit's check on $short ended $($failed[0].State), not a finished review (paused, rate-limited or failed): read it on the PR; comment '@coderabbitai resume' if it paused its reviews, '@coderabbitai review' to run it again, or ask your human."
    }
    if ($OpenThreads -gt 0) {
        $s = ''
        if ($OpenThreads -ne 1) { $s = 's' }
        return "$OpenThreads CodeRabbit thread$s still open: answer them (review-threads.ps1) until CodeRabbit resolves them."
    }
    $null
}
