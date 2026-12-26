<# : Aurora-Viewer DLSS Compiler/Updater - batch part, the PowerShell script is below
@echo off
setlocal
title Aurora-Viewer DLSS Compiler/Updater
set "AURORA_SELF=%~f0"
set "AURORA_ARGS=%*"
set "PS=pwsh"
where pwsh >nul 2>nul || set "PS=powershell"
if "%PS%"=="powershell" set "PSModulePath="
%PS% -NoProfile -ExecutionPolicy Bypass -Command "try { & ([scriptblock]::Create([IO.File]::ReadAllText($env:AURORA_SELF))); exit 0 } catch { Write-Host $_ -ForegroundColor Red; exit 1 }"
if errorlevel 1 pause
exit /b
#>

<#
  Aurora-Viewer DLSS Compiler/Updater: installs and updates, in this .bat's
  folder, Aurora Viewer built with NVIDIA DLSS. Published releases have no
  DLSS: everyone builds their own. At launch it asks which version:
    Stable   the latest release (the newest vX.Y.Z tag on GitHub)
    Dev      the latest development version (main on GitHub): the newest
             changes, not tested as much, can be unstable
  Enter keeps the version installed (Stable the first time).

  Standalone and portable: this file is all you need, and everything stays in
  its folder. It installs what the PC lacks (Git, the Visual Studio C++ tools,
  Rust, CMake: it asks first), downloads the source from GitHub, builds it,
  then installs the viewer.

  Double-click                 installs, or updates when there is something new
  "<this .bat>" -Stable        the same, Stable without asking
  "<this .bat>" -Dev           the same, Dev without asking
  "<this .bat>" -Check         only says where things stand, installs nothing
  "<this .bat>" -Force         rebuilds and reinstalls even when up to date
  "<this .bat>" -Clean         deletes the build folder (frees the space; the
                               next update rebuilds everything)
  "<this .bat>" -Demo          shows the interface: every step is simulated in
                               a few seconds, nothing is downloaded or changed

  The folder, once installed:
    (this .bat)
    Aurora Viewer (DLSS).lnk        starts the viewer
    viewer\                         the installed viewer
    viewer-previous\                the version before, to go back
    build\                          source, cache and logs (15 to 25 GB,
                                    safe to delete)

  - Put this .bat in a folder of its own (for example "Aurora DLSS"), not in
    a copy of the repository.
  - In a OneDrive folder, the build goes to %LOCALAPPDATA%\AuroraMainDlss:
    20 GB have no business in the cloud.
  - In a very deep folder, the build runs through a virtual drive (subst)
    while it lasts: Windows build tools refuse paths over 260 characters.
  - NVIDIA's DLSS files are installed from the viewer, into
    %LOCALAPPDATA%\aurora-dlss: this script never touches them.
  - Share this .bat, never the built viewer: the licence permission needed to
    distribute a viewer with DLSS is not in place yet (docs/DLSS.md in the
    repository).
#>

$ErrorActionPreference = 'Continue'   # git, cargo and winget are judged by their exit code
$argsText = " $env:AURORA_ARGS "
$unknown = @($argsText -split '\s+' | Where-Object { $_ -and $_ -notmatch '^[-/](Check|Force|Clean|Demo|Dev|Stable)$' })
if ($unknown.Count -gt 0) { throw "Unknown option: $($unknown -join ' ') (-Stable, -Dev, -Check, -Force, -Clean or -Demo)." }
$Check = $argsText -match '\s[-/]Check\s'
$Force = $argsText -match '\s[-/]Force\s'
$Clean = $argsText -match '\s[-/]Clean\s'
$Demo = $argsText -match '\s[-/]Demo\s'
$AskedChannel = if ($argsText -match '\s[-/]Dev\s') { 'dev' } elseif ($argsText -match '\s[-/]Stable\s') { 'stable' } else { $null }

# --- Locations ---------------------------------------------------------------
$repoUrl = 'https://github.com/Aurora-Viewer/Aurora-Viewer.git'
$dest = [IO.Path]::GetDirectoryName($env:AURORA_SELF).TrimEnd('\')
$exeName = 'aurora-viewer.exe'
$viewerDir = Join-Path $dest 'viewer'
$previousName = 'viewer-previous'
$previousDir = Join-Path $dest $previousName
# The two sides of an install while it swaps them (Complete-Swap).
$newDir = Join-Path $dest 'viewer-update-new'
$oldDir = Join-Path $dest 'viewer-update-old'
$shortcutName = 'Aurora Viewer (DLSS).lnk'
$shortcutPath = Join-Path $dest $shortcutName
# The shortcut's name before Stable and Dev, replaced at the next install.
$oldShortcutPath = Join-Path $dest 'Aurora Viewer (main DLSS).lnk'
# A folder synced by OneDrive would upload 20 GB of build files to the cloud.
$inOneDrive = [bool](@($env:OneDrive, $env:OneDriveConsumer, $env:OneDriveCommercial) | Where-Object {
        $_ -and ($dest + '\').StartsWith($_.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)
    })
# (Its name is older than Stable and Dev, kept so as not to lose a cache.)
$buildRoot = if ($inOneDrive) { Join-Path $env:LOCALAPPDATA 'AuroraMainDlss' } else { Join-Path $dest 'build' }
$srcDir = Join-Path $buildRoot 'source'
$cacheDir = Join-Path $buildRoot 'cache'
$packageDir = Join-Path $buildRoot 'package'
$logDir = Join-Path $buildRoot 'logs'
$lockPath = Join-Path $buildRoot 'run.lock'
$driveFile = Join-Path $buildRoot 'drive.txt'
$timingsPath = Join-Path $buildRoot 'timings.txt'
$ctx = @{
    Lock = $null; Drive = $null; Tail = $null; Log = $null; CanLaunch = $false
    Grad = @{}; Title = $null; Taskbar = '0;0'
    # The pages: the steps of the breadcrumb, the current one (-1 none, past
    # the end all done), and whether it failed.
    Steps = @('Tools', 'Version', 'Source', 'Build', 'Install'); Step = -1; Failed = $false
    # The breadcrumb's row on the page (0: none), and the clock of its spinner.
    CrumbRow = 0; CrumbCol = 0; CrumbGlyph = ''; Clock = [Diagnostics.Stopwatch]::StartNew()
    # The version chosen (stable or dev; empty until chosen), and what is
    # being built, shown again on the build's page.
    Channel = ''; Target = ''; News = @(); NewCount = 0
    # The line left in the window once the screen of this script is gone.
    Summary = $null
}

$readmeText = @'
This folder is where Aurora Viewer gets built: source, cache and logs.

You can delete it to free the space (or run the .bat with -Clean): the
installed viewer stays as it is, and the next update rebuilds everything,
which takes longer.

  source\       Aurora's code, downloaded from GitHub
  cache\        the build files (the biggest part)
  package\      the viewer, ready to install
  logs\         the details of every step, in case something goes wrong
  timings.txt   how long the last build took, for the time estimates
'@

# --- Interface ---------------------------------------------------------------
# The Aurora theme's colours (docs/BRANDING.md in the repository), in 24-bit
# colour where the console understands escape sequences (Windows 10 and
# later), otherwise in the 16 console colours. Windows Terminal and the
# Windows 11 console draw every symbol used here; older consoles only those of
# code page 437.
$Esc = [string][char]27
$Bel = [string][char]7
$Vt = $false
try { $Vt = [bool]$Host.UI.SupportsVirtualTerminal -and -not [Console]::IsOutputRedirected } catch {}
$winBuild = 0
try {
    $winBuild = [int](Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction Stop).CurrentBuildNumber
} catch {}

# Each style: escape sequence (24-bit colour), then the 16-colour fallback.
# The main text keeps the terminal's own colour, readable on any background.
$Palette = @{
    strong = @('1', 'White')
    ink    = @('39', 'Gray')
    muted  = @('38;2;154;166;198', 'Gray')         # muted
    dim    = @('38;2;111;123;160', 'DarkGray')     # muted_dim
    accent = @('38;2;167;139;250', 'Magenta')      # violet_light
    ok     = @('38;2;74;222;128', 'Green')         # success
    warn   = @('38;2;251;146;60', 'Yellow')        # warn
    err    = @('38;2;248;113;113', 'Red')          # danger
    badge  = @('1;38;2;255;255;255;48;2;139;92;246', 'Magenta')   # on_accent on violet
    key    = @('38;2;232;237;251;48;2;54;59;71', 'White')         # ink on raised
}
$Track = @(54, 59, 71)     # raised: the empty part of a bar
$White = @(255, 255, 255)
# The aurora gradient: success, teal, indigo_light, violet_light, rose.
$AuroraStops = @(@(74, 222, 128), @(94, 234, 212), @(129, 140, 248), @(167, 139, 250), @(244, 114, 182))
$BarStops = @(@(94, 234, 212), @(129, 140, 248), @(167, 139, 250))

# Windows Terminal: started from it (WT_SESSION), or the console Windows opens
# for a double-clicked .bat when it is the default terminal (that window gets
# no WT_SESSION).
function Test-WindowsTerminal {
    if ($env:WT_SESSION) { return $true }
    $terminal = ''
    try { $terminal = "$((Get-ItemProperty -LiteralPath 'HKCU:\Console\%%Startup' -ErrorAction Stop).DelegationTerminal)" } catch {}
    if ($terminal -match 'E12CFF52|86633F1F') { return $true }   # Windows Terminal, its Preview
    if ($terminal -match 'B23D10C0') { return $false }           # the Windows console
    # "Let Windows decide": Windows Terminal from Windows 11 22H2 on, when installed.
    $winBuild -ge 22621 -and (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wt.exe'))
}
$inTerminal = Test-WindowsTerminal
if ($inTerminal -or $winBuild -ge 22000) {
    $G = @{
        ok = [string][char]0x2713; ko = [string][char]0x2717; card = [string][char]0x2503
        bar = [string][char]0x2501; half = [string][char]0x2578; lead = [string][char]0x257A
        spin = @('|', '/', '-', '\'); spinDiv = 2
    }
} else {
    $G = @{
        ok = [string][char]0x221A; ko = 'x'; card = [string][char]0x2502
        bar = [string][char]0x2588; half = [string][char]0x258C; lead = ''
        spin = @('|', '/', '-', '\'); spinDiv = 2
    }
}
# The braille spinner needs Windows Terminal's font fallback; elsewhere the
# plain one stays.
if ($inTerminal) {
    $G.spin = @(0x280B, 0x2819, 0x2839, 0x2838, 0x283C, 0x2834, 0x2826, 0x2827, 0x2807, 0x280F | ForEach-Object { [string][char]$_ })
    $G.spinDiv = 1
}
$G.h = [string][char]0x2500
$G.dot = [string][char]0x2022
$G.ell = [string][char]0x2026
$G.mid = [string][char]0x00B7
$G.sep = if ($G.ok -eq [string][char]0x2713) { [string][char]0x203A } else { '>' }

function Get-Width {
    try { [math]::Max(40, [Console]::WindowWidth - 1) } catch { 100 }
}
$W = [math]::Max(40, [math]::Min(72, (Get-Width) - 4))
# Values start at column 18, after the icon and the label.
function Get-ValueWidth { [math]::Max(20, (Get-Width) - 19) }

# @(text, style, text, style...) as escape sequences.
function ConvertTo-Vt([object[]]$Parts) {
    $sb = [Text.StringBuilder]::new()
    for ($i = 0; $i -lt $Parts.Count; $i += 2) {
        $text = [string]$Parts[$i]
        if (-not $text) { continue }
        $name = if ($i + 1 -lt $Parts.Count) { [string]$Parts[$i + 1] } else { 'ink' }
        $style = $Palette[$name]
        if (-not $style) { $style = $Palette.ink }
        [void]$sb.Append($Esc + '[0;' + $style[0] + 'm' + $text)
    }
    [void]$sb.Append($Esc + '[0m')
    $sb.ToString()
}
# Write-Parts @(text, style, text, style...): one write to the console.
function Write-Parts([object[]]$Parts) {
    if ($Vt) {
        [Console]::Write((ConvertTo-Vt $Parts))
        return
    }
    for ($i = 0; $i -lt $Parts.Count; $i += 2) {
        $text = [string]$Parts[$i]
        if (-not $text) { continue }
        $name = if ($i + 1 -lt $Parts.Count) { [string]$Parts[$i + 1] } else { 'ink' }
        $style = $Palette[$name]
        if (-not $style) { $style = $Palette.ink }
        Write-Host $text -NoNewline -ForegroundColor $style[1]
    }
}
function Out-Parts { Write-Parts $args }
function Write-NewLine { if ($Vt) { [Console]::Write("`r`n") } else { Write-Host '' } }
function Out-Line { Write-Parts $args; Write-NewLine }

function Get-Mix($A, $B, [double]$F) {
    @([int]($A[0] + ($B[0] - $A[0]) * $F), [int]($A[1] + ($B[1] - $A[1]) * $F), [int]($A[2] + ($B[2] - $A[2]) * $F))
}
function Get-Fg($C) { '38;2;' + $C[0] + ';' + $C[1] + ';' + $C[2] }
function Get-Gradient([int]$Count, $Stops) {
    $out = [Collections.Generic.List[object]]::new()
    for ($i = 0; $i -lt $Count; $i++) {
        $pos = if ($Count -gt 1) { ($Stops.Count - 1) * $i / ($Count - 1) } else { 0 }
        $k = [math]::Min($Stops.Count - 2, [int][math]::Floor($pos))
        $out.Add((Get-Mix $Stops[$k] $Stops[$k + 1] ($pos - $k)))
    }
    , $out.ToArray()
}
function Get-BarGradient([int]$Count) {
    if (-not $ctx.Grad.ContainsKey($Count)) { $ctx.Grad[$Count] = Get-Gradient $Count $BarStops }
    , $ctx.Grad[$Count]
}
# Text in the aurora gradient, one colour per character (bold).
function Out-Gradient([string]$Text) {
    if (-not $Vt) { Out-Parts $Text 'accent'; return }
    $grad = Get-Gradient $Text.Length $AuroraStops
    $sb = [Text.StringBuilder]::new()
    for ($i = 0; $i -lt $Text.Length; $i++) {
        [void]$sb.Append($Esc + '[0;1;' + (Get-Fg $grad[$i]) + 'm' + $Text[$i])
    }
    [void]$sb.Append($Esc + '[0m')
    [Console]::Write($sb.ToString())
}

function Format-Fit([string]$Text, [int]$Max) {
    if ($Max -le 1) { return '' }
    if ($Text.Length -le $Max) { return $Text }
    $Text.Substring(0, $Max - 1) + $G.ell
}
# The profile folder becomes ~, then the middle of what is still too long.
function Format-PathFit([string]$Path, [int]$Max) {
    $profileDir = "$env:USERPROFILE".TrimEnd('\')
    if ($profileDir -and ($Path + '\').StartsWith($profileDir + '\', [StringComparison]::OrdinalIgnoreCase)) {
        $Path = '~' + $Path.Substring($profileDir.Length)
    }
    if ($Path.Length -le $Max) { return $Path }
    $head = [int][math]::Floor(($Max - 1) / 3)
    $Path.Substring(0, $head) + $G.ell + $Path.Substring($Path.Length - ($Max - 1 - $head))
}
function Format-Clock([TimeSpan]$T) {
    if ($T.TotalHours -ge 1) { return '{0}:{1:mm\:ss}' -f [int][math]::Floor($T.TotalHours), $T }
    '{0:mm\:ss}' -f $T
}
function Format-Human([TimeSpan]$T) {
    if ($T.TotalMinutes -lt 1) { return "$([int]$T.TotalSeconds) s" }
    if ($T.TotalHours -lt 1) { return "$([int][math]::Floor($T.TotalMinutes)) min" }
    '{0} h {1:00}' -f [int][math]::Floor($T.TotalHours), $T.Minutes
}
function Format-Key([string]$Name) {
    if ($Vt) { return " $Name " }
    "[$Name]"
}
function Split-Text([string]$Text, [int]$Width) {
    $lines = @()
    $line = ''
    foreach ($word in ($Text -split '\s+')) {
        if ($line -and ($line.Length + 1 + $word.Length) -gt $Width) { $lines += $line; $line = $word }
        elseif ($line) { $line += " $word" }
        else { $line = $word }
    }
    if ($line) { $lines += $line }
    $lines
}
# The window's title follows the step and its percentage, live:
# "Aurora-Viewer DLSS Compiler/Updater [4/5 Build - 42%]".
function Set-Title([string]$State) {
    $title = 'Aurora-Viewer DLSS Compiler/Updater'
    if ($State) { $title += " [$State]" }
    if ($Demo) { $title += ' - demo' }
    if ($title -eq $ctx.Title) { return }
    $ctx.Title = $title
    try { $Host.UI.RawUI.WindowTitle = $title } catch {}
}
function Get-StepTitle {
    if ($ctx.Step -lt 0 -or $ctx.Steps.Count -eq 0) { return '' }
    if ($ctx.Step -ge $ctx.Steps.Count) { return 'Done' }
    "$($ctx.Step + 1)/$($ctx.Steps.Count) $($ctx.Steps[$ctx.Step])"
}
function Reset-Title { Set-Title (Get-StepTitle) }
# The taskbar button's progress (Windows Terminal): 0 none, 1 value, 2 error,
# 3 busy without a value.
function Set-Taskbar([int]$State, [int]$Value) {
    if (-not $Vt) { return }
    $key = "$State;$Value"
    if ($ctx.Taskbar -eq $key) { return }
    $ctx.Taskbar = $key
    [Console]::Write($Esc + ']9;4;' + $key + $Bel)
}

# --- Pages -------------------------------------------------------------------------
# Each step has a page of its own: the screen is cleared, the header and the
# breadcrumb come back on top, then the step. With escape sequences the pages
# live on a screen of their own (the alternate screen, like full-screen
# programs): the window's earlier content comes back at the end.
function Enter-Screen {
    if ($Vt) { [Console]::Write($Esc + '[?1049h') }
}
function Exit-Screen {
    if ($Vt) { [Console]::Write($Esc + '[?1049l') }
}
function Clear-Screen {
    if ($Vt) { [Console]::Write($Esc + '[2J' + $Esc + '[3J' + $Esc + '[H'); return }
    try { [Console]::Clear() } catch { Clear-Host }
}
function Show-Banner {
    Write-NewLine
    Out-Parts '   ' 'ink'
    Out-Gradient 'A U R O R A   V I E W E R'
    $what = switch ($ctx.Channel) { 'stable' { "Stable $($G.mid) " } 'dev' { "Dev $($G.mid) " } default { '' } }
    Out-Line ("     " + $what + 'NVIDIA DLSS') 'muted'
    if ($Vt) {
        $grad = Get-Gradient $W $AuroraStops
        $sb = [Text.StringBuilder]::new('   ')
        foreach ($color in $grad) { [void]$sb.Append($Esc + '[0;' + (Get-Fg $color) + 'm' + $G.h) }
        [void]$sb.Append($Esc + "[0m`r`n")
        [Console]::Write($sb.ToString())
    } else {
        Out-Line ('   ' + ($G.h * $W)) 'dim'
    }
}
# Done steps ticked, the current one on violet with a spinner (crossed out in
# red when it failed), the next ones faint.
function Get-CrumbParts([int]$Frame) {
    $parts = [Collections.Generic.List[object]]::new()
    $parts.Add('   ')
    $parts.Add('ink')
    for ($i = 0; $i -lt $ctx.Steps.Count; $i++) {
        $name = $ctx.Steps[$i]
        if ($i -gt 0) { $parts.Add("  $($G.sep)  "); $parts.Add('dim') }
        if ($i -lt $ctx.Step) {
            $parts.Add($G.ok + ' '); $parts.Add('ok')
            $parts.Add($name); $parts.Add('muted')
        } elseif ($i -gt $ctx.Step) {
            $parts.Add($name); $parts.Add('dim')
        } elseif ($ctx.Failed) {
            $parts.Add($G.ko + ' '); $parts.Add('err')
            $parts.Add($name); $parts.Add('strong')
        } elseif ($Vt) {
            $spin = $G.spin[[int][math]::Floor($Frame / $G.spinDiv) % $G.spin.Count]
            $parts.Add(" $spin $name "); $parts.Add('badge')
        } else {
            $parts.Add("[$name]"); $parts.Add('accent')
        }
    }
    , $parts.ToArray()
}
# Where the breadcrumb's spinner sits (row, column, from 1; 0: none), for the
# redraws.
function Show-Crumbs {
    $ctx.CrumbRow = 0
    $ctx.CrumbCol = 0
    $ctx.CrumbGlyph = ''
    $parts = Get-CrumbParts 0
    if ($Vt) {
        try { $ctx.CrumbRow = [Console]::CursorTop + 1 } catch {}
        $before = 0
        for ($i = 0; $i + 1 -lt $parts.Count; $i += 2) {
            if ($parts[$i + 1] -eq 'badge') { $ctx.CrumbCol = $before + 2; break }
            $before += ([string]$parts[$i]).Length
        }
    }
    Write-Parts $parts
    Write-NewLine
}
# The breadcrumb's spinner turned in place: only its one cell is rewritten
# (cursor saved, moved there, put back), and only when the glyph changes.
# Nothing once the page has scrolled (the row would no longer be the
# breadcrumb's) or when no step is running.
function Get-CrumbRedraw([int]$Frame) {
    if (-not $Vt -or $ctx.CrumbRow -le 0 -or $ctx.CrumbCol -le 0 -or $ctx.Failed) { return '' }
    if ($ctx.Step -lt 0 -or $ctx.Step -ge $ctx.Steps.Count) { return '' }
    $glyph = $G.spin[[int][math]::Floor($Frame / $G.spinDiv) % $G.spin.Count]
    if ($glyph -eq $ctx.CrumbGlyph) { return '' }
    try { if ([Console]::CursorTop -ge [Console]::WindowHeight - 1) { return '' } } catch { return '' }
    $ctx.CrumbGlyph = $glyph
    $Esc + '7' + $Esc + '[' + $ctx.CrumbRow + ';' + $ctx.CrumbCol + 'H' +
        $Esc + '[0;' + $Palette.badge[0] + 'm' + $glyph + $Esc + '[0m' + $Esc + '8'
}
# A frame written at once: synchronized output (Windows Terminal shows it
# whole, never half drawn; other consoles ignore the sequence).
function Write-Frame([string]$Text) {
    if ($Text) { [Console]::Write($Esc + '[?2026h' + $Text + $Esc + '[?2026l') }
}
# A pause that keeps the breadcrumb's spinner turning.
function Wait-Spin([int]$Milliseconds) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    try { [Console]::CursorVisible = $false } catch {}
    while ($clock.ElapsedMilliseconds -lt $Milliseconds) {
        Write-Frame (Get-CrumbRedraw ([int]($ctx.Clock.ElapsedMilliseconds / 80)))
        Start-Sleep -Milliseconds 40
    }
    try { [Console]::CursorVisible = $true } catch {}
}
function Show-Header {
    Clear-Screen
    Show-Banner
    $ctx.CrumbRow = 0
    if ($ctx.Step -ge 0 -and $ctx.Steps.Count -gt 0) {
        Write-NewLine
        Show-Crumbs
    }
    Write-NewLine
}
# A new page; step N counts from 1, past the last one everything is done.
function Enter-Step([int]$N) {
    $ctx.Step = $N - 1
    Reset-Title
    Show-Header
}
# Show-Row ok|ko|warn|'' <label> <value> [value style]
function Show-Row([string]$Kind, [string]$Label, [string]$Value, [string]$Style = 'ink') {
    $icon = ' '
    $iconStyle = 'dim'
    switch ($Kind) {
        'ok' { $icon = $G.ok; $iconStyle = 'ok' }
        'ko' { $icon = $G.ko; $iconStyle = 'err' }
        'warn' { $icon = '!'; $iconStyle = 'warn' }
    }
    Out-Line '   ' 'ink' $icon $iconStyle ('  ' + $Label.PadRight(12)) 'muted' (Format-Fit $Value (Get-ValueWidth)) $Style
}
# A note under the values, wrapped to the window.
function Show-Note([string]$Text, [string]$Style = 'dim') {
    foreach ($line in (Split-Text $Text (Get-ValueWidth))) {
        Out-Line ((' ' * 18) + (Format-Fit $line (Get-ValueWidth))) $Style
    }
}
function Show-Item([string]$Text) {
    Out-Line ((' ' * 18) + $G.dot + ' ') 'accent' (Format-Fit $Text ((Get-ValueWidth) - 2)) 'dim'
}
# Show-Card <bar style> [text style]...: a block with a coloured bar on its left.
function Show-Card {
    $parts = [Collections.Generic.List[object]]::new()
    $parts.Add('   ' + $G.card + '  ')
    $parts.Add([string]$args[0])
    for ($i = 1; $i -lt $args.Count; $i++) { $parts.Add($args[$i]) }
    Write-Parts $parts.ToArray()
    Write-NewLine
}
# Yes by default: Enter alone accepts, like y and yes; any other answer refuses.
function Confirm-Yes([string]$Question) {
    Write-NewLine
    Out-Parts '   ? ' 'accent' $Question 'strong' '  (' 'dim' 'Y' 'strong' '/n) ' 'dim'
    try { [Console]::CursorVisible = $true } catch {}
    [bool]((Read-Host) -match '^\s*(y|yes)?\s*$')
}
# Stable or Dev: Enter alone keeps the default (the version installed).
function Read-Channel([string]$Default) {
    $one = if ($Default -eq 'dev') { 'dim' } else { 'strong' }
    $two = if ($Default -eq 'dev') { 'strong' } else { 'dim' }
    $name = if ($Default -eq 'dev') { 'Dev' } else { 'Stable' }
    Write-NewLine
    Out-Line '   ? ' 'accent' 'Which version?' 'strong'
    Out-Line '     1  ' 'accent' 'Stable' 'strong' '   the latest release' 'muted'
    Out-Line '     2  ' 'accent' 'Dev   ' 'strong' '   main, the latest changes: can be unstable' 'muted'
    Out-Parts '     (' 'dim' '1' $one '/' 'dim' '2' $two ", Enter = $name) " 'dim'
    try { [Console]::CursorVisible = $true } catch {}
    $answer = "$(Read-Host)".Trim()
    if ($answer -match '^(2|d)') { return 'dev' }
    if ($answer -match '^(1|s)') { return 'stable' }
    $Default
}
# The version installed by this .bat: stable or dev from its version.txt (a
# viewer installed before the choice existed is dev), stable when none.
function Get-InstalledChannel {
    $notesPath = Join-Path $viewerDir 'version.txt'
    if (-not (Test-Path -LiteralPath $notesPath)) { return 'stable' }
    $notes = @(Get-Content -LiteralPath $notesPath -Encoding UTF8 -ErrorAction SilentlyContinue)
    foreach ($line in $notes) {
        if ($line -match '^channel: (stable|dev)$') { return $Matches[1] }
    }
    if ($notes -match '^commit: ') { return 'dev' }
    'stable'
}
# The newest release: the highest vX.Y.Z tag on GitHub (a beta's vX.Y.Z-...
# is not one), with the commit it names.
function Get-LatestRelease {
    $lines = @(git ls-remote --tags $repoUrl 'refs/tags/v*' 2>$null)
    if ($LASTEXITCODE -ne 0) { return $null }
    $tags = @{}
    foreach ($line in $lines) {
        if ("$line" -match '^([0-9a-f]{40})\s+refs/tags/(v\d+\.\d+\.\d+)(\^\{\})?$') {
            # An annotated tag's own line names the tag object; its ^{} line
            # the commit.
            if ($Matches[3] -or -not $tags.ContainsKey($Matches[2])) { $tags[$Matches[2]] = $Matches[1] }
        }
    }
    $best = @($tags.Keys | Sort-Object { [version]$_.Substring(1) }) | Select-Object -Last 1
    if (-not $best) { return $null }
    [pscustomobject]@{ Tag = $best; Sha = $tags[$best] }
}

# --- The live line ---------------------------------------------------------------
# While a program runs, the screen keeps a single line: spinner, label, bar,
# time, count and detail. Its output goes to build\logs.
function Add-Styled([Text.StringBuilder]$Sb, [string]$Name, [string]$Text) {
    if ($Text) { [void]$Sb.Append($Esc + '[0;' + $Palette[$Name][0] + 'm' + $Text) }
}
function Add-Bar([Text.StringBuilder]$Sb, [double]$Percent, [bool]$Pulse, [int]$Width, [int]$Frame) {
    $grad = Get-BarGradient $Width
    [void]$Sb.Append($Esc + '[0m')
    if ($Pulse) {
        # No percentage to show: a wave of light runs along the bar.
        $t = $Frame * 0.05
        for ($i = 0; $i -lt $Width; $i++) {
            $v = 0.5 + 0.5 * [math]::Cos(2 * [math]::PI * ($i / 14.0 - $t))
            $color = Get-Mix $Track $grad[$i] (0.1 + 0.9 * $v * $v * $v)
            [void]$Sb.Append($Esc + '[' + (Get-Fg $color) + 'm' + $G.bar)
        }
        return
    }
    $exact = $Width * [math]::Min(100.0, [math]::Max(0.0, $Percent)) / 100
    $full = [int][math]::Floor($exact)
    $half = $full -lt $Width -and ($exact - $full) -ge 0.5
    # A glint sweeps the filled part now and then.
    $glint = ($Frame * 0.5) % ($full + 12) - 6
    for ($i = 0; $i -lt $full; $i++) {
        $color = $grad[$i]
        $shine = 1 - [math]::Abs($i - $glint) / 3
        if ($shine -gt 0) { $color = Get-Mix $color $White (0.45 * $shine) }
        [void]$Sb.Append($Esc + '[' + (Get-Fg $color) + 'm' + $G.bar)
    }
    $next = $full
    if ($half) {
        [void]$Sb.Append($Esc + '[' + (Get-Fg $grad[$full]) + 'm' + $G.half)
        $next++
    } elseif ($G.lead -and $full -gt 0 -and $full -lt $Width) {
        [void]$Sb.Append($Esc + '[' + (Get-Fg $Track) + 'm' + $G.lead)
        $next++
    }
    if ($next -lt $Width) { [void]$Sb.Append($Esc + '[' + (Get-Fg $Track) + 'm' + ($G.bar * ($Width - $next))) }
}
# The same bar in the 16 console colours.
function Write-PlainBar([double]$Percent, [bool]$Pulse, [int]$Width, [int]$Frame) {
    if ($Pulse) {
        $span = 5
        $range = [math]::Max(1, $Width - $span)
        $pos = $Frame % (2 * $range)
        if ($pos -gt $range) { $pos = 2 * $range - $pos }
        Write-Host ($G.bar * $pos) -NoNewline -ForegroundColor DarkGray
        Write-Host ($G.bar * $span) -NoNewline -ForegroundColor Magenta
        Write-Host ($G.bar * ($Width - $span - $pos)) -NoNewline -ForegroundColor DarkGray
        return
    }
    $exact = $Width * [math]::Min(100.0, [math]::Max(0.0, $Percent)) / 100
    $full = [int][math]::Floor($exact)
    $half = $full -lt $Width -and ($exact - $full) -ge 0.5
    $done = $G.bar * $full
    if ($half) { $done += $G.half }
    Write-Host $done -NoNewline -ForegroundColor Magenta
    Write-Host ($G.bar * ($Width - $done.Length)) -NoNewline -ForegroundColor DarkGray
}
function Clear-Live {
    if ($Vt) { [Console]::Write("`r" + $Esc + '[2K') }
    else { Write-Host ("`r" + (' ' * (Get-Width)) + "`r") -NoNewline }
    Set-Taskbar 0 0
}
function New-LiveState([hashtable]$Extra = @{}) {
    $state = @{
        Percent = -1.0; Detail = ''; Count = ''; Now = [TimeSpan]::Zero
        # The build's bar follows time, not the crate count: the crates fill
        # CrateShare of it, then the last step (aurora-viewer, Final) the rest,
        # from FinalFrom, at the pace of LastFinal (seconds it took last
        # time) or else of GuessFinal.
        CrateShare = 1.0; Final = $false; FinalAt = [TimeSpan]::Zero; FinalFrom = 0.0
        LastFinal = 0; GuessFinal = 0
    }
    foreach ($key in $Extra.Keys) { $state[$key] = $Extra[$key] }
    $state
}
# The percentage the bar shows; below 0, none (the bar turns into a wave).
function Get-Shown($St, [TimeSpan]$Elapsed) {
    if ($St.Percent -lt 0) { return -1.0 }
    if (-not $St.Final) { return $St.Percent * $St.CrateShare }
    $expected = if ($St.LastFinal -gt 0) { $St.LastFinal } elseif ($St.GuessFinal -gt 0) { $St.GuessFinal } else { 600 }
    $x = ($Elapsed - $St.FinalAt).TotalSeconds / $expected
    # Steady up to 85 % of the expected time, then slower and slower: still
    # moving when it takes longer than expected, never at the end too early.
    $f = if ($x -le 0.85) { $x } else { 0.85 + 0.15 * (1 - [math]::Exp(-($x - 0.85) / 0.15)) }
    $St.FinalFrom + (100 - $St.FinalFrom) * $f
}
function Show-Live([string]$Label, $St, [TimeSpan]$Elapsed, [int]$Frame) {
    $width = Get-Width
    $barWidth = [math]::Max(10, [math]::Min(30, $width - 64))
    $spin = $G.spin[[int][math]::Floor($Frame / $G.spinDiv) % $G.spin.Count]
    $shown = Get-Shown $St $Elapsed
    $pulse = $shown -lt 0
    # Never 100 % while the program still runs.
    $p = [int][math]::Floor([math]::Min(99.0, [math]::Max(0.0, $shown)))
    $pct = if ($pulse) { '     ' } else { ' {0,3}%' -f $p }
    $clockText = '  ' + (Format-Clock $Elapsed)
    $countText = if ($St.Count -and -not $St.Final) { '  ' + $St.Count } else { '' }
    $detail = [string]$St.Detail
    if ($St.Final -and $St.LastFinal -gt 0) {
        $left = $St.LastFinal - ($Elapsed - $St.FinalAt).TotalSeconds
        if ($left -gt 60) { $detail += " $($G.mid) about $([int][math]::Ceiling($left / 60)) min left" }
        elseif ($left -gt 0) { $detail += " $($G.mid) under a minute left" }
        else { $detail += " $($G.mid) longer than last time" }
    }
    $labelText = ' ' + $Label.PadRight(14)
    $used = 4 + $labelText.Length + $barWidth + $pct.Length + $clockText.Length + $countText.Length
    $detailText = ''
    if ($detail -and ($width - $used) -gt 8) { $detailText = Format-Fit ('  ' + $detail) ($width - $used) }

    $state = Get-StepTitle
    if (-not $state) { $state = $Label }
    if (-not $pulse) { $state += " - $p%" }
    Set-Title $state
    if ($pulse) { Set-Taskbar 3 0 } else { Set-Taskbar 1 $p }

    if ($Vt) {
        # Written over the previous frame, then the end of the line cleared:
        # never an empty line on screen between two frames.
        $sb = [Text.StringBuilder]::new(4096)
        [void]$sb.Append((Get-CrumbRedraw $Frame))
        [void]$sb.Append("`r" + $Esc + '[0m   ')
        Add-Styled $sb 'accent' $spin
        Add-Styled $sb 'strong' $labelText
        Add-Bar $sb $shown $pulse $barWidth $Frame
        Add-Styled $sb 'ink' $pct
        Add-Styled $sb 'muted' $clockText
        Add-Styled $sb 'dim' ($countText + $detailText)
        [void]$sb.Append($Esc + '[0m' + $Esc + '[K')
        Write-Frame $sb.ToString()
        return
    }
    Write-Host "`r   " -NoNewline
    Out-Parts $spin 'accent' $labelText 'strong'
    Write-PlainBar $shown $pulse $barWidth $Frame
    Out-Parts $pct 'ink' $clockText 'muted' ($countText + $detailText) 'dim'
    Write-Host (' ' * [math]::Max(0, $width - $used - $detailText.Length)) -NoNewline
}

$plainParse = {
    param([string]$Segment, $St)
    $clean = ($Segment -replace '[^\x20-\x7E\xA0-\xFF]', '').Trim()
    if ($clean.Length -gt 2) { $St.Detail = $clean }
}
$gitParse = {
    param([string]$Segment, $St)
    if ($Segment -match '^(?:remote:\s*)?([A-Za-z ]+):\s+(\d+)%') {
        $St.Percent = [double]$Matches[2]
        $St.Detail = switch -Wildcard ($Matches[1].Trim()) {
            'Receiving*' { 'receiving' }
            'Resolving*' { 'checking' }
            'Updating files*' { 'writing files' }
            default { 'preparing' }
        }
    }
}
# winget: the download's size gives the percentage; the installer has none.
$wingetParse = {
    param([string]$Segment, $St)
    $clean = ($Segment -replace '[^\x20-\x7E\xA0-\xFF]', ' ').Trim()
    if ($clean -match '([\d.,]+)\s*([KMG])[Bo]\s*/\s*([\d.,]+)\s*([KMG])[Bo]') {
        $units = @{ K = 1KB; M = 1MB; G = 1GB }
        $done = [double]($Matches[1] -replace ',', '.') * $units[$Matches[2].ToUpper()]
        $all = [double]($Matches[3] -replace ',', '.') * $units[$Matches[4].ToUpper()]
        if ($all -gt 0) { $St.Percent = [math]::Min(100.0, 100 * $done / $all) }
        $St.Count = "$($Matches[3]) $($Matches[4])B"
        $St.Detail = 'downloading'
    } elseif ($clean -match '^(\d{1,3})\s*%$') {
        $St.Percent = [double]$Matches[1]
    } elseif ($clean.Length -gt 2 -and $clean -match '[A-Za-z]{3}') {
        if ($clean -match 'install') { $St.Percent = -1; $St.Count = '' }
        $St.Detail = $clean
    }
}
# Cargo draws its bar (term.progress.when = always): N/M gives the crates'
# part. The last one, aurora-viewer, takes minutes on its own: from the moment
# it is alone, the bar follows the time it took last time (Get-Shown).
$cargoParse = {
    param([string]$Segment, $St)
    if ($Segment -match 'Building \[[^\]]*\]\s*(\d+)/(\d+)(?::\s*(.*))?') {
        $n = [int]$Matches[1]
        $m = [math]::Max(1, [int]$Matches[2])
        $crates = "$($Matches[3])".Trim()
        $St.Percent = 100.0 * $n / $m
        $St.Count = "$n/$m"
        $others = @($crates -split ',\s*' | Where-Object { $_ -and $_ -notmatch '^aurora-viewer(\(\w+\))?$' })
        if ($crates -and $n -ge $m - 2 -and $others.Count -eq 0 -and -not $St.Final) {
            $St.Final = $true
            $St.FinalAt = $St.Now
            $St.FinalFrom = $St.Percent * $St.CrateShare
        }
        if ($St.Final) { $St.Detail = 'aurora-viewer, the last step' }
        elseif ($crates) { $St.Detail = $crates }
    } elseif (-not $St.Final -and $Segment -match '^\s*Compiling (\S+) v') {
        $St.Detail = $Matches[1]
    }
}

function ConvertTo-Arg([string]$Value) {
    if ($Value -eq '') { return '""' }
    if ($Value -notmatch '[\s"%]') { return $Value }
    '"' + (($Value -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"'
}
function Invoke-Live {
    param(
        [string]$Label,
        [string]$Exe,
        [string[]]$ArgList,
        [string]$WorkDir = $dest,
        [string]$LogName = '',
        [scriptblock]$Parse = $plainParse,
        [hashtable]$Env = @{},
        [hashtable]$Extra = @{}
    )
    $command = Get-Command $Exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $command) { throw "$Exe was not found." }
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $command.Path
    $psi.Arguments = (@($ArgList) | ForEach-Object { ConvertTo-Arg $_ }) -join ' '
    $psi.WorkingDirectory = $WorkDir
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $psi.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    foreach ($key in $Env.Keys) {
        if ($null -eq $Env[$key]) { $psi.EnvironmentVariables.Remove($key) }
        else { $psi.EnvironmentVariables[$key] = [string]$Env[$key] }
    }
    $log = $null
    $logPath = $null
    if ($LogName) {
        New-Item -ItemType Directory -Force -Path $logDir -ErrorAction Stop | Out-Null
        $logPath = Join-Path $logDir ('{0:yyyy-MM-dd_HH-mm-ss}_{1}.log' -f (Get-Date), $LogName)
        $log = [IO.StreamWriter]::new($logPath, $false, [Text.UTF8Encoding]::new($false))
        $log.WriteLine("> $($command.Path) $($psi.Arguments)")
        $log.WriteLine("  in $WorkDir")
        $log.WriteLine('')
    }
    try { [Console]::CursorVisible = $false } catch {}
    $proc = [Diagnostics.Process]::Start($psi)
    $readers = @($proc.StandardOutput, $proc.StandardError)
    $buffers = @([char[]]::new(8192), [char[]]::new(8192))
    $carry = @('', '')
    $open = @($true, $true)
    $tasks = @($readers[0].ReadAsync($buffers[0], 0, 8192), $readers[1].ReadAsync($buffers[1], 0, 8192))
    $state = New-LiveState $Extra
    $tail = [Collections.Generic.List[string]]::new()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $lastDraw = -1000
    $exitClock = $null
    try {
        while ($open[0] -or $open[1]) {
            # A program left running in the background (a compiler cache) can
            # keep the output open: 3 s after the exit, stop waiting for it.
            if ($proc.HasExited) {
                if (-not $exitClock) { $exitClock = [Diagnostics.Stopwatch]::StartNew() }
                elseif ($exitClock.ElapsedMilliseconds -gt 3000) { break }
            }
            $waiting = [Collections.Generic.List[Threading.Tasks.Task]]::new()
            for ($i = 0; $i -lt 2; $i++) { if ($open[$i]) { $waiting.Add($tasks[$i]) } }
            [void][Threading.Tasks.Task]::WaitAny($waiting.ToArray(), 40)
            $state.Now = $clock.Elapsed
            for ($i = 0; $i -lt 2; $i++) {
                if (-not $open[$i] -or -not $tasks[$i].IsCompleted) { continue }
                $n = $tasks[$i].Result
                $chunk = if ($n -gt 0) { [string]::new($buffers[$i], 0, $n) } else { "`n" }
                if ($log -and $n -gt 0) { $log.Write($chunk) }
                $pieces = ($carry[$i] + $chunk) -split "[`r`n]"
                $carry[$i] = $pieces[-1]
                for ($j = 0; $j -lt $pieces.Count - 1; $j++) {
                    $line = $pieces[$j]
                    if (-not $line.Trim()) { continue }
                    & $Parse $line $state
                    if ($line -notmatch '^\s*Building \[') {
                        $tail.Add($line)
                        if ($tail.Count -gt 400) { $tail.RemoveAt(0) }
                    }
                }
                if ($carry[$i].Trim()) { & $Parse $carry[$i] $state }
                if ($n -gt 0) { $tasks[$i] = $readers[$i].ReadAsync($buffers[$i], 0, 8192) }
                else { $open[$i] = $false }
            }
            # About 12 frames a second; the animations follow the clock.
            if ($clock.ElapsedMilliseconds - $lastDraw -ge 80) {
                Show-Live $Label $state $clock.Elapsed ([int]($clock.ElapsedMilliseconds / 80))
                $lastDraw = $clock.ElapsedMilliseconds
            }
        }
        $proc.WaitForExit()
    } finally {
        if ($log) {
            $log.WriteLine('')
            $log.WriteLine("< exit code $(if ($proc.HasExited) { $proc.ExitCode } else { '?' }), $(Format-Clock $clock.Elapsed)")
            $log.Dispose()
        }
        Clear-Live
        try { [Console]::CursorVisible = $true } catch {}
        Reset-Title
    }
    [pscustomobject]@{ Code = $proc.ExitCode; Elapsed = $clock.Elapsed; Tail = $tail.ToArray(); Log = $logPath; State = $state }
}
function Stop-Step([string]$What, $Result) {
    $ctx.Tail = $Result.Tail
    $ctx.Log = $Result.Log
    throw "$What failed (exit code $($Result.Code))."
}
function Read-Timings {
    $timings = @{}
    foreach ($line in @(Get-Content -LiteralPath $timingsPath -ErrorAction SilentlyContinue)) {
        if ($line -match '^(\w+)=(\d+)$') { $timings[$Matches[1]] = [int]$Matches[2] }
    }
    $timings
}
function Save-Timings([hashtable]$Timings) {
    $lines = foreach ($key in $Timings.Keys) { "$key=$($Timings[$key])" }
    Set-Content -LiteralPath $timingsPath -Value $lines -Encoding ASCII -ErrorAction SilentlyContinue
}

# --- Tools on the PC -----------------------------------------------------------
function Test-Tool([string]$Name) {
    [bool](Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue)
}
# What winget just installed is only in the PATH of new windows: add what is
# missing here, without removing anything.
function Update-SessionPath {
    $registry = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
        [Environment]::GetEnvironmentVariable('Path', 'User')
    $known = @(
        (Join-Path $env:USERPROFILE '.cargo\bin')
        (Join-Path $env:ProgramFiles 'Git\cmd')
        (Join-Path $env:ProgramFiles 'CMake\bin')
    )
    $current = @($env:Path -split ';')
    foreach ($dir in @($registry -split ';') + $known) {
        if ($dir -and ($current -notcontains $dir) -and (Test-Path -LiteralPath $dir)) {
            $env:Path += ";$dir"
            $current += $dir
        }
    }
}
function Get-Msvc {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { return $null }
    & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property displayName |
        Select-Object -First 1
}
# The build tools and their winget packages (the same as aurora-tools' repair).
function Get-Tools {
    $git = if (Test-Tool git) { "$(git --version 2>$null)" -replace '^git version\s+', '' -replace '\.windows.*$', '' }
    $rust = if (Test-Tool rustup) { "$(rustup --version 2>$null)" -replace '^rustup\s+(\S+).*$', 'rustup $1' }
    $cmake = if (Test-Tool cmake) { "$(cmake --version 2>$null | Select-Object -First 1)" -replace '^cmake version\s+', '' }
    @(
        [pscustomobject]@{ Key = 'git'; Label = 'Git'; Version = $git; Id = 'Git.Git'; Extra = @('--scope', 'machine'); Needed = $true; Note = '' }
        [pscustomobject]@{
            Key = 'msvc'; Label = 'C++ tools'; Version = (Get-Msvc); Id = 'Microsoft.VisualStudio.BuildTools'
            Extra = @('--override', '--passive --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
            Needed = $true; Note = 'several GB, 10 to 30 min'
        }
        [pscustomobject]@{ Key = 'rust'; Label = 'Rust'; Version = $rust; Id = 'Rustlang.Rustup'; Extra = @(); Needed = $true; Note = '' }
        [pscustomobject]@{ Key = 'cmake'; Label = 'CMake'; Version = $cmake; Id = 'Kitware.CMake'; Extra = @(); Needed = $false; Note = 'for VR' }
    )
}
function Show-Tool($Tool) {
    if ($Tool.Version) { Show-Row 'ok' $Tool.Label $Tool.Version; return }
    $text = 'to install'
    if ($Tool.Note) { $text += " $($G.mid) $($Tool.Note)" }
    if ($Tool.Needed) { Show-Row 'ko' $Tool.Label $text 'warn' }
    else { Show-Row 'warn' $Tool.Label $text 'warn' }
}

# --- The installed viewer --------------------------------------------------------
function Test-ViewerRunning {
    $prefix = $dest + '\'
    [bool](Get-Process -Name aurora-viewer -ErrorAction SilentlyContinue | Where-Object {
            $_.Path -and $_.Path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
        })
}
function Set-Shortcut {
    $exe = Join-Path $viewerDir $exeName
    if (-not (Test-Path -LiteralPath $exe)) { return $false }
    try {
        $shell = New-Object -ComObject WScript.Shell
        $link = $shell.CreateShortcut($shortcutPath)
        $link.TargetPath = $exe
        $link.WorkingDirectory = $viewerDir
        $link.IconLocation = "$exe,0"
        $link.Description = 'Aurora Viewer with NVIDIA DLSS'
        $link.Save()
        if (Test-Path -LiteralPath $oldShortcutPath) { Remove-Item -LiteralPath $oldShortcutPath -Force -ErrorAction SilentlyContinue }
        return $true
    } catch {
        return $false
    }
}
function Invoke-Retry([string]$What, [scriptblock]$Action) {
    for ($try = 1; ; $try++) {
        try { & $Action; return }
        catch {
            if ($try -ge 5) { throw "${What}: $($_.Exception.Message)" }
            Start-Sleep -Seconds 2
        }
    }
}

# --- Short paths -----------------------------------------------------------------
# A build's longest path is about 155 characters under cache\release\ (an
# MSBuild log of the OpenXR loader): past 96 characters for that start, the
# build runs through a virtual drive. Its letter is kept from one run to the
# next: a new letter would rebuild everything.
function Mount-ShortPath {
    $map = @{}
    foreach ($line in @(subst.exe 2>$null)) {
        if ("$line" -match '^([A-Za-z]):\\: => (.+)$') { $map[$Matches[1].ToUpper()] = $Matches[2].TrimEnd('\') }
    }
    foreach ($letter in @($map.Keys)) {
        if ($map[$letter] -ieq $buildRoot) { return "$($letter):" }
    }
    $used = @([IO.DriveInfo]::GetDrives() | ForEach-Object { $_.Name.Substring(0, 1).ToUpper() }) + @($map.Keys)
    $preferred = ''
    if (Test-Path -LiteralPath $driveFile) { $preferred = "$(Get-Content -LiteralPath $driveFile -TotalCount 1)".Trim().ToUpper() }
    foreach ($letter in @($preferred) + @('Z', 'Y', 'X', 'W', 'V', 'U', 'T', 'S', 'R', 'Q', 'P', 'O', 'N', 'M', 'L', 'K', 'J', 'I', 'H', 'G')) {
        if ($letter -notmatch '^[G-Z]$' -or $used -contains $letter) { continue }
        subst.exe "$($letter):" $buildRoot | Out-Null
        if ($LASTEXITCODE -eq 0) {
            Set-Content -LiteralPath $driveFile -Value $letter -ErrorAction SilentlyContinue
            return "$($letter):"
        }
    }
    throw 'No free drive letter to shorten the build paths.'
}
function Dismount-ShortPath {
    if ($ctx.Drive) {
        subst.exe $ctx.Drive /D 2>$null | Out-Null
        $ctx.Drive = $null
    }
}

# --- Endings ---------------------------------------------------------------------
# What is being built, on the version's page and again on the build's.
function Show-News {
    if ($ctx.NewCount -le 0) { return }
    Show-Row '' 'New' "$($ctx.NewCount) commit(s) since yours" 'ink'
    foreach ($line in $ctx.News) { Show-Item $line }
    if ($ctx.NewCount -gt $ctx.News.Count) { Show-Note "$($G.ell) and $($ctx.NewCount - $ctx.News.Count) more" }
}
# The last page: every step ticked.
function Show-Done([TimeSpan]$Elapsed, [string]$Version, [string]$Ref, [bool]$HadViewer, [bool]$DlssFiles) {
    Enter-Step ($ctx.Steps.Count + 1)
    $ctx.Summary = @("   $($G.ok) ", 'ok', "Aurora Viewer $Version installed", 'strong',
        " $($G.mid) $Ref $($G.mid) $(Format-Human $Elapsed)", 'muted')
    Show-Card 'ok' $G.ok 'ok' "  Done in $(Format-Human $Elapsed)" 'strong'
    Show-Card 'ok' "   Aurora $Version $($G.mid) $Ref $($G.mid) DLSS" 'muted'
    Show-Card 'ok'
    $start = if ($Demo -or (Test-Path -LiteralPath $shortcutPath)) { $shortcutName } else { "viewer\$exeName" }
    Show-Card 'ok' '   Start      ' 'dim' $start 'ink'
    if ($HadViewer) { Show-Card 'ok' '   Before     ' 'dim' "$previousName\$exeName" 'ink' }
    if ($DlssFiles) {
        Show-Card 'ok' '   DLSS       ' 'dim' 'NVIDIA files already installed' 'ink'
    } else {
        Show-Card 'ok' '   DLSS       ' 'dim' 'install it from the viewer:' 'warn'
        Show-Card 'ok' '              ' 'dim' 'Preferences > Graphics > Image > Anti-aliasing' 'warn'
        Show-Card 'ok' '              ' 'dim' '= NVIDIA DLSS, then "Install NVIDIA DLSS"' 'warn'
    }
    Write-NewLine
    Out-Line '   ! ' 'warn' 'If the viewer offers an update: decline it (it has no DLSS).' 'ink'
    Out-Line '     Run this .bat again instead.' 'dim'
}
# The failure's page: the step that failed is crossed out in the breadcrumb.
function Show-Failure([string]$Message) {
    $ctx.Failed = $true
    $where = Get-StepTitle
    Set-Title $(if ($where) { "$where - stopped" } else { 'stopped' })
    Show-Header
    $ctx.Summary = @("   $($G.ko) ", 'err', 'Aurora Viewer: stopped. ', 'strong', $Message, 'ink')
    if ($ctx.Log) { $ctx.Summary += @("  Log: $($ctx.Log)", 'dim') }
    $lines = @(Split-Text $Message ((Get-Width) - 12))
    Show-Card 'err' $G.ko 'err' '  Stopped' 'strong'
    foreach ($part in $lines) { Show-Card 'err' "   $part" 'ink' }
    $tail = @($ctx.Tail)
    if ($tail.Count -gt 0) {
        # The compiler's errors, otherwise the last lines, as many as the
        # window holds under the rest of the page.
        $height = 30
        try { $height = [Console]::WindowHeight } catch {}
        $room = [math]::Max(5, $height - 14 - $lines.Count)
        $picked = [Collections.Generic.List[string]]::new()
        for ($i = 0; $i -lt $tail.Count -and $picked.Count -lt $room; $i++) {
            if ($tail[$i] -match '^\s*error') {
                $end = [math]::Min($tail.Count, $i + 6)
                for ($j = $i; $j -lt $end -and $picked.Count -lt $room; $j++) { $picked.Add($tail[$j]) }
                $i = $end - 1
            }
        }
        if ($picked.Count -eq 0) { $tail | Select-Object -Last ([math]::Min(12, $room)) | ForEach-Object { $picked.Add($_) } }
        Write-NewLine
        foreach ($line in $picked) { Out-Line ('     ' + (Format-Fit $line ((Get-Width) - 6))) 'dim' }
    }
    if ($ctx.Log) {
        Write-NewLine
        Show-Row '' 'Log' (Format-PathFit $ctx.Log (Get-ValueWidth)) 'dim'
    }
    Set-Taskbar 2 100
}
function Wait-Close([bool]$CanLaunch) {
    Write-NewLine
    if ($CanLaunch) {
        Out-Line '   ' 'ink' (Format-Key 'Enter') 'key' '  Start Aurora      ' 'ink' (Format-Key 'Esc') 'key' '  Close' 'muted'
    } else {
        Out-Line '   ' 'ink' (Format-Key 'any key') 'key' '  Close' 'muted'
    }
    try {
        $Host.UI.RawUI.FlushInputBuffer()
        $key = $Host.UI.RawUI.ReadKey('NoEcho,IncludeKeyDown')
    } catch {
        Read-Host | Out-Null
        $key = $null
    }
    Set-Taskbar 0 0
    if ($CanLaunch -and -not $Demo -and $key -and $key.VirtualKeyCode -eq 13) {
        Start-Process -FilePath (Join-Path $viewerDir $exeName) -WorkingDirectory ([WildcardPattern]::Escape($viewerDir))
    }
}

# --- The update ------------------------------------------------------------------
# This .bat deletes and replaces these folders: one it does not know as its
# own is someone else's, and stops it.
function Assert-OwnFolders {
    foreach ($dir in $buildRoot, $viewerDir, $previousDir, $newDir, $oldDir) {
        if (-not (Test-Path -LiteralPath $dir)) { continue }
        if (Test-Path -LiteralPath $dir -PathType Container) {
            if (-not (Get-ChildItem -LiteralPath $dir -Force -ErrorAction Stop | Select-Object -First 1)) { continue }
            if ($dir -eq $buildRoot) {
                # (the lock is always empty: the first file made, the last deleted)
                $lock = Get-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
                if ($lock -and $lock.Length -eq 0) { continue }
            } elseif ((Test-Path -LiteralPath (Join-Path $dir $exeName)) -or
                (Test-Path -LiteralPath (Join-Path $dir 'aurora-install.json'))) { continue }
        }
        throw "$dir is there already, and this .bat does not know it as its own. If it is left from a run of this .bat that was cut short, delete it yourself. Otherwise put the .bat in a new folder (for example an ""Aurora DLSS"" folder on the Desktop), then run it from there."
    }
}
# Deletes a viewer folder, what Assert-OwnFolders knows it by last: one that
# could only be deleted in part is still this .bat's own at the next run.
function Remove-Viewer([string]$Dir) {
    if (-not (Get-Item -LiteralPath $Dir -Force -ErrorAction Stop).LinkType) {
        @(Get-ChildItem -LiteralPath $Dir -Force -ErrorAction Stop) | Where-Object { $exeName, 'aurora-install.json' -notcontains $_.Name } |
            ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force -ErrorAction Stop }
    }
    Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction Stop
}
# The version before, set aside as viewer-update-old, becomes the backup.
function Save-Backup {
    if (Test-Path -LiteralPath $previousDir) {
        # (without its exe it is no version before: the backup stays)
        if (-not (Test-Path -LiteralPath (Join-Path $oldDir $exeName))) {
            Invoke-Retry 'Deleting an incomplete viewer' { Remove-Viewer $oldDir }
            return
        }
        Invoke-Retry 'Deleting the old backup' { Remove-Viewer $previousDir }
    }
    Invoke-Retry 'Keeping the version before' { Rename-Item -LiteralPath $oldDir -NewName $previousName -ErrorAction Stop }
}
# An install cut short between two names is undone or finished.
function Complete-Swap {
    if (-not (Test-Path -LiteralPath $oldDir)) { return }
    # (an empty folder is no version before: the backup stays)
    if (-not (Get-ChildItem -LiteralPath $oldDir -Force)) { Remove-Item -LiteralPath $oldDir -Force -ErrorAction Stop; return }
    # (nor is an empty one the new version)
    if ((Test-Path -LiteralPath $viewerDir) -and -not (Get-ChildItem -LiteralPath $viewerDir -Force)) { Remove-Item -LiteralPath $viewerDir -Force -ErrorAction Stop }
    if (Test-Path -LiteralPath $viewerDir) { Save-Backup; return }
    Invoke-Retry 'Putting the installed version back' { Rename-Item -LiteralPath $oldDir -NewName 'viewer' -ErrorAction Stop }
}
# The places of the viewer cargo builds: a Cargo configuration that names a
# target puts it one folder deeper.
function Get-BuiltExe {
    $dirs = @($cacheDir) + @(Get-ChildItem -LiteralPath $cacheDir -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    $dirs | ForEach-Object { Join-Path $_ "release\$exeName" } | Where-Object { Test-Path -LiteralPath $_ }
}
function Invoke-Update {
    $total = [Diagnostics.Stopwatch]::StartNew()
    if ($Clean) { $ctx.Steps = @() }
    elseif ($Check) { $ctx.Steps = @('Tools', 'Version') }
    Enter-Step 1
    Update-SessionPath
    Show-Row '' 'Folder' (Format-PathFit $dest (Get-ValueWidth))

    # The viewer installs next to the .bat: not loose on the Desktop.
    $userDirs = @(
        $env:USERPROFILE
        [Environment]::GetFolderPath('Desktop')
        [Environment]::GetFolderPath('MyDocuments')
        (Join-Path $env:USERPROFILE 'Desktop')
        (Join-Path $env:USERPROFILE 'Downloads')
        $env:OneDrive
    ) | Where-Object { $_ } | ForEach-Object { $_.TrimEnd('\') }
    if ((@($userDirs) -contains $dest) -or ([IO.Path]::GetPathRoot($dest + '\').TrimEnd('\') -eq $dest)) {
        throw "This .bat is directly in $dest. Put it in a folder of its own (for example an ""Aurora DLSS"" folder on the Desktop), then run it from there."
    }
    # Nor inside a copy of the repository (its scripts folder): 20 GB of
    # build next to the code.
    for ($dir = $dest; $dir; $dir = [IO.Path]::GetDirectoryName($dir)) {
        if (Test-Path -LiteralPath (Join-Path $dir '.git')) {
            throw "This .bat is inside a Git repository ($dir). Copy it into a folder of its own (for example an ""Aurora DLSS"" folder on the Desktop), then run it from there."
        }
    }

    Assert-OwnFolders
    # Git works in the source folder only: not in the folder these variables
    # name, nor in a repository further up.
    $env:GIT_DIR = $env:GIT_WORK_TREE = $env:GIT_INDEX_FILE = $null
    $env:GIT_CEILING_DIRECTORIES = $buildRoot
    New-Item -ItemType Directory -Force -Path $buildRoot -ErrorAction Stop | Out-Null
    # One update at a time (the build folder is shared).
    try {
        $ctx.Lock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    } catch {
        throw 'Another update is already running on this PC: wait for it to finish, then run this again.'
    }
    $readme = Join-Path $buildRoot 'README.txt'
    if (-not (Test-Path -LiteralPath $readme)) {
        [IO.File]::WriteAllText($readme, ($readmeText -replace "`r?`n", "`r`n"), [Text.UTF8Encoding]::new($false))
    }

    if ($Clean) {
        Write-NewLine
        if ((Get-Item -LiteralPath $buildRoot -Force).LinkType) { throw "$buildRoot is a link: delete it and the folder it leads to yourself." }
        # The path in a variable, inside quotes: cmd would cut it at an "&" and
        # delete another folder. The lock, held open, outlives the rest: a
        # deletion cut short can be run again. \\?\ for paths over 260 characters.
        $path = if ($buildRoot.StartsWith('\\')) { $buildRoot } else { "\\?\$buildRoot" }
        [void](Invoke-Live 'Deleting' 'cmd' @('/d', '/v:off', '/c', 'rd', '/s', '/q', '%AURORA_BUILD%') -Env @{ AURORA_BUILD = $path })
        $ctx.Lock.Dispose()
        $ctx.Lock = $null
        if (-not (Get-ChildItem -LiteralPath $buildRoot -Force | Where-Object { $_.Name -ne 'run.lock' })) {
            Remove-Item -LiteralPath $buildRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path -LiteralPath $buildRoot) { throw "$buildRoot could not be deleted entirely (a file still open?)." }
        Write-NewLine
        Show-Card 'ok' $G.ok 'ok' '  Build folder deleted' 'strong'
        Show-Card 'ok' '   The viewer is untouched; the next update rebuilds everything.' 'muted'
        Set-Title 'build folder deleted'
        $ctx.Summary = @("   $($G.ok) ", 'ok', 'Aurora Viewer: build folder deleted.', 'strong')
        $ctx.CanLaunch = $true
        return
    }
    if (-not $Check -and $buildRoot.StartsWith('\\')) { throw 'This .bat is in a network folder: put it in a folder of this PC.' }
    if (-not $Check) { Complete-Swap }

    # Stable or Dev: asked unless given (-Stable, -Dev); -Check looks at the
    # version installed.
    $ctx.Channel = if ($AskedChannel) { $AskedChannel }
    elseif ($Check) { Get-InstalledChannel }
    else { Read-Channel (Get-InstalledChannel) }
    # The page again, the version chosen in its header.
    Enter-Step 1
    Show-Row '' 'Folder' (Format-PathFit $dest (Get-ValueWidth))
    if ($inOneDrive) {
        Show-Row '' 'Build' (Format-PathFit $buildRoot (Get-ValueWidth))
        Show-Note 'OneDrive folder: the build stays out of the cloud.'
    }
    Show-Row '' 'Version' $(if ($ctx.Channel -eq 'dev') { 'Dev: main, can be unstable' } else { 'Stable: the latest release' }) 'ink'

    # --- 1. Tools ----------------------------------------------------------
    Write-NewLine
    $tools = @(Get-Tools)
    foreach ($tool in $tools) { Show-Tool $tool }
    $missing = @($tools | Where-Object { -not $_.Version })
    if ($missing.Count -gt 0) {
        if ($Check) {
            Show-Note 'Double-click the .bat to install them.'
            if (-not (Test-Tool git)) { return }
        } else {
            if (-not (Test-Tool winget)) {
                throw 'winget (the Windows package manager) is missing: install these tools by hand, then run this again.'
            }
            Write-NewLine
            Show-Note 'Installed with winget, from their publishers. Windows will ask for your permission for some. Answering yes also accepts their licences.'
            if (-not (Confirm-Yes 'Install them now?')) {
                throw 'Nothing was installed: these tools are needed to build the viewer.'
            }
            Write-NewLine
            foreach ($tool in $missing) {
                $wingetArgs = @('install', '--id', $tool.Id, '--exact', '--source', 'winget',
                    '--accept-package-agreements', '--accept-source-agreements') + @($tool.Extra)
                [void](Invoke-Live $tool.Label 'winget' $wingetArgs -LogName "install-$($tool.Key)" -Parse $wingetParse)
                Update-SessionPath
                Show-Tool (@(Get-Tools) | Where-Object { $_.Key -eq $tool.Key })
            }
            $still = @(Get-Tools | Where-Object { -not $_.Version -and $_.Needed })
            if ($still.Count -gt 0) {
                throw "Still not found: $(($still | ForEach-Object { $_.Label }) -join ', '). Close this window and run the .bat again; if it persists, install it by hand. The details are in $logDir."
            }
        }
    }

    # --- 2. Version --------------------------------------------------------
    Enter-Step 2
    if ($ctx.Channel -eq 'dev') {
        $remote = "$(git ls-remote $repoUrl refs/heads/main 2>$null)"
        if ($LASTEXITCODE -ne 0 -or -not ($remote -match '^([0-9a-f]{40})\s')) {
            throw 'Could not read main on GitHub (internet connection?).'
        }
        $sha = $Matches[1]
        $ref = "main $($sha.Substring(0, 9))"
    } else {
        $release = Get-LatestRelease
        if (-not $release) { throw 'Could not read the releases on GitHub (internet connection?).' }
        $sha = $release.Sha
        $ref = $release.Tag
    }
    # (a download cut short, or half deleted, starts again, and a link to a
    # copy of yours is not touched. Git would write and delete through a linked
    # folder inside: that source starts again too. \\?\ as for -Clean.)
    $scanDir = if ($srcDir.StartsWith('\\')) { $srcDir } else { "\\?\$srcDir" }
    $haveSources = -not (Get-Item -LiteralPath $srcDir -Force -ErrorAction SilentlyContinue).LinkType -and
        (Test-Path -LiteralPath (Join-Path $srcDir '.git')) -and
        ("$(git -C $srcDir config --get remote.origin.url 2>$null)" -eq $repoUrl) -and
        -not (Get-ChildItem -LiteralPath $scanDir -Recurse -Force -Attributes Directory+ReparsePoint -ErrorAction Stop |
                Where-Object { $_.LinkType } | Select-Object -First 1)
    $subject = ''
    $date = ''
    if ($haveSources) {
        $r = Invoke-Live 'Checking' 'git' @('-C', $srcDir, 'fetch', '--progress', 'origin', 'main', '--tags') -LogName 'git-fetch' -Parse $gitParse
        if ($r.Code -ne 0) { Stop-Step 'Reading GitHub' $r }
        $info = "$(git -C $srcDir log -1 --date=format:'%Y-%m-%d %H:%M' --format='%cd|%s' $sha 2>$null)"
        if ($info -match '^([^|]*)\|(.*)$') { $date = $Matches[1]; $subject = $Matches[2] }
    }

    $installedSha = $null
    $installedVersion = $null
    $hasDlss = $false
    $installed = Test-Path -LiteralPath (Join-Path $viewerDir $exeName)
    $notesPath = Join-Path $viewerDir 'version.txt'
    if ($installed -and (Test-Path -LiteralPath $notesPath)) {
        $notes = @(Get-Content -LiteralPath $notesPath -Encoding UTF8)
        $installedVersion = "$($notes | Select-Object -First 1)" -replace '^Aurora Viewer ', ''
        foreach ($line in $notes) {
            if ($line -match '^commit: ([0-9a-f]{40})$') { $installedSha = $Matches[1] }
        }
        $hasDlss = [bool]($notes -match '^features:.*\bdlss\b')
    }

    if ($installedVersion) {
        Show-Row '' 'Installed' $installedVersion 'ink'
        $commit = if ($installedSha) { $installedSha.Substring(0, 9) } else { 'unknown commit' }
        $what = if ($hasDlss) { 'DLSS' } else { 'NO DLSS' }
        Show-Note "$commit $($G.mid) $what"
    } elseif ($installed) {
        Show-Row '' 'Installed' 'unknown version' 'warn'
    } elseif (Test-Path -LiteralPath $oldDir) {
        Show-Row '' 'Installed' 'an install was cut short: an update puts the viewer back first' 'warn'
    } else {
        Show-Row '' 'Installed' 'nothing yet' 'dim'
    }
    $github = $ref
    if ($date) { $github += " $($G.mid) $date" }
    Show-Row '' 'On GitHub' $github 'ink'
    if ($subject) { Show-Note $subject }
    $ctx.Target = $github

    if ($haveSources -and $installedSha -and $installedSha -ne $sha) {
        $count = "$(git -C $srcDir rev-list --count "$installedSha..$sha" 2>$null)".Trim()
        if ($LASTEXITCODE -eq 0 -and $count -match '^\d+$' -and [int]$count -gt 0) {
            $ctx.NewCount = [int]$count
            $ctx.News = @(git -C $srcDir log --format='%s' -n 8 "$installedSha..$sha" 2>$null)
            Show-News
        } else {
            # Dev to Stable: the release is older than the viewer installed.
            git -C $srcDir merge-base --is-ancestor $sha $installedSha 2>$null
            if ($LASTEXITCODE -eq 0) { Show-Note 'Older than the version installed: back to the latest release.' 'warn' }
        }
    }

    $upToDate = ($installedSha -eq $sha) -and $hasDlss
    # The same commit, from Dev to Stable: one built before its release was
    # tagged has not the release's version. From there on, the other channel.
    if ($upToDate -and $ctx.Channel -ne (Get-InstalledChannel)) {
        if ($ctx.Channel -eq 'stable' -and $installedVersion -ne $ref.Substring(1)) { $upToDate = $false }
        elseif (-not $Check -and -not $Force) {
            @($notes | Where-Object { $_ -notmatch '^channel: ' }) + "channel: $($ctx.Channel)" |
                Set-Content -LiteralPath $notesPath -Encoding UTF8
        }
    }
    if ($Check -or ($upToDate -and -not $Force)) {
        $ctx.CanLaunch = $installed
        if ($installed -and -not $Check) { [void](Set-Shortcut) }
        Write-NewLine
        if ($upToDate) {
            Show-Card 'ok' $G.ok 'ok' '  Up to date' 'strong' "  $($G.mid)  nothing to do" 'muted'
            Set-Title 'up to date'
            $ctx.Summary = @("   $($G.ok) ", 'ok', 'Aurora Viewer is up to date', 'strong', " $($G.mid) $github", 'muted')
        } else {
            Show-Card 'warn' '!' 'warn' '  An update is available' 'strong' "  $($G.mid)  double-click the .bat" 'muted'
            Set-Title 'update available'
            $ctx.Summary = @('   ! ', 'warn', 'Aurora Viewer: an update is available', 'strong', " $($G.mid) $github", 'muted')
        }
        return
    }

    # --- 3. Source ---------------------------------------------------------
    Enter-Step 3
    if (-not $haveSources) {
        if (Test-Path -LiteralPath $srcDir) { Remove-Item -LiteralPath $srcDir -Recurse -Force -ErrorAction Stop }
        # Without the old versions of the files, but with the history: the
        # viewer's version number comes from git describe.
        $r = Invoke-Live 'Downloading' 'git' @('clone', '--progress', '--origin', 'origin', '--filter=blob:none', '--no-checkout',
            '-c', 'core.longpaths=true', $repoUrl, $srcDir) -LogName 'git-clone' -Parse $gitParse
        if ($r.Code -ne 0) { Stop-Step 'Downloading the source' $r }
    }
    $r = Invoke-Live 'Files' 'git' @('-C', $srcDir, 'checkout', '--progress', '--detach', '--force', $sha) -LogName 'git-checkout' -Parse $gitParse
    if ($r.Code -ne 0) { Stop-Step 'Setting up the source' $r }
    git -C $srcDir clean -fdx --quiet 2>$null
    Show-Row 'ok' 'Source' $ref 'ink'
    # A first download had no date to show yet.
    $info = "$(git -C $srcDir log -1 --date=format:'%Y-%m-%d %H:%M' --format='%cd' $sha 2>$null)".Trim()
    if ($info) { $ctx.Target = "$ref $($G.mid) $info" }

    # --- 4. Build ----------------------------------------------------------
    Enter-Step 4
    $gpus = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object { $_.Name } | Where-Object { $_ })
    $nvidia = $gpus | Where-Object { $_ -match 'NVIDIA' } | Select-Object -First 1
    if ($nvidia) { Show-Row 'ok' 'Graphics' $nvidia }
    else { Show-Row 'warn' 'Graphics' "$($gpus -join ', ') $($G.mid) no DLSS, FSR instead" 'warn' }
    $computer = Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue
    $ramGB = if ($computer) { [int][math]::Round($computer.TotalPhysicalMemory / 1GB) } else { 0 }
    if ($ramGB -ge 16) { Show-Row 'ok' 'Memory' "$ramGB GB" }
    elseif ($ramGB -gt 0) { Show-Row 'warn' 'Memory' "$ramGB GB $($G.mid) close games and browsers while it builds" 'warn' }
    $firstBuild = -not (Test-Path -LiteralPath (Join-Path $cacheDir 'release'))
    $drive = New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($buildRoot))
    $freeGB = [int][math]::Floor($drive.AvailableFreeSpace / 1GB)
    $driveName = $drive.Name.TrimEnd('\')
    if ($firstBuild -and $freeGB -lt 25) {
        Show-Row 'warn' 'Disk' "$freeGB GB free on $driveName $($G.mid) the first build takes 15 to 25" 'warn'
        if (-not (Confirm-Yes 'Carry on anyway?')) { throw 'Stopped: free some space, then run this again.' }
    } else {
        Show-Row 'ok' 'Disk' "$freeGB GB free on $driveName"
    }

    # The Rust version the project asks for (rust-toolchain.toml).
    $channel = $null
    foreach ($line in @(Get-Content -LiteralPath (Join-Path $srcDir 'rust-toolchain.toml') -ErrorAction SilentlyContinue)) {
        if ($line -match '^\s*channel\s*=\s*"([^"]+)"') { $channel = $Matches[1] }
    }
    $haveChannel = $channel -and (@(rustup toolchain list 2>$null) -match "^$([regex]::Escape($channel))-")
    if (-not $haveChannel) {
        $r = Invoke-Live "Rust $channel" 'rustup' @('toolchain', 'install', '--profile', 'minimal', '--no-self-update') -WorkDir $srcDir -LogName 'rust'
        if ($r.Code -ne 0) { Show-Row 'warn' 'Rust' "$channel $($G.mid) cargo will install it itself" 'warn' }
    }
    if ($channel -and ($haveChannel -or $r.Code -eq 0)) { Show-Row 'ok' 'Rust' $channel }

    $work = $srcDir
    $target = $cacheDir
    if (((Join-Path $cacheDir 'release').Length + 1) -gt 96) {
        $ctx.Drive = Mount-ShortPath
        $work = "$($ctx.Drive)\source"
        $target = "$($ctx.Drive)\cache"
        Show-Row 'ok' 'Paths' "drive $($ctx.Drive) while it builds"
    }

    # The OpenXR loader built in, like the published exe (needs CMake).
    if (Test-Tool cmake) {
        $featureArgs = 'xr-static-loader,aurora-viewer/dlss'
        $featureText = 'xr-static-loader, dlss'
    } else {
        Show-Row 'warn' 'VR' 'no CMake: VR will need an openxr_loader.dll' 'warn'
        $featureArgs = 'aurora-viewer/dlss'
        $featureText = 'dlss'
    }
    $timings = Read-Timings
    $duration = if ($firstBuild) { '20 min to 1 h the first time' }
    elseif ($timings.total) { "about $(Format-Human ([TimeSpan]::FromSeconds($timings.total))) last time" }
    else { 'usually 10 to 20 min' }
    # How much of the bar the crates fill before aurora-viewer: from the last
    # build, else a guess (the other crates are cached after the first build).
    if ($timings.total -gt 0 -and $timings.final -gt 0) {
        $crateShare = [math]::Min(0.9, [math]::Max(0.05, ($timings.total - $timings.final) / $timings.total))
        $guessFinal = $timings.final
    } elseif ($firstBuild) {
        $crateShare = 0.5
        $guessFinal = 900
    } else {
        $crateShare = 0.1
        $guessFinal = 600
    }
    # What is being built: the longest page, time to read it.
    Write-NewLine
    Show-Row '' 'Version' $ctx.Target 'ink'
    Show-News
    Write-NewLine
    Show-Note "$duration; the installed viewer stays usable."
    Write-NewLine
    # The old ones go first: the one there afterwards is this build's.
    Get-BuiltExe | ForEach-Object { Remove-Item -LiteralPath $_ -Force -ErrorAction Stop }
    $cargoEnv = @{
        CARGO_TARGET_DIR = $target
        CARGO_TERM_PROGRESS_WHEN = 'always'
        CARGO_TERM_PROGRESS_WIDTH = '120'
        CARGO_TERM_COLOR = 'never'
        # The version comes from this checkout's Git (0.9.x on a release,
        # 0.9.x+N.g<commit> on main).
        AURORA_VERSION_TAG = $null
    }
    $r = Invoke-Live 'Building' 'cargo' @('build', '--release', '--locked', '-p', 'aurora-viewer', '--features', $featureArgs) `
        -WorkDir $work -LogName 'build' -Parse $cargoParse -Env $cargoEnv `
        -Extra @{ LastFinal = [int]$timings.final; CrateShare = $crateShare; GuessFinal = $guessFinal }
    Dismount-ShortPath
    if ($r.Code -ne 0) {
        $ctx.Tail = $r.Tail
        $ctx.Log = $r.Log
        throw 'The build failed: the installed viewer was not touched.'
    }
    $timings.total = [int]$r.Elapsed.TotalSeconds
    if ($r.State.Final) { $timings.final = [int]($r.Elapsed - $r.State.FinalAt).TotalSeconds }
    Save-Timings $timings

    # --- 5. Install --------------------------------------------------------
    Enter-Step 5
    Show-Row 'ok' 'Built' "in $(Format-Human $r.Elapsed)" 'ink'
    $builtExe = Get-BuiltExe | Select-Object -First 1
    if (-not $builtExe) { throw 'The build left no viewer: the installed viewer was not touched.' }
    # (in English, whatever the system's language)
    $reported = (& $builtExe --version --language=en | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not ($reported -match '^Aurora Viewer (\S+)$')) {
        throw "The built viewer gave no valid version ('$reported'): the installed viewer was not touched."
    }
    $newVersion = $Matches[1]

    # The package: the same files as the published release, plus dlss-setup.ps1.
    if (Test-Path -LiteralPath $packageDir) { Remove-Item -LiteralPath $packageDir -Recurse -Force -ErrorAction Stop }
    try {
        & (Join-Path $srcDir 'scripts\package.ps1') -Exe $builtExe -Out $packageDir -Source $srcDir -Dlss *> $null
    } catch {
        # Its last step, the file with the version, asks the viewer in the
        # system's language, and refuses a Japanese answer: written here then.
        if ("$_" -ne 'Invalid package version.') { throw }
        [IO.File]::WriteAllText((Join-Path $packageDir 'aurora-install.json'),
            (@{ schema = 1; version = $newVersion } | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    }
    if (-not (Test-Path -LiteralPath (Join-Path $packageDir $exeName))) { throw 'The viewer package could not be prepared.' }
    @(
        "Aurora Viewer $newVersion"
        "$(if ($ctx.Channel -eq 'dev') { 'main' } else { $ref }): $("$(git -C $srcDir log -1 --format='%h %s (%ci)')".Trim())"
        "channel: $($ctx.Channel)"
        "commit: $sha"
        "features: $featureText"
        "built on $(Get-Date -Format 'yyyy-MM-dd HH:mm')"
    ) | Set-Content -LiteralPath (Join-Path $packageDir 'version.txt') -Encoding UTF8 -ErrorAction Stop
    Show-Row 'ok' 'Package' "Aurora $newVersion"

    while (Test-ViewerRunning) {
        Write-NewLine
        Out-Line '   ! ' 'warn' 'The viewer of this folder is open: close it, then press Enter.' 'strong'
        try { [Console]::CursorVisible = $true } catch {}
        Read-Host | Out-Null
    }

    # The old viewer becomes viewer-previous; the new one takes its place.
    $hadViewer = Test-Path -LiteralPath (Join-Path $viewerDir $exeName)
    # A skins folder of yours follows the viewer.
    $oldSkins = Join-Path $viewerDir 'skins'
    if (Test-Path -LiteralPath $oldSkins) {
        try { Copy-Item -LiteralPath $oldSkins -Destination $packageDir -Recurse -Force -ErrorAction Stop }
        catch { throw "Your skins folder could not be copied ($($_.Exception.Message)): the installed viewer was not touched." }
    }
    # The new one is copied whole next to it first: after that, only names
    # change, and the old backup goes last.
    if (Test-Path -LiteralPath $newDir) { Remove-Viewer $newDir }
    try {
        # (first the file this .bat knows its folders by: one cut short is its own)
        New-Item -ItemType Directory -Path $newDir -ErrorAction Stop | Out-Null
        Copy-Item -LiteralPath (Join-Path $packageDir 'aurora-install.json') -Destination $newDir -ErrorAction Stop
        Get-ChildItem -LiteralPath $packageDir -Force | Copy-Item -Destination $newDir -Recurse -Force -ErrorAction Stop
    }
    catch { throw "The new viewer could not be copied ($($_.Exception.Message)): the installed viewer was not touched." }
    if (Test-Path -LiteralPath $viewerDir) {
        Invoke-Retry 'Setting the installed version aside' { Rename-Item -LiteralPath $viewerDir -NewName 'viewer-update-old' -ErrorAction Stop }
    }
    try {
        Invoke-Retry 'Putting the new version in place' { Rename-Item -LiteralPath $newDir -NewName 'viewer' -ErrorAction Stop }
    } catch {
        $reason = $_.Exception.Message
        Complete-Swap
        throw "$reason $(if ($hadViewer) { 'The version before is back in place.' } else { 'Nothing was installed.' })"
    }
    Show-Row 'ok' 'Viewer' "Aurora $newVersion" 'ink'
    if (Test-Path -LiteralPath $oldDir) {
        try { Save-Backup } catch {
            # (what is left of an incomplete viewer goes at the next run)
            if ($hadViewer) {
                Show-Row 'warn' 'Backup' "$previousName\ could not be replaced" 'warn'
                Show-Note "$($_.Exception.Message) Delete $previousName\ yourself. The version before is in viewer-update-old\."
            }
            $hadViewer = $false
        }
    }
    if ($hadViewer) { Show-Row 'ok' 'Backup' "$previousName\ $($G.mid) the version before" }
    if (Set-Shortcut) { Show-Row 'ok' 'Shortcut' $shortcutName }
    $ctx.CanLaunch = $true

    Get-ChildItem -LiteralPath $logDir -Filter '*.log' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -Skip 30 |
        Remove-Item -Force -ErrorAction SilentlyContinue

    $dlssDir = if ($env:AURORA_DLSS_DIR) { $env:AURORA_DLSS_DIR } else { Join-Path $env:LOCALAPPDATA 'aurora-dlss' }
    $dlssFiles = Test-Path -LiteralPath (Join-Path $dlssDir 'sl.interposer.dll')
    Show-Done $total.Elapsed $newVersion $ref $hadViewer $dlssFiles
}

# --- Demo ------------------------------------------------------------------------
# -Demo plays every screen with made-up values: nothing is read from GitHub,
# downloaded, built, installed or written. Time runs faster in the build.
function Invoke-Fake([string]$Label, [double]$Seconds, [double]$Scale, [scriptblock]$Step, [hashtable]$Extra = @{}) {
    $state = New-LiveState $Extra
    $clock = [Diagnostics.Stopwatch]::StartNew()
    try { [Console]::CursorVisible = $false } catch {}
    try {
        while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
            $state.Now = [TimeSpan]::FromSeconds($clock.Elapsed.TotalSeconds * $Scale)
            & $Step ($clock.Elapsed.TotalSeconds / $Seconds) $state
            Show-Live $Label $state $state.Now ([int]($clock.ElapsedMilliseconds / 80))
            Start-Sleep -Milliseconds 80
        }
    } finally {
        Clear-Live
        try { [Console]::CursorVisible = $true } catch {}
        Reset-Title
    }
    [pscustomobject]@{ Code = 0; Elapsed = [TimeSpan]::FromSeconds($Seconds * $Scale); Tail = @(); Log = $null; State = $state }
}
function Invoke-Demo {
    Enter-Step 1
    Show-Row '' 'Folder' (Format-PathFit $dest (Get-ValueWidth))
    Show-Note 'Demo: every step is simulated with made-up values. Nothing is downloaded, built or installed.' 'accent'
    $ctx.Channel = if ($AskedChannel) { $AskedChannel } else { Read-Channel 'stable' }
    $dev = $ctx.Channel -eq 'dev'
    $ref = if ($dev) { 'main 9f8e7d6c5' } else { 'v0.9.6' }
    $version = if ($dev) { '0.9.6+44.g9f8e7d6c5' } else { '0.9.6' }
    Enter-Step 1
    Show-Row '' 'Folder' (Format-PathFit $dest (Get-ValueWidth))
    Show-Note 'Demo: every step is simulated with made-up values. Nothing is downloaded, built or installed.' 'accent'
    Show-Row '' 'Version' $(if ($dev) { 'Dev: main, can be unstable' } else { 'Stable: the latest release' }) 'ink'
    Write-NewLine
    Show-Row 'ok' 'Git' '2.47.1'
    Show-Row 'ok' 'C++ tools' 'Visual Studio Build Tools 2022'
    Show-Row 'ok' 'Rust' 'rustup 1.28.2'
    Show-Tool ([pscustomobject]@{ Label = 'CMake'; Version = $null; Needed = $false; Note = 'for VR' })
    Write-NewLine
    Show-Note 'Installed with winget, from their publishers. Windows will ask for your permission for some. Answering yes also accepts their licences.'
    [void](Confirm-Yes 'Install them now? (demo: carries on either way)')
    Write-NewLine
    [void](Invoke-Fake 'CMake' 4 1 {
            param($t, $St)
            if ($t -lt 0.6) {
                $St.Percent = 100 * $t / 0.6
                $St.Count = '33 MB'
                $St.Detail = 'downloading'
            } else {
                $St.Percent = -1
                $St.Count = ''
                $St.Detail = 'installing'
            }
        })
    Show-Row 'ok' 'CMake' '3.31.2'
    Wait-Spin 1200

    Enter-Step 2
    [void](Invoke-Fake 'Checking' 1.6 1 {
            param($t, $St)
            $St.Percent = 100 * $t
            $St.Detail = if ($t -lt 0.7) { 'receiving' } else { 'checking' }
        })
    $ctx.Target = "$ref $($G.mid) 2026-12-07 14:32"
    $ctx.NewCount = 3
    $ctx.News = @(
        'feat(ui): an example of a commit subject'
        'fix(render): another example, long enough to see how a subject that does not fit the window gets cut at its end'
        'docs: a third example'
    )
    Show-Row '' 'Installed' $(if ($dev) { '0.9.6+41.g1a2b3c4d5' } else { '0.9.5' }) 'ink'
    Show-Note "1a2b3c4d5 $($G.mid) DLSS"
    Show-Row '' 'On GitHub' $ctx.Target 'ink'
    Show-Note 'feat(ui): an example of a commit subject'
    Show-News
    Wait-Spin 2500

    Enter-Step 3
    [void](Invoke-Fake 'Files' 1.8 1 {
            param($t, $St)
            $St.Percent = 100 * $t
            $St.Detail = 'writing files'
        })
    Show-Row 'ok' 'Source' $ref 'ink'
    Wait-Spin 800

    Enter-Step 4
    Show-Row 'ok' 'Graphics' 'NVIDIA GeForce RTX (demo)'
    Show-Row 'ok' 'Memory' '32 GB'
    Show-Row 'ok' 'Disk' '200 GB free on C:'
    Show-Row 'ok' 'Rust' '1.100.0'
    Write-NewLine
    Show-Row '' 'Version' $ctx.Target 'ink'
    Show-News
    Write-NewLine
    Show-Note 'about 12 min last time; the installed viewer stays usable.'
    Write-NewLine
    $crates = @('proc-macro2', 'syn', 'serde', 'tokio', 'ash', 'naga', 'image', 'egui', 'rayon', 'aurora-net', 'aurora-render', 'aurora-i18n')
    # Cargo's own lines go through the real parser: 729 crates in 4 minutes,
    # then aurora-viewer alone for 8 (it took 8 last time).
    $r = Invoke-Fake 'Building' 16 45 {
        param($t, $St)
        if ($t -lt 0.35) {
            $n = [int](729 * $t / 0.35)
            $crate = $crates[[int][math]::Floor($t * 60) % $crates.Count]
            $line = "    Building [=======>                ] $n/730: $crate, aurora-viewer(build)"
        } else {
            $line = '    Building [=======================> ] 729/730: aurora-viewer(bin)'
        }
        & $cargoParse $line $St
    } -Extra @{ LastFinal = 480; CrateShare = 0.33; GuessFinal = 480 }

    Enter-Step 5
    Show-Row 'ok' 'Built' "in $(Format-Human $r.Elapsed)" 'ink'
    Wait-Spin 600
    Show-Row 'ok' 'Package' "Aurora $version"
    Wait-Spin 600
    Show-Row 'ok' 'Viewer' "Aurora $version" 'ink'
    Show-Row 'ok' 'Backup' "$previousName\ $($G.mid) the version before"
    Show-Row 'ok' 'Shortcut' $shortcutName
    Wait-Spin 1500
    Show-Done ([TimeSpan]::FromMinutes(13.5)) $version $ref $true $false
    $ctx.Summary = @("   $($G.ok) ", 'ok', 'Aurora Viewer demo finished', 'strong', " $($G.mid) nothing was changed", 'muted')
    $ctx.CanLaunch = $true
}

# --- Start -------------------------------------------------------------------------
$previousEncoding = $null
try {
    $previousEncoding = [Console]::OutputEncoding
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
} catch {}
$previousTitle = $null
try { $previousTitle = $Host.UI.RawUI.WindowTitle } catch {}
Reset-Title

Enter-Screen
try {
    Show-Header
    try {
        if ($Demo) { Invoke-Demo } else { Invoke-Update }
    } catch {
        Clear-Live
        Show-Failure $_.Exception.Message
    } finally {
        Dismount-ShortPath
        if ($ctx.Lock) { $ctx.Lock.Dispose() }
        try { [Console]::CursorVisible = $true } catch {}
    }
    Wait-Close ($ctx.CanLaunch -and ($Demo -or (Test-Path -LiteralPath (Join-Path $viewerDir $exeName))))
} finally {
    # Back to the window as it was, with one line saying how it ended (seen
    # when the .bat was started from a terminal; a double-click closes).
    Set-Taskbar 0 0
    Exit-Screen
    if ($Vt -and $ctx.Summary) {
        Write-Parts $ctx.Summary
        Write-NewLine
    }
    if ($previousTitle) { try { $Host.UI.RawUI.WindowTitle = $previousTitle } catch {} }
    if ($previousEncoding) { try { [Console]::OutputEncoding = $previousEncoding } catch {} }
}
