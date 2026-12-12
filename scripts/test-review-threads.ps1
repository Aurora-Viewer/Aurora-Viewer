# CodeRabbit thread fixtures (scripts/tools/review-threads.ps1): review
# threads as GitHub's GraphQL gives them, and what the rules make of them. No
# GitHub call; check.ps1 and the CI run it.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/review-threads.ps1"
$failures = 0
function Assert-Thread([bool]$Condition, [string]$Message) {
    if (-not $Condition) { Write-Host "FAIL: $Message" -ForegroundColor Red; $script:failures++ }
}

# A GraphQL reviewThread node. -Comments: @(databaseId, login[, body]) per
# comment, the first one starting the thread.
function New-Node([object[]]$Comments, [bool]$Resolved = $false, [bool]$Outdated = $false) {
    [pscustomobject]@{
        isResolved = $Resolved; isOutdated = $Outdated; path = 'crates/aurora-render/src/edr.rs'; line = 517
        comments = [pscustomobject]@{ nodes = @($Comments | ForEach-Object {
            [pscustomobject]@{
                databaseId = $_[0]; author = [pscustomobject]@{ login = $_[1] }; createdAt = '2026-12-12T18:00:00Z'
                url = "https://example.invalid/pull/1#discussion_r$($_[0])"
                body = $(if ($_.Count -gt 2) { $_[2] } else { 'A comment.' })
            }
        }) }
    }
}

$finding = @'
<!-- coderabbit-ai-generated:v1 -->

**<picture><img src="https://example.invalid/amber-16.svg" alt=""></picture> Minor** · **Functional Correctness** · **Quick win**

**Limit downward smoothing to the current headroom.**

If current headroom drops from 4 to 1, the shader gets an obsolete range.



Clamp the filtered value to `target`.

<!-- ai-agent-prompt:start -->
<details><summary>Prompt for AI agents</summary>Run this and that.</details>
<!-- ai-agent-prompt:end -->
'@

$bot = ConvertTo-ReviewThread (New-Node -Comments @(, @(11, 'coderabbitai', $finding)))
$answered = ConvertTo-ReviewThread (New-Node -Comments @(@(12, 'coderabbitai'), @(13, 'bob'), @(14, 'coderabbitai')))
$resolved = ConvertTo-ReviewThread (New-Node -Comments @(, @(15, 'coderabbitai')) -Resolved $true)
$person = ConvertTo-ReviewThread (New-Node -Comments @(@(16, 'alice'), @(17, 'coderabbitai')))
$ghost = ConvertTo-ReviewThread ([pscustomobject]@{ isResolved = $false; isOutdated = $true; path = 'a.rs'; line = $null
    comments = [pscustomobject]@{ nodes = @([pscustomobject]@{ databaseId = 18; author = $null; createdAt = ''; url = ''; body = 'Gone.' }) } })
$all = @($bot, $answered, $resolved, $person, $ghost)

# --- what a thread is ---------------------------------------------------------
Assert-Thread ($bot.Id -eq 11 -and $bot.Starter -eq 'coderabbitai' -and -not $bot.Resolved) 'a thread is named by its first comment and its starter'
Assert-Thread ($answered.Comments.Count -eq 3 -and $answered.Comments[-1].Author -eq 'coderabbitai') 'the replies follow in order'
Assert-Thread ($ghost.Starter -eq '' -and $ghost.Outdated) 'a deleted account starts a thread of no one'

Assert-Thread ((Get-ThreadPlace $bot) -eq 'crates/aurora-render/src/edr.rs:517') 'a thread sits at file:line'
Assert-Thread ((Get-ThreadPlace $ghost) -eq 'a.rs') 'a thread whose line is gone sits at its file'

# --- which threads are CodeRabbit's open ones ----------------------------------
$open = @(Select-BotThread $all)
Assert-Thread ($open.Count -eq 2 -and ($open.Id -join ',') -eq '11,12') 'open CodeRabbit threads only: not resolved, not started by a person'
$every = @(Select-BotThread $all -IncludeResolved)
Assert-Thread ($every.Count -eq 3 -and $every.Id -contains 15) '-IncludeResolved adds the resolved ones, still CodeRabbit''s only'
Assert-Thread (@(Select-BotThread @()).Count -eq 0) 'no thread, nothing open'

# --- what is shown --------------------------------------------------------------
$text = Format-ThreadBody $finding
Assert-Thread ($text -notmatch '<!--|<picture>|Prompt for AI agents|Run this') 'HTML comments, pictures and the agents'' prompt are dropped'
Assert-Thread ($text -match 'obsolete range' -and $text -match 'Clamp the filtered value') 'the finding''s text stays'
Assert-Thread ($text -notmatch "\n\n\n") 'no run of blank lines'
Assert-Thread ((Get-ThreadTitle $finding) -eq 'Limit downward smoothing to the current headroom.') 'the title is the bold line after the severity line'
Assert-Thread ((Get-ThreadTitle 'Just a plain remark about `x`.') -eq 'Just a plain remark about x.') 'with no bold line, the first line of text'
Assert-Thread ((Get-ThreadTitle ('word ' * 40)).Length -le 101) 'a long first line is cut'
Assert-Thread ((Get-ThreadTitle '') -eq '') 'an empty body has no title'

# --- where a reply may go --------------------------------------------------------
Assert-Thread ($null -eq (Get-ReplyRefusal $all 11)) 'an open CodeRabbit thread takes a reply'
Assert-Thread ($null -eq (Get-ReplyRefusal $all 12)) 'a thread already answered still takes a reply'
$r = Get-ReplyRefusal $all 15
Assert-Thread ($r -and $r -match 'resolved') 'a resolved thread is refused'
$r = Get-ReplyRefusal $all 16
Assert-Thread ($r -and $r -match 'alice') 'a thread a person started is refused, naming them'
$r = Get-ReplyRefusal $all 13
Assert-Thread ($r -and $r -match 'no review thread') 'a reply''s own id is not a thread'
$r = Get-ReplyRefusal $all 99
Assert-Thread ($r -and $r -match 'no review thread') 'an unknown id is refused'
$r = Get-ReplyRefusal $all 18
Assert-Thread ($r -and $r -notmatch 'resolved') 'a thread of a deleted account is refused'

# --- the merge gate ----------------------------------------------------------------
$head = '21d94a529abcdef0123456789'
function Run([string]$Name, [string]$Status, [string]$Conclusion) { [pscustomobject]@{ name = $Name; status = $Status; conclusion = $Conclusion } }
function Status([string]$Context, [string]$State) { [pscustomobject]@{ context = $Context; state = $State } }
$ci = Run 'check' 'COMPLETED' 'SUCCESS'
$c = ConvertTo-CheckContext @((Run 'CodeRabbit' 'IN_PROGRESS' $null), (Status 'CodeRabbit' 'SUCCESS'), $null)
Assert-Thread ($c.Count -eq 2 -and $c[0].State -eq 'PENDING' -and $c[1].State -eq 'SUCCESS') 'a check run not completed is pending; a commit status keeps its state'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @($ci)) 0 $head
Assert-Thread ($r -and $r -match 'not reported on 21d94a529\b') 'no CodeRabbit check on the head: refused, naming the short head'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @($ci, (Run 'CodeRabbit' 'IN_PROGRESS' $null))) 0 $head
Assert-Thread ($r -and $r -match 'still reviewing') 'its review still running: refused'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'SUCCESS'), (Status 'CodeRabbit' 'PENDING'))) 0 $head
Assert-Thread ($r -and $r -match 'still reviewing') 'its check run done but its status pending: still refused'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'FAILURE'))) 0 $head
Assert-Thread ($r -and $r -match 'FAILURE') 'its check failed: refused, naming the result'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'SUCCESS'))) 2 $head
Assert-Thread ($r -and $r -match '2 CodeRabbit threads') 'threads still open: refused, counting them'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'SUCCESS'))) 1 $head
Assert-Thread ($r -and $r -match '1 CodeRabbit thread still') 'one thread: singular'
Assert-Thread ($null -eq (Get-MergeGateRefusal (ConvertTo-CheckContext @($ci, (Run 'CodeRabbit' 'COMPLETED' 'SUCCESS'), (Status 'CodeRabbit' 'SUCCESS'))) 0 $head)) 'its check passed and no thread open: the merge may go'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'NEUTRAL'))) 0 $head
Assert-Thread ($r -and $r -match 'NEUTRAL' -and $r -match 'coderabbitai review') 'a neutral check (rate-limited or failed review) is refused'
$r = Get-MergeGateRefusal (ConvertTo-CheckContext @((Run 'CodeRabbit' 'COMPLETED' 'SUCCESS'), (Status 'CodeRabbit' 'ERROR'))) 0 $head
Assert-Thread ($r -and $r -match 'ERROR') 'a check run passed but a status in error: refused, naming the error'

if ($failures) { Write-Host "$failures review thread fixture(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Review thread rules: all fixtures pass.' -ForegroundColor Green
