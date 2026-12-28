# Crash report triage, shared by scripts/crash-triage.ps1 (the Crash triage
# workflow) and scripts/test-crash-triage.ps1. Pure functions, no GitHub
# call. An issue body is written by anyone: every value read from it is
# validated against a fixed shape again, like the viewer did (crash/summary.rs).

$CrashMarker = '<!-- aurora-crash v1 -->'
$TriageStart = '<!-- crash-triage:start -->'
$TriageEnd = '<!-- crash-triage:end -->'
# Set by the triage on each issue it signed (scripts/crash-triage.ps1). Only
# a maintainer or the workflow can set a label: an issue without it is no
# reference, whatever its body says.
$TriagedLabel = 'crash-triaged'
# The viewer's own module, the one whose symbols each release publishes.
$OwnModule = 'aurora_viewer'
# How many meaningful frames a stack's signature reads (Get-CrashSignature).
$SignatureFrames = 3
# The render passes a GPU loss can be grouped by: the tokens of PASSES
# (crates/aurora-render/src/gpu_diagnostics/model.rs), in its order. The
# fixture tests compare the two. A token not here leaves the report in the
# group of those without a pass.
$GpuPasses = @(
    'frame-start', 'shadows', 'weather-memory', 'depth', 'ssao', 'contact', 'ray-traced', 'soft-shadows',
    'planar-reflections', 'probe', 'impostors', 'msaa-depth', 'sky-maps', 'weather-volumes', 'scene-a', 'snow',
    'scene-copy', 'scene-b', 'upscaling', 'bloom', 'post'
)

# How the "GPU work at the loss" row ends, and the kind of loss each ending
# groups by: the endings of GPU_WORK_VERDICTS
# (crates/aurora-render/src/device_lost.rs), in its order. The fixture tests
# compare the two. The two hangs are one kind.
$GpuLossEndings = @(
    @{ Ending = 'a fault found after that frame ended (not a hang)'; Kind = 'fault after its frame' },
    @{ Ending = 'a hang (the driver reset the card while that frame ran)'; Kind = 'hang' },
    @{ Ending = 'a fault in the work of that frame (not a hang)'; Kind = 'fault' },
    @{ Ending = 'undecided (a slow frame that faulted, or a hang)'; Kind = 'hang or fault' },
    @{ Ending = 'a hang (the card had finished nothing for 0.5 s or more)'; Kind = 'hang' }
)
# The kind of a loss whose report has no such row, or an ending not above.
$UndescribedLoss = 'loss not described'
# The kinds the triage signed as $UndescribedLoss before it knew their
# endings (Get-UndescribedSignatureId).
$FormerlyUndescribed = @('fault after its frame', 'hang or fault')

function Read-CrashReport([string]$Body) {
    if (-not $Body -or -not $Body.Contains($CrashMarker)) { return $null }
    # A body already triaged keeps its report above the added section.
    $start = $Body.IndexOf($TriageStart)
    if ($start -ge 0) { $Body = $Body.Substring(0, $start) }
    # The viewer's report starts at its marker. Above it is what the user
    # typed, where a row pasted from another report is not this one's.
    $marker = $Body.IndexOf($CrashMarker)
    if ($marker -lt 0) { return $null }
    $Body = $Body.Substring($marker)
    $report = [ordered]@{
        Version = $null; Kind = $null; Location = $null; System = $null; Gpu = $null; Frames = @(); Modules = @{}
        # The rows that group a GPU loss or an unexpected shutdown (Get-ReportSignature).
        GpuWork = $null; GpuPass = $null; EndOfSession = $null; ExitCode = $null; Window = $null; Risk = $null
        # How the walk of the stack ended: finished, cut short or stopped
        # early; $null for a viewer that does not say (Get-CrashSignature).
        Walk = $null
    }
    $section = ''
    $inFence = $false
    foreach ($raw in ($Body -split "`r?`n")) {
        $line = $raw.TrimEnd()
        if ($line -match '^### (.+)$') { $section = $Matches[1]; $inFence = $false; continue }
        if ($line -eq '```text') { $inFence = $true; continue }
        if ($line -eq '```') { $inFence = $false; continue }
        if ($line -match '^\| (Version|Crash|System|GPU|GPU work at the loss|GPU pass at the first loss|GPU pass at a later loss|End of session|Exit code|Window|Risk factors|Stack walk) \| (.+) \|$') {
            $value = $Matches[2]
            switch ($Matches[1]) {
                'Version' { if ($value -match '^\d+\.\d+\.\d+([-+][0-9A-Za-z.+-]*)?$') { $report.Version = $value } }
                'Crash' {
                    if ($value -eq 'Rust panic') { $report.Kind = 'Rust panic' }
                    elseif ($value -eq 'Freeze') { $report.Kind = 'Freeze' }
                    elseif ($value -eq 'GPU not responding') { $report.Kind = 'GPU not responding' }
                    elseif ($value -eq 'GPU device lost') { $report.Kind = 'GPU device lost' }
                    elseif ($value -eq 'GPU device lost at startup') { $report.Kind = 'GPU device lost at startup' }
                    elseif ($value -eq 'Unexpected shutdown') { $report.Kind = 'Unexpected shutdown' }
                    elseif ($value -match '^Out of memory \(\d{1,20} bytes\)$') { $report.Kind = 'Out of memory' }
                    elseif ($value -match '^Native exception (0x[0-9A-F]{8})$') { $report.Kind = "Native exception $($Matches[1])" }
                }
                'System' { if ($value -match '^[A-Za-z0-9 ._()\-,+/]{1,120}$') { $report.System = $value } }
                'GPU' { if ($value -match '^[A-Za-z0-9 ._()\-,+/]{1,160}$') { $report.Gpu = $value } }
                # Only the class of these rows is used (Get-GpuLossKind,
                # Get-ShutdownKind): what they say is never published.
                'GPU work at the loss' { $report.GpuWork = $value }
                # Where the card stopped, for a viewer run with its pass
                # markers on: a pass of the fixed list or between two
                # frames; $null for a row that says why there is none.
                'GPU pass at the first loss' {
                    if ($value -cmatch ' \[([a-z-]{1,32})\]$' -and $GpuPasses -ccontains $Matches[1]) { $report.GpuPass = "pass $($Matches[1])" }
                    elseif ($value.StartsWith("after the frame's last pass, ")) { $report.GpuPass = 'between frames' }
                }
                # The same at a loss after a recovery ("loss 2: ..."): used
                # where the first loss names no pass.
                'GPU pass at a later loss' {
                    if ($report.GpuPass -or $value -cnotmatch '^loss \d{1,4}: (.+)$') { break }
                    $value = $Matches[1]
                    if ($value -cmatch ' \[([a-z-]{1,32})\]$' -and $GpuPasses -ccontains $Matches[1]) { $report.GpuPass = "pass $($Matches[1])" }
                    elseif ($value.StartsWith("after the frame's last pass, ")) { $report.GpuPass = 'between frames' }
                }
                'End of session' { $report.EndOfSession = $value }
                'Exit code' { if ($value -match '^(0x[0-9A-F]{8})( |$)') { $report.ExitCode = $Matches[1] } }
                'Window' { $report.Window = $value }
                'Risk factors' { if ($value -match '^[A-Za-z0-9 ._()\-,+/:\u00B7]{1,240}$') { $report.Risk = $value } }
                'Stack walk' { if ($value -match '^(finished|cut short|stopped early)(: [a-z :-]{1,80})?$') { $report.Walk = $Matches[1] } }
            }
            continue
        }
        if ($line -match '^Location: `([A-Za-z0-9_./-]{1,200}:\d+:\d+)`$') { $report.Location = $Matches[1]; continue }
        if (-not $inFence) { continue }
        if ($section -eq 'Stack') {
            if ($line -match '^\d\d \?$') { $report.Frames += , @{ Module = $null; Offset = $null; Text = '?' } }
            elseif ($line -match '^\d\d ([A-Za-z0-9_.-]{1,64})\+0x([0-9a-f]{1,16})$') {
                $report.Frames += , @{ Module = $Matches[1]; Offset = [Convert]::ToInt64($Matches[2], 16); Text = "$($Matches[1])+0x$($Matches[2])" }
            }
        }
        elseif ($section -eq 'Modules' -and $line -match '^([A-Za-z0-9_.-]{1,64})( id=([0-9A-F]{1,48}))?( code=([0-9A-Fa-f]{1,48}))?$') {
            $report.Modules[$Matches[1]] = @{ Id = $Matches[3]; Code = $Matches[5] }
        }
    }
    if (-not $report.Version -or -not $report.Kind) { return $null }
    $report
}

# Only tagged releases have published symbols; a development build
# (0.7.3+13.gabcdef) has none.
function Get-ReleaseTag([string]$Version) {
    if ($Version -match '^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$') { return "v$Version" }
    $null
}

# Source paths of the symbol file as paths inside the sources: the build
# folders of CI or of a PC name nothing useful.
function Format-SourcePath([string]$Path) {
    if (-not $Path) { return '' }
    $p = $Path.Replace('\', '/')
    $i = $p.IndexOf('/registry/src/')
    if ($i -ge 0) {
        $rest = $p.Substring($i + '/registry/src/'.Length)
        $slash = $rest.IndexOf('/')
        if ($slash -ge 0) { return $rest.Substring($slash + 1) }
    }
    if ($p.Contains('/rustc/')) {
        $i = $p.IndexOf('/library/')
        if ($i -ge 0) { return $p.Substring($i + 1) }
    }
    $i = $p.IndexOf('/crates/')
    if ($i -ge 0) { return $p.Substring($i + 1) }
    if ($p.StartsWith('crates/')) { return $p }
    $p.Substring($p.LastIndexOf('/') + 1)
}

<#
    Resolves addresses (offsets in the module) with a Breakpad .sym file,
    read once as a stream. Returns address -> frames, innermost first: the
    inlined functions (INLINE records) then the function that contains them.
    Each frame: Function, File, Line.
#>
function Resolve-BreakpadAddresses([string]$Path, [long[]]$Addresses) {
    $files = @{}
    $origins = @{}
    $found = @{}
    $publics = @{}
    $current = $null
    $finish = {
        param($func)
        foreach ($a in $func.Matched) {
            $row = $null
            foreach ($l in $func.Lines) { if ($a -ge $l.Start -and $a -lt $l.End) { $row = $l; break } }
            $chain = @($func.Inlines | Where-Object { $_.Ranges | Where-Object { $a -ge $_[0] -and $a -lt $_[1] } } | Sort-Object Depth)
            $frames = @()
            $file = $null; $line = $null
            if ($row) { $file = $row.File; $line = $row.Line }
            for ($k = $chain.Count - 1; $k -ge 0; $k--) {
                $frames += , @{ Function = $chain[$k].Origin; File = $file; Line = $line }
                $file = $chain[$k].CallFile; $line = $chain[$k].CallLine
            }
            $frames += , @{ Function = $func.Name; File = $file; Line = $line }
            $found[$a] = $frames
        }
    }
    foreach ($line in [IO.File]::ReadLines($Path)) {
        if ($line.StartsWith('FILE ')) { $p = $line.Split(' ', 3); $files[$p[1]] = $p[2]; continue }
        if ($line.StartsWith('INLINE_ORIGIN ')) { $p = $line.Split(' ', 3); $origins[$p[1]] = $p[2]; continue }
        if ($line.StartsWith('FUNC ')) {
            if ($current) { & $finish $current }
            $rest = $line.Substring(5)
            if ($rest.StartsWith('m ')) { $rest = $rest.Substring(2) }
            $p = $rest.Split(' ', 4)
            $start = [Convert]::ToInt64($p[0], 16)
            $end = $start + [Convert]::ToInt64($p[1], 16)
            # A plain loop: a pipeline per FUNC record is far too slow here.
            $matched = @()
            foreach ($a in $Addresses) { if ($a -ge $start -and $a -lt $end) { $matched += $a } }
            $current = $null
            if ($matched.Count) { $current = @{ Name = $p[3]; Matched = $matched; Lines = @(); Inlines = @() } }
            continue
        }
        if ($line.StartsWith('PUBLIC ')) {
            if ($current) { & $finish $current; $current = $null }
            $rest = $line.Substring(7)
            if ($rest.StartsWith('m ')) { $rest = $rest.Substring(2) }
            $p = $rest.Split(' ', 3)
            $start = [Convert]::ToInt64($p[0], 16)
            # The nearest symbol below each address, for code without FUNC.
            foreach ($a in $Addresses) {
                if ($start -le $a -and (-not $publics.ContainsKey($a) -or $publics[$a].Start -lt $start)) { $publics[$a] = @{ Start = $start; Name = $p[2] } }
            }
            continue
        }
        if (-not $current) { continue }
        if ($line.StartsWith('INLINE ')) {
            $p = $line.Substring(7).Split(' ')
            $ranges = @()
            for ($i = 4; $i + 1 -lt $p.Count; $i += 2) {
                $s = [Convert]::ToInt64($p[$i], 16)
                $ranges += , @($s, ($s + [Convert]::ToInt64($p[$i + 1], 16)))
            }
            $current.Inlines += , @{ Depth = [int]$p[0]; CallLine = [int]$p[1]; CallFile = $p[2]; Origin = $p[3]; Ranges = $ranges }
            continue
        }
        if ($line -match '^([0-9a-f]+) ([0-9a-f]+) (\d+) (\d+)$') {
            $s = [Convert]::ToInt64($Matches[1], 16)
            $current.Lines += , @{ Start = $s; End = $s + [Convert]::ToInt64($Matches[2], 16); Line = [int]$Matches[3]; File = $Matches[4] }
        }
    }
    if ($current) { & $finish $current }
    $result = @{}
    foreach ($a in $Addresses) {
        if ($found.ContainsKey($a)) {
            $result[$a] = @($found[$a] | ForEach-Object {
                    $name = $_.Function
                    if ($origins.ContainsKey($name)) { $name = $origins[$name] }
                    $file = $null
                    if ($null -ne $_.File -and $files.ContainsKey($_.File)) { $file = Format-SourcePath $files[$_.File] }
                    @{ Function = $name; File = $file; Line = $_.Line }
                })
        }
        elseif ($publics.ContainsKey($a)) {
            $result[$a] = @(, @{ Function = $publics[$a].Name; File = $null; Line = $null })
        }
    }
    $result
}

<#
    The report's frames with the viewer's own ones resolved. A return
    address follows its call: look up the byte before it, except for the
    faulting instruction itself (first frame of a native exception).
    Returns a list of @{ Index; Function; Location; Inlined; Own }.
#>
function Get-SymbolizedFrames($Report, [string]$SymbolFile) {
    $addresses = @{}
    for ($i = 0; $i -lt $Report.Frames.Count; $i++) {
        $f = $Report.Frames[$i]
        if ($f.Module -ne $OwnModule) { continue }
        $exact = ($i -eq 0 -and $Report.Kind -like 'Native exception*')
        $addresses[$i] = if ($exact) { $f.Offset } else { $f.Offset - 1 }
    }
    $resolved = @{}
    if ($SymbolFile -and $addresses.Count) { $resolved = Resolve-BreakpadAddresses $SymbolFile ([long[]]@($addresses.Values | Sort-Object -Unique)) }
    $out = @()
    for ($i = 0; $i -lt $Report.Frames.Count; $i++) {
        $f = $Report.Frames[$i]
        $frames = $null
        if ($addresses.ContainsKey($i) -and $resolved.ContainsKey($addresses[$i])) { $frames = $resolved[$addresses[$i]] }
        if (-not $frames) {
            $out += , @{ Index = $i; Function = $f.Text; Location = ''; Inlined = $false; Own = $false; Resolved = $false }
            continue
        }
        for ($k = 0; $k -lt $frames.Count; $k++) {
            $location = ''
            if ($frames[$k].File) { $location = "$($frames[$k].File):$($frames[$k].Line)" }
            $out += , @{ Index = $i; Function = $frames[$k].Function.Replace('`', "'"); Location = $location; Inlined = ($k -lt $frames.Count - 1); Own = $true; Resolved = $true }
        }
    }
    $out
}

# Generic arguments and closure numbering change with unrelated edits.
function Get-StableName([string]$Name) {
    $s = New-Object System.Text.StringBuilder
    $depth = 0
    foreach ($c in $Name.ToCharArray()) {
        if ($c -eq '<') { $depth++; continue }
        if ($c -eq '>' -and $depth -gt 0) { $depth--; continue }
        if ($depth -eq 0) { [void]$s.Append($c) }
    }
    ($s.ToString() -replace '\(.*\)$', '' -replace '::closure\$\d+', '::closure').Trim()
}

# Frames of the panic and exception machinery, of the crash handler itself
# and of the process start: the same in every crash.
$IgnoredFrame = '^(std|core|alloc|panic_unwind|backtrace|backtrace_rs)::|^__rust|^rust_(begin_unwind|panic)|^aurora_viewer::(crash|logging|allocator)::|^(mimalloc|libmimalloc_sys)::|^_?mi_|^_*scrt_|^invoke_main$|^main$|^(kernelbase|ntdll|kernel32|ucrtbase|vcruntime140)(\+0x[0-9a-f]+)?$|^\?$'

# The kinds grouped by their rows, not by their stack: the stack of a GPU
# loss shows the driver's submission, the one of an unexpected shutdown the
# last state seen, never the cause.
$GroupedKinds = @('GPU device lost', 'GPU device lost at startup', 'Unexpected shutdown')

<#
    The family of a graphics card, from the GPU row: vendor and generation
    ("NVIDIA RTX 30", "AMD RX 9000", "AMD integrated"), " laptop" for a
    laptop chip. Built from fixed words and matched digits only: the row is
    written by anyone.
#>
function Get-GpuFamily([string]$Gpu) {
    if (-not $Gpu) { return 'unknown GPU' }
    # The marks go first: some drivers put a space before them ("AMD Radeon
    # (TM) Graphics"), and the details in brackets are cut at the first " (".
    $name = $Gpu -replace '(?i)\s*\((TM|R)\)', ' '
    $i = $name.IndexOf(' (')
    if ($i -gt 0) { $name = $name.Substring(0, $i) }
    # The viewer's notice in place of a name (summary.rs, gpu_in).
    if ($name.StartsWith('no discrete GPU')) { return 'no discrete GPU visible' }
    $laptop = ''
    if ($name -match '(?i)\blaptop\b') { $laptop = ' laptop' }
    if ($name -match '(?i)\bNVIDIA\b') {
        if ($name -match '(?i)\bRTX\s+A\d{3,4}\b|\bAda Generation\b|\bQuadro\b') { return "NVIDIA RTX workstation$laptop" }
        if ($name -match '(?i)\b(RTX|GTX)\s*(\d{2})\d{2}\b') { return "NVIDIA $($Matches[1].ToUpper()) $($Matches[2])$laptop" }
        if ($name -match '(?i)\b(RTX|GTX)\s*(\d)\d{2}\b') { return "NVIDIA $($Matches[1].ToUpper()) $($Matches[2])00$laptop" }
        if ($name -match '(?i)\bRTX\b') { return "NVIDIA RTX workstation$laptop" }
        return "NVIDIA other$laptop"
    }
    if ($name -match '(?i)\b(AMD|Radeon)\b') {
        if ($name -match '(?i)\bRX\s*(\d)\d{3}\b') { return "AMD RX $($Matches[1])000$laptop" }
        if ($name -match '(?i)\bRX\s*(\d)\d{2}\b') { return "AMD RX $($Matches[1])00$laptop" }
        if ($name -match '(?i)Radeon\s+(\d{3,4}M\s+)?Graphics|Radeon\s+\d{3,4}M\b|\bVega\b') { return 'AMD integrated' }
        return "AMD other$laptop"
    }
    if ($name -match '(?i)\bIntel\b') {
        if ($name -match '(?i)\bArc\b') { return 'Intel Arc' }
        return 'Intel integrated'
    }
    if ($name -match '(?i)\bApple\s+M(\d{1,2})\b') { return "Apple M$($Matches[1])" }
    'other GPU'
}

function Get-OsFamily([string]$System) {
    if (-not $System) { return 'unknown system' }
    if ($System -match '^Windows\b') { return 'Windows' }
    if ($System -match '(?i)\bmacOS\b') { return 'macOS' }
    if ($System -match '(?i)\bLinux\b') { return 'Linux' }
    'other system'
}

# What the GPU had in hand when it was lost (summary.rs, "GPU work at the loss").
function Get-GpuLossKind($Report) {
    if ($Report.Kind -eq 'GPU device lost at startup') { return 'at startup' }
    $work = [string]$Report.GpuWork
    if ($work.StartsWith('nothing submitted yet')) { return 'at startup' }
    foreach ($known in $GpuLossEndings) {
        if ($work.Contains(", $($known.Ending)")) { return $known.Kind }
    }
    $UndescribedLoss
}

# How an unexpected shutdown ended: the watcher's word, or the exit code.
function Get-ShutdownKind($Report) {
    $end = [string]$Report.EndOfSession
    if ($end.Contains('started again right after')) { return 'system restarted' }
    if ($end.Contains('out-of-memory killer')) { return 'out-of-memory kill' }
    if ($end.Contains('stopped together')) { return 'viewer and watcher stopped together' }
    if ($Report.ExitCode -eq '0x00000001') { return 'ended from outside' }
    if ($Report.ExitCode) { return "exit code $($Report.ExitCode)" }
    'end not described'
}

function Get-WindowKind($Report) {
    $window = [string]$Report.Window
    if ($window.StartsWith('never shown')) { return 'window never shown' }
    if ($window.StartsWith('not answering')) { return 'window not answering' }
    if ($window.StartsWith('answering')) { return 'window answering' }
    'window not described'
}

<#
    A session the kernel's out-of-memory killer ended (Linux) whose window
    or GPU had stopped answering first: the system thrashing for memory
    before the kill. Its stack is where the viewer waited, not the cause,
    so it groups with the unexpected shutdowns the killer ended.
#>
function Test-OomKilled($Report) {
    @('Unexpected shutdown', 'Freeze', 'GPU not responding') -contains $Report.Kind -and ([string]$Report.EndOfSession).Contains('out-of-memory killer')
}

<#
    The keys of a GPU loss or an unexpected shutdown: the family of the
    card, how it ended and the system. A GPU loss whose report names the
    render pass the card stopped in adds it; without it (the markers are off
    by default) the keys are those of every report before that row. A loss
    at startup never has it: no frame ran, so the pass is an earlier loss's.
    $LossKind: the kind of GPU loss to key by, the report's own by default.
#>
function Get-GroupKeys($Report, [string]$LossKind = '') {
    if ($Report.Kind -eq 'Unexpected shutdown' -or (Test-OomKilled $Report)) {
        return @('unexpected shutdown', (Get-GpuFamily $Report.Gpu), (Get-ShutdownKind $Report), (Get-WindowKind $Report), (Get-OsFamily $Report.System))
    }
    if (-not $LossKind) { $LossKind = Get-GpuLossKind $Report }
    $keys = @('GPU device lost', (Get-GpuFamily $Report.Gpu), $LossKind)
    if ($Report.GpuPass -and $keys[2] -ne 'at startup') { $keys += $Report.GpuPass }
    # The system stays last: the title puts it in brackets (Get-TriageTitle).
    $keys + (Get-OsFamily $Report.System)
}

<#
    The crash's signature: its kind and its first three meaningful frames,
    by function name (stable across versions while the code stays). Without
    symbols, the module offsets of this exact build. A stack with no frame
    of the viewer at all (a thread of another program's DLL loaded in the
    process) is signed by that module's first three offsets and its own
    debug id instead: the same DLL crashing at the same place is one crash
    whatever the viewer's version, and two such crashes of one build are no
    longer one only because they share the build (#3006 and #2361, the same
    osmimhk64+0x40835 under two versions, were kept apart).

    A stack whose walk did not finish (cut short: the crash handler stopped
    while writing it; or stopped early) holds only its first frames. When
    they are as many as the signature reads, it is signed like any other:
    the frames below are not read anyway. With fewer, the signature would
    rest on a part of the stack only: IncompleteStack, checked by hand like
    an unidentified module (Test-SignatureUsable). A report that does not
    say how its walk ended (a viewer before the Stack walk row) is signed
    as before.
#>
function Get-CrashSignature($Report, $Frames) {
    $kind = 'panic'
    if ($Report.Kind -like 'Native exception*') { $kind = $Report.Kind.Substring('Native exception '.Length) }
    elseif ($Report.Kind -eq 'Freeze') { $kind = 'freeze' }
    elseif ($Report.Kind -eq 'GPU not responding') { $kind = 'gpu stall' }
    elseif ($Report.Kind -eq 'Out of memory') { $kind = 'oom' }
    $resolved = @($Frames | Where-Object { $_.Resolved })
    $keys = @()
    if ($resolved.Count) {
        foreach ($f in $Frames) {
            $name = $f.Function
            if (-not $f.Resolved) { $name = $name -replace '\+0x[0-9a-f]+$', '' }
            $name = Get-StableName $name
            if ($name -match $IgnoredFrame) { continue }
            $keys += $name
            if ($keys.Count -ge $SignatureFrames) { break }
        }
    }
    $text = $null
    $unidentifiedModule = $false
    # The frames the signature reads, apart from the build it names.
    $signed = $keys.Count
    if (-not $resolved.Count) {
        $own = @($Report.Frames | Where-Object { $_.Module -eq $OwnModule } | Select-Object -First $SignatureFrames | ForEach-Object { $_.Text })
        $foreign = @($Report.Frames | Where-Object { $_.Module -and $_.Text -notmatch $IgnoredFrame } | Select-Object -First 1)
        if (-not $own.Count -and $foreign.Count) {
            $module = $foreign[0].Module
            $keys = @($Report.Frames | Where-Object { $_.Module -eq $module } | Select-Object -First $SignatureFrames | ForEach-Object { $_.Text })
            $signed = $keys.Count
            $identity = $Report.Modules[$module]
            if ($identity.Id) {
                $text = "$kind|$($keys -join '|')|$module $($identity.Id)"
            }
            elseif ($identity.Code) {
                $text = "$kind|$($keys -join '|')|$module code $($identity.Code.ToUpperInvariant())"
            }
            else {
                # The same offsets can belong to different builds of this
                # library. Keep the stack for triage without closing a report.
                $unidentifiedModule = $true
            }
        }
        else {
            $id = ''
            if ($Report.Modules.ContainsKey($OwnModule)) { $id = $Report.Modules[$OwnModule].Id }
            $keys = @("unsymbolized $id") + $own
            $signed = $own.Count
        }
    }
    $incompleteStack = $Report.Walk -and $Report.Walk -ne 'finished' -and $signed -lt $SignatureFrames
    if (-not $text) { $text = "$kind|$($keys -join '|')" }
    $sha = [Security.Cryptography.SHA256]::Create()
    $hash = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text))
    @{
        Id = (-join ($hash[0..7] | ForEach-Object { $_.ToString('x2') })); Frames = $keys; UnidentifiedModule = $unidentifiedModule
        IncompleteStack = $incompleteStack; Walk = $Report.Walk
    }
}

<#
    Whether a signature may find the report's duplicates and be found by
    the next ones: not for a module the triage cannot identify, nor for a
    stack it cannot sign whole (Get-CrashSignature). Those are checked by
    hand. A grouped signature has neither.
#>
function Test-SignatureUsable($Signature) {
    -not ($Signature.UnidentifiedModule -or $Signature.IncompleteStack)
}

# The id of a grouped signature, from its keys (Get-GroupKeys).
function Get-GroupId($Keys) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $hash = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes("grouped|$(@($Keys) -join '|')"))
    -join ($hash[0..7] | ForEach-Object { $_.ToString('x2') })
}

<#
    The signature of a loss not described on this card and system, for a
    report of that kind or of one signed so before ($FormerlyUndescribed);
    $null for any other report. An open issue signed then keeps it in its
    body until it is triaged again, so an issue with that signature may be
    of any of the three kinds (Find-DuplicateIssue).
#>
function Get-UndescribedSignatureId($Report) {
    if ($Report.Kind -ne 'GPU device lost') { return $null }
    if (($FormerlyUndescribed + $UndescribedLoss) -notcontains (Get-GpuLossKind $Report)) { return $null }
    Get-GroupId (Get-GroupKeys $Report $UndescribedLoss)
}

<#
    The signature of a report: by its rows for a GPU loss or an unexpected
    shutdown (Get-GroupKeys), by its stack otherwise (Get-CrashSignature).
#>
function Get-ReportSignature($Report, $Frames) {
    if ($GroupedKinds -contains $Report.Kind -or (Test-OomKilled $Report)) {
        $keys = @(Get-GroupKeys $Report)
        return @{ Id = (Get-GroupId $keys); Frames = $keys; Grouped = $true }
    }
    Get-CrashSignature $Report $Frames
}

function Get-TriageTitle($Report, $Signature) {
    # "Crash: GPU device lost, NVIDIA RTX 30, hang (Windows)": the reference
    # of every report of that group, whatever their version.
    if ($Signature.Grouped) {
        $keys = @($Signature.Frames)
        $last = $keys.Count - 1
        return "Crash: $($keys[0..($last - 1)] -join ', ') ($($keys[$last]))"
    }
    $kind = 'Rust panic'
    if ($Report.Kind -like 'Native exception*') { $kind = 'native exception ' + $Report.Kind.Substring('Native exception '.Length) }
    elseif ($Report.Kind -eq 'Freeze') { $kind = 'freeze' }
    elseif ($Report.Kind -eq 'GPU not responding') { $kind = 'GPU stall' }
    elseif ($Report.Kind -eq 'Out of memory') { $kind = 'out of memory' }
    # Without symbols, the viewer's title (kind and fault) says as much.
    $keys = @($Signature.Frames)
    if (-not $keys.Count -or $keys[0] -like 'unsymbolized*') { return $null }
    $name = $keys[0]
    if ($name.Length -gt 100) { $name = '...' + $name.Substring($name.Length - 97) }
    "Crash: $kind in $name"
}

function Format-TriageSection($Frames, [string]$SymbolsName, $Signature) {
    $lines = @($TriageStart, '### Symbolized stack', '')
    if ($SymbolsName) { $lines += "Symbols: ``$SymbolsName`` (debug id checked)." }
    else { $lines += 'No published symbols for this build (a development build, or a release made before they were published): the stack stays as module offsets.' }
    $lines += ''
    $lines += '```text'
    foreach ($f in $Frames) {
        $text = '{0:00} {1}' -f $f.Index, $f.Function
        if ($f.Inlined) { $text += ' (inlined)' }
        if ($f.Location) { $text += "  $($f.Location)" }
        $lines += $text
    }
    $lines += '```'
    $lines += ''
    if ($Signature.Grouped) {
        $lines += 'Grouped by card family, how it ended, the GPU pass where the report names one, and system: the stack of a GPU loss or of an unexpected shutdown does not show its cause.'
        $lines += ''
    }
    $lines += "Signature ``$($Signature.Id)``: $(@($Signature.Frames) -join ' > ')"
    if ($Signature.UnidentifiedModule) {
        $lines += 'The crashed module has no debug or code ID. Check duplicates manually.'
    }
    elseif ($Signature.IncompleteStack) {
        $lines += "The stack walk did not finish ($($Signature.Walk)) and leaves fewer than $SignatureFrames frames to sign. Check duplicates manually."
    }
    else {
        $lines += "<!-- crash-signature: $($Signature.Id) -->"
    }
    $lines += $TriageEnd
    $lines -join "`n"
}

# The triage section of a body: from the first start marker to the next end
# marker. Its start and length, or $null.
function Find-TriageSection([string]$Body) {
    if (-not $Body) { return $null }
    $start = $Body.IndexOf($TriageStart)
    if ($start -lt 0) { return $null }
    $end = $Body.IndexOf($TriageEnd, $start)
    if ($end -lt 0) { return $null }
    @{ Start = $start; Length = $end + $TriageEnd.Length - $start }
}

# Replaces an earlier triage section (re-run, new symbols) instead of adding one.
function Merge-TriageSection([string]$Body, [string]$Section) {
    $found = Find-TriageSection $Body
    if ($found) {
        return $Body.Substring(0, $found.Start) + $Section + $Body.Substring($found.Start + $found.Length)
    }
    $Body.TrimEnd() + "`n`n" + $Section + "`n"
}

<#
    The signature the triage wrote in a body: the marker on the line just
    before the end of the triage section, where Format-TriageSection puts it
    and where Merge-TriageSection replaces it. A marker anywhere else (in the
    report, or typed by anyone) is not read.
#>
function Get-TriageSignature([string]$Body) {
    $found = Find-TriageSection $Body
    if (-not $found) { return $null }
    $section = $Body.Substring($found.Start, $found.Length - $TriageEnd.Length)
    if ($section -match '(?:^|\n)<!-- crash-signature: ([0-9a-f]{16}) -->\r?\n$') { return $Matches[1] }
    $null
}

<#
    The first open issue (lowest number) the triage signed with the same
    signature, other than this one. Each issue: Number, Body, Labels (names).
    $Report: the report of this one. An issue signed as a loss not described
    may be of another kind (Get-UndescribedSignatureId): it is a reference
    only when its own report, read again, gives this one's signature.
#>
function Find-DuplicateIssue($Issues, [string]$SignatureId, [int]$Self, $Report = $null) {
    $undescribed = $null
    if ($Report) { $undescribed = Get-UndescribedSignatureId $Report }
    $same = @($Issues | Where-Object {
            if ($_.Number -eq $Self -or @($_.Labels) -notcontains $TriagedLabel) { return $false }
            $signed = Get-TriageSignature $_.Body
            if (-not $signed) { return $false }
            if (-not $undescribed -or $signed -ne $undescribed) { return $signed -eq $SignatureId }
            $reference = Read-CrashReport $_.Body
            $reference -and (Get-ReportSignature $reference @()).Id -eq $SignatureId
        } | Sort-Object Number)
    if ($same.Count) { return [int]$same[0].Number }
    $null
}
