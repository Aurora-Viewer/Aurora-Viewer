<#
.SYNOPSIS
    Keeps AGENTS.md loadable whole. It fails when
    - the file has outgrown the limit of .codex/config.toml (Codex would cut
      it again), counted with CRLF line endings, as a Windows checkout has
      them;
    - its last line is no longer "End of AGENTS.md." (agents use it to tell
      that their copy is complete);
    - the number of sections given in the notice at its top no longer
      matches its "## <n>." headings, numbered from 1 without a gap.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$agents = [IO.File]::ReadAllText((Join-Path $root 'AGENTS.md'), [Text.Encoding]::UTF8) -replace "`r`n", "`n"
$config = [IO.File]::ReadAllText((Join-Path $root '.codex/config.toml'), [Text.Encoding]::UTF8)
$problems = @()

# Codex reads the key only above the first [table], as a plain integer: a
# value this pattern does not take in whole is not one the check can trust
$topLevel = ($config -split '(?m)^\s*\[')[0]
if ($topLevel -notmatch '(?m)^project_doc_max_bytes[ \t]*=[ \t]*([1-9]\d*)[ \t]*(#[^\r\n]*)?\r?$') {
    $problems += '.codex/config.toml must set "project_doc_max_bytes = <digits>" above any [table].'
} else {
    $limit = [int]$Matches[1]
    $size = [Text.Encoding]::UTF8.GetByteCount(($agents -replace "`n", "`r`n"))
    if ($size -gt $limit) {
        $problems += "AGENTS.md is $size bytes, over the $limit of .codex/config.toml: shorten it, or raise that limit."
    }
}

$lines = $agents.TrimEnd().Split("`n")
if ($lines[$lines.Count - 1] -cne 'End of AGENTS.md.') {
    $problems += 'The last line of AGENTS.md must be "End of AGENTS.md.": add new text above it.'
}

$numbers = @([regex]::Matches($agents, '(?m)^## (\d+)\. ') | ForEach-Object { [int]$_.Groups[1].Value })
$expected = @(1..[Math]::Max(1, $numbers.Count))
if (($numbers -join ',') -ne ($expected -join ',')) {
    $problems += "The sections of AGENTS.md are not numbered 1 to $($numbers.Count): $($numbers -join ', ')."
}
# the notice is the quoted block right under the title: a tool that cuts the
# file keeps it, so the count is looked for there and nowhere else
$notice = [regex]::Match($agents, '\A# [^\n]*\n\n((?:>[^\n]*\n)+)').Groups[1].Value
if ($notice -notmatch "\b$($numbers.Count) numbered\b") {
    $problems += "The notice at the top of AGENTS.md must say `"$($numbers.Count) numbered sections`" and list them."
}

if ($problems) {
    $problems | ForEach-Object { Write-Host $_ -ForegroundColor Red }
    exit 1
}
Write-Host "AGENTS.md is complete and within the limit ($($numbers.Count) sections)."
