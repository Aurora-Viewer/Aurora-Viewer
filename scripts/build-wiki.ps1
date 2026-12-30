<#
.SYNOPSIS
    Generates the pages of the GitHub wiki from the guides of the repository.

.DESCRIPTION
    The Markdown files of the repository are the only source: each page of
    the wiki is a copy of one guide, with its links rewritten (another guide
    becomes its wiki page, any other file becomes a link to the repository,
    images are read from the repository). The sidebar is built from the
    page table below. The workflow .github/workflows/wiki.yml runs this
    script and pushes the result; pages edited by hand in the wiki are
    replaced.

    A new guide goes in the table: section, page name, source file.

    GitHub shows about the first 500 KB of a wiki page and drops the rest
    without a word. A guide marked Split becomes one page per "##" heading
    (several when the section is itself too long), and its own page lists
    them; a link to one of its headings goes to the page that holds it. The
    script warns about a page that is too long and not marked.

.EXAMPLE
    ./scripts/build-wiki.ps1 -Out .scratch\wiki    # look at the result locally
#>
param(
    [Parameter(Mandatory)][string]$Out,
    # owner/name on GitHub, for the links back to the repository
    [string]$Repository = $(if ($env:GITHUB_REPOSITORY) { $env:GITHUB_REPOSITORY } else { 'Aurora-Viewer/Aurora-Viewer' }),
    [string]$Branch = 'main'
)
$ErrorActionPreference = 'Stop'

$pages = @(
    @{ Section = $null; Page = 'Home'; Title = 'Home'; Source = 'docs/WIKI_HOME.md' }
    @{ Section = 'Start here'; Page = 'First-steps'; Title = 'First steps'; Source = 'docs/FIRST_STEPS.md' }
    @{ Section = 'Start here'; Page = 'Installing-on-Linux'; Title = 'Installing on Linux'; Source = 'docs/LINUX.md' }
    @{ Section = 'Start here'; Page = 'Installing-on-macOS'; Title = 'Installing on macOS'; Source = 'docs/MACOS.md' }
    @{ Section = 'Start here'; Page = 'iPad-prototype'; Title = 'iPad and iPhone prototype'; Source = 'docs/IPAD.md' }
    @{ Section = 'Start here'; Page = 'Updates'; Title = 'Updates'; Source = 'docs/UPDATES.md' }
    @{ Section = 'Use Aurora'; Page = 'Features'; Title = 'All the features'; Source = 'docs/FEATURES.md' }
    @{ Section = 'Use Aurora'; Page = 'Interface'; Title = 'Interface and toolbars'; Source = 'docs/INTERFACE.md' }
    @{ Section = 'Use Aurora'; Page = 'Avatar'; Title = 'Avatar'; Source = 'docs/AVATAR.md' }
    @{ Section = 'Use Aurora'; Page = 'Photo-mode'; Title = 'Photo mode'; Source = 'docs/PHOTO_MODE.md' }
    @{ Section = 'Use Aurora'; Page = 'RLVa'; Title = 'RLVa'; Source = 'docs/RLVA.md' }
    @{ Section = 'Use Aurora'; Page = 'DLSS'; Title = 'NVIDIA DLSS'; Source = 'docs/DLSS.md' }
    @{ Section = 'Use Aurora'; Page = 'VR'; Title = 'VR headsets'; Source = 'docs/VR.md' }
    @{ Section = 'Use Aurora'; Page = 'Windows-VR'; Title = 'VR on Windows'; Source = 'docs/VR_WINDOWS.md' }
    @{ Section = 'Create'; Page = 'Asset-imports'; Title = 'Asset imports'; Source = 'docs/IMPORTS.md' }
    @{ Section = 'Create'; Page = 'Blender-Live'; Title = 'LiveMesh'; Source = 'docs/BLENDER_LIVE.md' }
    @{ Section = 'Create'; Page = 'Poser'; Title = 'Poser'; Source = 'docs/POSER.md' }
    @{ Section = 'Create'; Page = 'IK-Edit'; Title = 'IK Edit'; Source = 'docs/IK_EDIT.md' }
    @{ Section = 'Create'; Page = 'Animation-creation'; Title = 'Animations'; Source = 'docs/ANIMATION_CREATION.md' }
    @{ Section = 'Get help'; Page = 'Reporting-bugs'; Title = 'Reporting bugs'; Source = 'docs/BUG_REPORTING.md' }
    @{ Section = 'Get help'; Page = 'Command-line'; Title = 'Command line'; Source = 'docs/COMMAND_LINE.md' }
    @{ Section = 'Get help'; Page = 'Dev-Toolbox'; Title = 'Dev Toolbox'; Source = 'docs/DEV_TOOLBOX.md' }
    @{ Section = 'Take part'; Page = 'Contributing'; Title = 'Contributing'; Source = 'docs/CONTRIBUTING.md' }
    @{ Section = 'Take part'; Page = 'Build-from-source'; Title = 'Build from source'; Source = 'docs/BUILDING.md' }
    @{ Section = 'Take part'; Page = 'Translating'; Title = 'Translating'; Source = 'docs/TRANSLATING.md' }
    @{ Section = 'Take part'; Page = 'Guide-for-humans'; Title = 'Guide for humans'; Source = 'HUMANS.md' }
    @{ Section = 'Take part'; Page = 'Branding'; Title = 'Branding and interface'; Source = 'docs/BRANDING.md' }
    @{ Section = 'Take part'; Page = 'Test-options'; Title = 'Test options and profiling'; Source = 'docs/TESTING.md'; Split = $true }
    @{ Section = 'Take part'; Page = 'Architecture'; Title = 'Architecture'; Source = 'ARCHITECTURE.md'; Split = $true }
    @{ Section = 'Take part'; Page = 'Licences'; Title = 'Licences and notices'; Source = 'NOTICE.md' }
)
# kept in the repository only: linked from the sidebar
$repoOnly = @(
    @{ Title = 'Rules for AI agents'; Source = 'AGENTS.md' }
)

# .NET file calls do not follow PowerShell's current folder: use a full path
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$repo = Split-Path $PSScriptRoot -Parent
$utf8 = New-Object Text.UTF8Encoding $false
$blob = "https://github.com/$Repository/blob/$Branch"
$raw = "https://raw.githubusercontent.com/$Repository/$Branch"
$pageOf = @{}
foreach ($p in $pages) { $pageOf[$p.Source] = $p.Page }
# the page and the anchor of each heading of a split guide: "docs/X.md#anchor"
$headingAt = @{}
# GitHub cuts a page near 500 KB: a part is closed well before that
$maxPart = 300KB
$maxPage = 450KB

# Repository path of a link target written in the file $from ("docs/X.md").
function Resolve-Target([string]$from, [string]$target) {
    $parts = New-Object Collections.Generic.List[string]
    $dir = Split-Path $from -Parent
    if ($dir) { foreach ($s in ($dir -replace '\\', '/').Split('/')) { $parts.Add($s) } }
    foreach ($s in $target.Split('/')) {
        if ($s -eq '..') { if ($parts.Count) { $parts.RemoveAt($parts.Count - 1) } }
        elseif ($s -and $s -ne '.') { $parts.Add($s) }
    }
    $parts -join '/'
}

# The anchor GitHub gives a heading: links reduced to their text, lower case,
# letters, digits, "_" and "-" kept, spaces as "-". $seen counts the headings
# of the page, since a repeated one gets a number.
function Get-Anchor([string]$heading, [hashtable]$seen) {
    $text = [regex]::Replace($heading, '\[([^\]]*)\]\([^)]*\)', '$1').Trim().ToLowerInvariant()
    $anchor = [regex]::Replace($text, '[^\p{L}\p{M}\p{N}_\- ]', '') -replace ' ', '-'
    $count = [int]$seen[$anchor]
    $seen[$anchor] = $count + 1
    if ($count) { "$anchor-$count" } else { $anchor }
}

# Cuts a split guide into parts, one per "##" heading, and notes in $headingAt
# where each heading went. The first part is what comes before them. A section
# longer than $maxPart goes on in a next part, cut at a heading, a list item or
# a paragraph. A name already taken gets the next number, so that no page
# replaces another (two sections of the same title).
function Split-Guide($page, [string[]]$lines) {
    $parts = New-Object Collections.Generic.List[object]
    $title = $page.Title
    $part = @{ Page = $page.Page; Title = $title; Lines = New-Object Collections.Generic.List[string]; Seen = @{} }
    $parts.Add($part)
    $all = @{}; $used = @{}; $size = 0; $fenced = $false; $previous = ''
    foreach ($line in $lines) {
        if ($line -match '^\s*```') { $fenced = -not $fenced }
        $heading = if (-not $fenced -and $line -match '^(#{1,6}) +(.+?)\s*$') { $Matches[2] } else { $null }
        $opens = $heading -and $Matches[1] -eq '##'
        if ($opens -or ($parts.Count -gt 1 -and $size -gt $maxPart -and -not $fenced -and ($heading -or $line -match '^[-*] ' -or (-not $previous -and $line -match '^[^\s|]')))) {
            if ($opens) { $title = $heading -replace '`', '' }
            $name = $page.Page + '-' + (($title -replace '[^\p{L}\p{N}]+', '-').Trim('-'))
            $number = 1; $file = $name
            while ($used.ContainsKey($file)) { $number++; $file = "$name-$number" }
            $used[$file] = $true
            $part = @{
                Page  = $file
                Title = if ($number -gt 1) { "$title ($number)" } else { $title }
                Lines = New-Object Collections.Generic.List[string]; Seen = @{}
            }
            $parts.Add($part); $size = 0
        }
        if ($heading) { $headingAt["$($page.Source)#$(Get-Anchor $heading $all)"] = "$($part.Page)#$(Get-Anchor $heading $part.Seen)" }
        $part.Lines.Add($line); $size += $utf8.GetByteCount($line) + 1
        $previous = $line
    }
    , $parts
}

# Where a link of the guide $from points once in the wiki.
function Convert-Link([string]$from, [string]$target, [bool]$image) {
    if ($target -match '^#') { if ($headingAt.ContainsKey($from + $target)) { return $headingAt[$from + $target] }; return $target }
    if ($target -match '^([a-z][a-z0-9+.-]*:|//)') { return $target }
    $path, $anchor = $target.Split('#', 2)
    $file = Resolve-Target $from $path
    $suffix = if ($anchor) { "#$anchor" } else { '' }
    if (-not $image -and $headingAt.ContainsKey($file + $suffix)) { return $headingAt[$file + $suffix] }
    if (-not $image -and $pageOf.ContainsKey($file)) { return $pageOf[$file] + $suffix }
    if (-not (Test-Path -LiteralPath (Join-Path $repo $file))) { throw "$from links to '$target', which is not in the repository." }
    if ($image -or $file -match '\.(png|jpe?g|gif|svg|webp)$') { return "$raw/$file" }
    if (Test-Path -LiteralPath (Join-Path $repo $file) -PathType Container) { return "https://github.com/$Repository/tree/$Branch/$file" }
    "$blob/$file$suffix"
}

if (-not (Test-Path -LiteralPath $Out)) { New-Item -ItemType Directory -Path $Out | Out-Null }
# every page is generated: a page that is no longer in the table disappears
Get-ChildItem -LiteralPath $Out -Filter *.md -File | Remove-Item -Force

$texts = @{}; $partsOf = @{}
foreach ($p in $pages) {
    $texts[$p.Page] = [IO.File]::ReadAllText((Join-Path $repo $p.Source), $utf8) -replace "`r`n", "`n" -split "`n"
    if ($p.Split) { $partsOf[$p.Page] = Split-Guide $p $texts[$p.Page] }
}

# Writes one page: the note, $above it as it is, then the lines of the guide
# with their links rewritten.
function Write-Page([string]$page, [string]$source, [string[]]$above, $lines) {
    $fenced = $false
    $body = foreach ($line in $lines) {
        if ($line -match '^\s*```') { $fenced = -not $fenced; $line; continue }
        if ($fenced) { $line; continue }
        # Markdown links and images (a badge is an image inside a link, so only
        # the target is matched), then HTML src / href attributes
        $line = [regex]::Replace($line, '\]\(([^)\s]+)\)', {
                param($m)
                '](' + (Convert-Link $source $m.Groups[1].Value $false) + ')'
            })
        [regex]::Replace($line, '\b(src|href)="([^"]+)"', {
                param($m)
                $m.Groups[1].Value + '="' + (Convert-Link $source $m.Groups[2].Value ($m.Groups[1].Value -eq 'src')) + '"'
            })
    }
    $note = "> This page is generated from [$source]($blob/$source). To change it, edit that file in the repository: edits made here are replaced."
    $text = (@($note, '') + $above + $body) -join "`n"
    $size = $utf8.GetByteCount($text)
    if ($size -gt $maxPage) { Write-Warning "The page $page is $([int]($size / 1KB)) KB: GitHub cuts a wiki page near 500 KB. Mark its guide Split in the page table." }
    [IO.File]::WriteAllText((Join-Path $Out "$page.md"), $text, $utf8)
}

$written = 0
foreach ($p in $pages) {
    if (-not $p.Split) { Write-Page $p.Page $p.Source @() $texts[$p.Page]; $written++; continue }
    $parts = $partsOf[$p.Page]
    $index = @("This guide is long: each part has its own page.", '') + @($parts | Select-Object -Skip 1 | ForEach-Object { "- [$($_.Title)]($($_.Page))" }) + @('')
    for ($i = 0; $i -lt $parts.Count; $i++) {
        $above = if ($i -eq 0) { $index } else {
            $near = @("Part of [$($p.Title)]($($p.Page))")
            if ($i -gt 1) { $near += "previous: [$($parts[$i - 1].Title)]($($parts[$i - 1].Page))" }
            if ($i -lt $parts.Count - 1) { $near += "next: [$($parts[$i + 1].Title)]($($parts[$i + 1].Page))" }
            @(($near -join " $([char]0xB7) "), '')
        }
        Write-Page $parts[$i].Page $p.Source $above $parts[$i].Lines
        $written++
    }
}

$sidebar = New-Object Collections.Generic.List[string]
$section = ''
foreach ($p in $pages) {
    if ($p.Section -and $p.Section -ne $section) { $section = $p.Section; $sidebar.Add(''); $sidebar.Add("**$section**"); $sidebar.Add('') }
    $sidebar.Add("- [$($p.Title)]($($p.Page))")
}
$sidebar.Add('')
$sidebar.Add('**In the repository**')
$sidebar.Add('')
foreach ($r in $repoOnly) { $sidebar.Add("- [$($r.Title)]($blob/$($r.Source))") }
$sidebar.Add('')
[IO.File]::WriteAllText((Join-Path $Out '_Sidebar.md'), ($sidebar -join "`n"), $utf8)
[IO.File]::WriteAllText((Join-Path $Out '_Footer.md'), "Generated from the [repository](https://github.com/$Repository); the guides are edited there.`n", $utf8)

Write-Host "$written pages written to $Out."
