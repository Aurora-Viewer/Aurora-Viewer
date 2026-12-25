# Crash triage fixtures (scripts/tools/crash-triage.ps1): a report as the
# viewer writes it and a small Breakpad symbol file. No GitHub call; the
# Crash triage workflow runs it on the pull requests that change the triage.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tools/crash-triage.ps1"
function Assert-Triage([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }

$id = 'FEDCBA9876543210FEDCBA98765432101'
function New-Report([string]$Crash, [string[]]$Stack, [string]$Extra = '') {
    @"
$CrashMarker
Sent from the crash window of Aurora Viewer.

| Field | Value |
|---|---|
| Version | 0.8.0 |
| Commit | abcdef0123 |
| Crash | $Crash |
| System | Windows 11 Pro (26200, x86_64) |
| GPU | NVIDIA GeForce RTX 4070 (Vulkan, driver NVIDIA 581.57) |
$Extra
### Stack

``````text
$($Stack -join "`n")
``````

### Modules

``````text
aurora_viewer id=$id code=6700000Ac5e0000
kernelbase id=0123456789ABCDEF0123456789ABCDEF1 code=6712ABCD3f0000
``````
"@
}

# FUNC 1000: aurora_render::draw, with aurora_render::cull inlined at
# 1010-1020 (called from line 40); FUNC 2000: aurora_viewer::run;
# 3000: std::panicking frame; PUBLIC 5000: a function without FUNC record.
$sym = @'
MODULE windows x86_64 FEDCBA9876543210FEDCBA98765432101 aurora_viewer.pdb
INFO CODE_ID 6700000Ac5e0000 aurora-viewer.exe
FILE 0 D:\a\Aurora-Viewer\Aurora-Viewer\crates\aurora-render\src\draw.rs
FILE 1 D:\a\Aurora-Viewer\Aurora-Viewer\crates\aurora-render\src\cull.rs
FILE 2 /rustc/0123abcd/library\std\src\panicking.rs
FILE 3 C:\Users\runneradmin\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\wgpu-core-27.0.3\src\lib.rs
INLINE_ORIGIN 0 aurora_render::cull<aurora_render::Mesh>
FUNC 1000 40 0 aurora_render::draw(aurora_render::Frame*)
INLINE 0 40 0 0 1010 10
1000 10 30 0
1010 10 7 1
1020 20 44 0
FUNC m 2000 30 0 aurora_viewer::run::closure$3
2000 30 120 0
FUNC 3000 10 0 std::panicking::panic_with_hook
3000 10 823 2
FUNC 4000 10 0 wgpu_core::submit
4000 10 12 3
PUBLIC 5000 0 __scrt_common_main_seh
PUBLIC 4ff0 0 earlier_public
'@
$work = Join-Path ([IO.Path]::GetTempPath()) "aurora-triage-test-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $work | Out-Null
try {
    $symFile = Join-Path $work 'aurora_viewer.sym'
    [IO.File]::WriteAllText($symFile, $sym)

    # Reading: validated values only, the marker is required.
    $native = New-Report 'Native exception 0xC0000005' @('00 aurora_viewer+0x1015', '01 aurora_viewer+0x2011', '02 ?', '03 kernelbase+0x2dda7', '04 aurora_viewer+0x5003')
    $r = Read-CrashReport $native
    Assert-Triage ($r.Version -eq '0.8.0' -and $r.Kind -eq 'Native exception 0xC0000005') 'Version and kind must be read.'
    Assert-Triage ($r.Frames.Count -eq 5 -and $r.Frames[0].Offset -eq 0x1015 -and $r.Frames[2].Text -eq '?') 'Every stack line must be read.'
    Assert-Triage ($r.Modules[$OwnModule].Id -eq $id) 'The own module id must be read.'
    Assert-Triage ($null -eq (Read-CrashReport ($native.Replace($CrashMarker, '')))) 'Without the marker, an issue is not a crash report.'
    $hostile = Read-CrashReport (New-Report 'Rust panic' @('00 aurora_viewer+0x1000', '01 evil`name+0x10', '02 aurora_viewer+0xZZ', '03 x+0x1 ; rm') '| System | <img src=x> |')
    Assert-Triage ($hostile.Frames.Count -eq 1 -and $hostile.System -eq 'Windows 11 Pro (26200, x86_64)') "Malformed lines and values must be dropped ($($hostile.Frames.Count) frames, system $($hostile.System))."

    Assert-Triage ((Get-ReleaseTag '0.8.0') -eq 'v0.8.0' -and (Get-ReleaseTag '0.8.0-beta.1') -eq 'v0.8.0-beta.1') 'Released versions must name their tag.'
    Assert-Triage ($null -eq (Get-ReleaseTag '0.7.3+13.gabcdef')) 'A development build has no release.'

    foreach ($case in @(
            @('D:\a\Aurora-Viewer\Aurora-Viewer\crates\aurora-net\src\udp.rs', 'crates/aurora-net/src/udp.rs'),
            @('C:\Users\runneradmin\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\wgpu-core-27.0.3\src\lib.rs', 'wgpu-core-27.0.3/src/lib.rs'),
            @('/rustc/0123abcd/library\core\src\option.rs', 'library/core/src/option.rs'),
            @('D:\a\_work\1\s\src\vctools\crt\vcstartup\src\startup\exe_common.inl', 'exe_common.inl'))) {
        Assert-Triage ((Format-SourcePath $case[0]) -eq $case[1]) "Path $($case[0]) must become $($case[1])."
    }

    # Resolution: the fault is exact, return addresses look up the call;
    # the inlined function comes first, at its own line, then its caller
    # at the call line.
    $frames = Get-SymbolizedFrames $r $symFile
    $text = @($frames | ForEach-Object { '{0:00} {1}{2} {3}' -f $_.Index, $_.Function, $(if ($_.Inlined) { ' (inlined)' } else { '' }), $_.Location })
    $expected = @(
        '00 aurora_render::cull<aurora_render::Mesh> (inlined) crates/aurora-render/src/cull.rs:7',
        '00 aurora_render::draw(aurora_render::Frame*) crates/aurora-render/src/draw.rs:40',
        '01 aurora_viewer::run::closure$3 crates/aurora-render/src/draw.rs:120',
        '02 ? ',
        '03 kernelbase+0x2dda7 ',
        '04 __scrt_common_main_seh ')
    Assert-Triage (($text -join "`n") -eq ($expected -join "`n")) "Unexpected frames:`n$($text -join "`n")"

    # Signature: the first meaningful frames by stable name, independent of
    # offsets, generics and closure numbers; the machinery is skipped.
    $sig = Get-CrashSignature $r $frames
    Assert-Triage ((@($sig.Frames) -join '|') -eq 'aurora_render::cull|aurora_render::draw|aurora_viewer::run::closure') "Unexpected signature frames: $(@($sig.Frames) -join '|')"
    $moved = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 aurora_viewer+0x1016', '01 aurora_viewer+0x2021'))
    Assert-Triage ((Get-CrashSignature $moved (Get-SymbolizedFrames $moved $symFile)).Id -eq $sig.Id) 'Other offsets in the same functions must give the same signature.'
    $other = Read-CrashReport (New-Report 'Native exception 0xC0000094' @('00 aurora_viewer+0x1015', '01 aurora_viewer+0x2011'))
    Assert-Triage ((Get-CrashSignature $other (Get-SymbolizedFrames $other $symFile)).Id -ne $sig.Id) 'Another exception code is another crash.'
    $panic = Read-CrashReport (New-Report 'Rust panic' @('00 aurora_viewer+0x3005', '01 aurora_viewer+0x4005', '02 aurora_viewer+0x2005') "`nLocation: ``crates/aurora-viewer/src/app.rs:12:5```n")
    $panicSig = Get-CrashSignature $panic (Get-SymbolizedFrames $panic $symFile)
    Assert-Triage ((@($panicSig.Frames) -join '|') -eq 'wgpu_core::submit|aurora_viewer::run::closure') 'The panic machinery must be skipped.'
    Assert-Triage ($panic.Location -eq 'crates/aurora-viewer/src/app.rs:12:5') 'The panic location must be read.'
    Assert-Triage ((Get-TriageTitle $panic $panicSig) -eq 'Crash: Rust panic in wgpu_core::submit') 'Unexpected panic title.'
    Assert-Triage ((Get-TriageTitle $r $sig) -eq 'Crash: native exception 0xC0000005 in aurora_render::cull') 'Unexpected native title.'
    # A frozen window: the main thread's stack, its own kind of signature.
    $freeze = Read-CrashReport (New-Report 'Freeze' @('00 kernelbase+0x2dda7', '01 aurora_viewer+0x1015', '02 aurora_viewer+0x2011'))
    Assert-Triage ($freeze.Kind -eq 'Freeze') 'A freeze report must be read.'
    $freezeSig = Get-CrashSignature $freeze (Get-SymbolizedFrames $freeze $symFile)
    Assert-Triage ((@($freezeSig.Frames) -join '|') -eq 'aurora_render::cull|aurora_render::draw|aurora_viewer::run::closure') "Unexpected freeze signature frames: $(@($freezeSig.Frames) -join '|')"
    Assert-Triage ($freezeSig.Id -ne $sig.Id) 'A freeze is not the crash at the same place.'
    Assert-Triage ((Get-TriageTitle $freeze $freezeSig) -eq 'Crash: freeze in aurora_render::cull') 'Unexpected freeze title.'
    # The GPU kept a frame: the render thread's stack, another kind again.
    $stall = Read-CrashReport (New-Report 'GPU not responding' @('00 kernelbase+0x2dda7', '01 aurora_viewer+0x1015', '02 aurora_viewer+0x2011'))
    Assert-Triage ($stall.Kind -eq 'GPU not responding') 'A GPU stall report must be read.'
    $stallSig = Get-CrashSignature $stall (Get-SymbolizedFrames $stall $symFile)
    Assert-Triage ($stallSig.Id -ne $freezeSig.Id) 'A GPU stall is not a freeze at the same place.'
    Assert-Triage ((Get-TriageTitle $stall $stallSig) -eq 'Crash: GPU stall in aurora_render::cull') 'Unexpected GPU stall title.'
    # Out of memory: the allocation's own frames are skipped like the panic machinery.
    $oom = Read-CrashReport (New-Report 'Out of memory (70368744177664 bytes)' @('00 aurora_viewer+0x3005', '01 aurora_viewer+0x2011'))
    Assert-Triage ($oom.Kind -eq 'Out of memory') 'An out of memory report must be read.'
    $oomSig = Get-CrashSignature $oom (Get-SymbolizedFrames $oom $symFile)
    Assert-Triage ((@($oomSig.Frames) -join '|') -eq 'aurora_viewer::run::closure') "Unexpected out of memory signature frames: $(@($oomSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $oom $oomSig) -eq 'Crash: out of memory in aurora_viewer::run::closure') 'Unexpected out of memory title.'
    Assert-Triage ($null -eq (Read-CrashReport (New-Report 'Out of memory (lots bytes)' @('00 aurora_viewer+0x3005')))) 'A malformed size is not a known kind.'

    # Without symbols: offsets of this exact build.
    $bare = Get-SymbolizedFrames $r $null
    $bareSig = Get-CrashSignature $r $bare
    Assert-Triage ((@($bareSig.Frames)[0]) -eq "unsymbolized $id" -and $bareSig.Id -ne $sig.Id) 'Without symbols the signature must name the build.'
    Assert-Triage ($null -eq (Get-TriageTitle $r $bareSig)) 'Without symbols the title stays as the viewer wrote it.'

    # A thread of another program's DLL, with no frame of the viewer (#3006,
    # #2361): signed by that module's offsets and its own debug id, whatever
    # the viewer's build.
    $hookStack = @('00 osmimhk64+0x40835', '01 osmimhk64+0x3eed3', '02 osmimhk64+0x77c42', '03 osmimhk64+0x71d1c', '04 kernel32+0x2dda7', '05 ntdll+0x7ee4c')
    $hookId = '55CE45CBC86A47389529E1ABEDFC1BE61'
    $hookReport = (New-Report 'Native exception 0xC0000005' $hookStack) -replace '(kernelbase id=\S+ code=\S+)', "`$1`nosmimhk64 id=$hookId code=69A5F5AA11d000"
    $hook = Read-CrashReport $hookReport
    $hookSig = Get-CrashSignature $hook (Get-SymbolizedFrames $hook $symFile)
    Assert-Triage ((@($hookSig.Frames) -join '|') -eq 'osmimhk64+0x40835|osmimhk64+0x3eed3|osmimhk64+0x77c42') "Unexpected foreign module signature frames: $(@($hookSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $hook $hookSig) -eq 'Crash: native exception 0xC0000005 in osmimhk64+0x40835') 'A foreign module crash is titled by its place.'
    $otherBuild = Read-CrashReport ($hookReport -replace $id, '00112233445566778899AABBCCDDEEFF1')
    Assert-Triage ((Get-CrashSignature $otherBuild (Get-SymbolizedFrames $otherBuild $null)).Id -eq $hookSig.Id) 'The same DLL crash under another viewer build must be the same crash.'
    $otherDll = Read-CrashReport ($hookReport -replace $hookId, '11111111111111111111111111111111A')
    Assert-Triage ((Get-CrashSignature $otherDll (Get-SymbolizedFrames $otherDll $null)).Id -ne $hookSig.Id) 'Another version of the DLL is another crash.'
    $otherPlace = Read-CrashReport ($hookReport -replace '0x40835', '0x41000')
    Assert-Triage ((Get-CrashSignature $otherPlace (Get-SymbolizedFrames $otherPlace $null)).Id -ne $hookSig.Id) 'Another place in the DLL is another crash, even on the same build.'
    $codeOnlyReport = $hookReport -replace " id=$hookId", ''
    $codeOnly = Read-CrashReport $codeOnlyReport
    $codeSig = Get-CrashSignature $codeOnly (Get-SymbolizedFrames $codeOnly $null)
    Assert-Triage (-not $codeSig.UnidentifiedModule) 'A module with a code ID can be deduplicated.'
    $otherCode = Read-CrashReport ($codeOnlyReport -replace '69A5F5AA11d000', '69A5F5AB11d000')
    Assert-Triage ((Get-CrashSignature $otherCode (Get-SymbolizedFrames $otherCode $null)).Id -ne $codeSig.Id) 'Distinct code IDs must keep the reports apart.'
    $unknown = Read-CrashReport ($codeOnlyReport -replace 'osmimhk64 code=69A5F5AA11d000', 'osmimhk64')
    $unknownFrames = Get-SymbolizedFrames $unknown $null
    $unknownSig = Get-CrashSignature $unknown $unknownFrames
    Assert-Triage $unknownSig.UnidentifiedModule 'A module without a debug or code ID needs manual triage.'
    Assert-Triage (-not (Get-TriageSignature (Format-TriageSection $unknownFrames '' $unknownSig))) 'An unknown module must not become a reference for automatic duplicate closure.'
    Assert-Triage (-not (Test-SignatureUsable $unknownSig)) 'An unknown module must not look for duplicates.'

    # How the stack walk ended: a fixed row, its first words read.
    $cutRow = '| Stack walk | cut short: the crash handler stopped while writing it |'
    Assert-Triage ($null -eq $r.Walk) 'A report without the row does not say how its walk ended.'
    foreach ($case in @(
            @('| Stack walk | finished |', 'finished'),
            @($cutRow, 'cut short'),
            @('| Stack walk | stopped early: a frame in no module |', 'stopped early'),
            @('| Stack walk | finished, trust me <b> |', $null),
            @('| Stack walk | complete |', $null))) {
        $walk = (Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 ?') $case[0])).Walk
        Assert-Triage ($walk -eq $case[1]) "Row $($case[0]) must read as $($case[1]), not $walk."
    }
    # A walk from a fault in no module, cut short after the caller: one
    # frame to sign, the triage leaves it to a person.
    $cut = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 ?', '01 aurora_viewer+0x2011') $cutRow)
    $cutFrames = Get-SymbolizedFrames $cut $symFile
    $cutSig = Get-CrashSignature $cut $cutFrames
    Assert-Triage ((@($cutSig.Frames) -join '|') -eq 'aurora_viewer::run::closure' -and $cutSig.IncompleteStack) 'A stack cut short before three frames must not be signed by them.'
    Assert-Triage (-not (Test-SignatureUsable $cutSig)) 'A stack cut short must not look for duplicates.'
    Assert-Triage (-not (Test-SignatureUsable (Get-ReportSignature $cut $cutFrames))) 'The runner''s signature of a stack cut short must not look for duplicates.'
    $cutFreeze = Read-CrashReport (New-Report 'Freeze' @('00 aurora_viewer+0x2011') $cutRow)
    Assert-Triage (Get-ReportSignature $cutFreeze (Get-SymbolizedFrames $cutFreeze $symFile)).IncompleteStack 'A freeze stack cut short before three frames must not be signed by them.'
    $cutSection = Format-TriageSection $cutFrames 'Aurora-Viewer-v0.8.0-windows-x64-symbols.zip' $cutSig
    Assert-Triage (-not (Get-TriageSignature ("x`n" + $cutSection + "`n"))) 'A stack cut short must not become a reference for automatic duplicate closure.'
    Assert-Triage ($cutSection.Contains('The stack walk did not finish (cut short) and leaves fewer than 3 frames to sign. Check duplicates manually.')) "The section must say why: $cutSection"
    Assert-Triage ((Get-TriageTitle $cut $cutSig) -eq 'Crash: native exception 0xC0000005 in aurora_viewer::run::closure') 'A stack cut short is still titled by its first frame.'
    $early = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 ?', '01 aurora_viewer+0x2011') '| Stack walk | stopped early: a frame in no module |')
    Assert-Triage (Get-CrashSignature $early (Get-SymbolizedFrames $early $symFile)).IncompleteStack 'A stack stopped early before three frames must not be signed by them.'
    # The same frames from a walk that finished: signed as before.
    $whole = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 ?', '01 aurora_viewer+0x2011') '| Stack walk | finished |')
    $wholeSig = Get-CrashSignature $whole (Get-SymbolizedFrames $whole $symFile)
    Assert-Triage (-not $wholeSig.IncompleteStack -and (Test-SignatureUsable $wholeSig) -and $wholeSig.Id -eq $cutSig.Id) 'A finished walk is signed by its frames, however few.'
    $unsaid = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 ?', '01 aurora_viewer+0x2011'))
    Assert-Triage (Test-SignatureUsable (Get-CrashSignature $unsaid (Get-SymbolizedFrames $unsaid $symFile))) 'A report that does not say how its walk ended is signed as before.'
    # Three frames or more above the end: the signature reads them all.
    $deep = Read-CrashReport ($native -replace '(\| GPU \|[^\n]*\n)', "`$1| Stack walk | stopped early: a frame base outside the stack |`n")
    Assert-Triage ($deep.Walk -eq 'stopped early') 'The row must be read among the others.'
    $deepSig = Get-CrashSignature $deep (Get-SymbolizedFrames $deep $symFile)
    Assert-Triage (-not $deepSig.IncompleteStack -and $deepSig.Id -eq $sig.Id) 'A stack stopped below its first three frames keeps their signature.'
    # Without symbols: the offsets of the viewer it holds, the build apart.
    $cutBare = Get-CrashSignature $cut (Get-SymbolizedFrames $cut $null)
    Assert-Triage $cutBare.IncompleteStack 'An unsymbolized stack cut short before three of its frames must not be signed by them.'
    $deepBare = Get-CrashSignature $deep (Get-SymbolizedFrames $deep $null)
    Assert-Triage (-not $deepBare.IncompleteStack) 'An unsymbolized stack with three of its frames keeps their signature.'
    # Another program's module, cut short after one of its frames.
    $hookCut = Read-CrashReport (($hookReport -replace '(\| GPU \|[^\n]*\n)', "`$1$cutRow`n") -replace '(?s)```text\r?\n00 osmimhk64.*?```', "``````text`n00 osmimhk64+0x40835`n``````")
    $hookCutSig = Get-CrashSignature $hookCut (Get-SymbolizedFrames $hookCut $null)
    Assert-Triage ((@($hookCutSig.Frames) -join '|') -eq 'osmimhk64+0x40835' -and $hookCutSig.IncompleteStack) "A foreign module's stack cut short must not be signed by its first frame ($(@($hookCutSig.Frames) -join '|'))."
    # Only system frames: still the viewer build's signature, as before.
    $systemOnly = Read-CrashReport (New-Report 'Native exception 0xC0000005' @('00 kernelbase+0x1234', '01 ntdll+0x7ee4c'))
    Assert-Triage ((@((Get-CrashSignature $systemOnly (Get-SymbolizedFrames $systemOnly $null)).Frames)[0]) -eq "unsymbolized $id") 'A stack of system frames alone keeps the build signature.'

    # The section: added once, replaced on a new run, the report kept.
    $section = Format-TriageSection $frames 'Aurora-Viewer-v0.8.0-windows-x64-symbols.zip' $sig
    $body = Merge-TriageSection $native $section
    Assert-Triage ($body.StartsWith($native.TrimEnd()) -and $body.Contains("<!-- crash-signature: $($sig.Id) -->")) 'The section must follow the report.'
    $again = Merge-TriageSection $body (Format-TriageSection $bare $null $bareSig)
    Assert-Triage (([regex]::Matches($again, [regex]::Escape($TriageStart))).Count -eq 1 -and -not $again.Contains($sig.Id)) 'A new run must replace the section.'
    Assert-Triage ((Read-CrashReport $body).Frames.Count -eq 5) 'The added section must not be read as the report.'

    # The signature is read from the triage's own section only.
    Assert-Triage ((Get-TriageSignature $body) -eq $sig.Id) 'The section must give its signature.'
    Assert-Triage ((Get-TriageSignature ($body.Replace("`n", "`r`n"))) -eq $sig.Id) 'A body saved with CRLF must give its signature.'
    $typed = "Any issue`n<!-- crash-signature: $($sig.Id) -->`n"
    Assert-Triage ($null -eq (Get-TriageSignature $typed)) 'A marker outside a triage section must not count.'
    $inReport = Merge-TriageSection ($native + "`n<!-- crash-signature: $($sig.Id) -->`n") (Format-TriageSection $bare $null $bareSig)
    Assert-Triage ((Get-TriageSignature $inReport) -eq $bareSig.Id) 'A marker in the report must not count, only the triage one.'
    # A section already in a new report (a lone end marker before it, or a
    # whole fake one) is replaced by the triage, not kept next to it.
    $fake = "$TriageEnd`n$TriageStart`n<!-- crash-signature: $($sig.Id) -->`n$TriageEnd"
    $forged = Merge-TriageSection ($native + "`n" + $fake) (Format-TriageSection $bare $null $bareSig)
    Assert-Triage ((Get-TriageSignature $forged) -eq $bareSig.Id -and -not $forged.Contains($sig.Id)) 'A section written in the report must be replaced.'
    $unclosed = "$TriageStart`n<!-- crash-signature: $($sig.Id) -->`n"
    Assert-Triage ($null -eq (Get-TriageSignature ($native + $unclosed))) 'A section without its end must not count.'

    # Duplicates: the lowest other open issue the triage signed with the
    # same signature.
    $signed = @($TriagedLabel, 'world')
    $issues = @(
        @{ Number = 30; Body = $body; Labels = $signed },
        @{ Number = 12; Body = $body; Labels = $signed },
        @{ Number = 40; Body = $body; Labels = $signed },
        @{ Number = 5; Body = $native; Labels = $signed },
        @{ Number = 6; Body = $null; Labels = $signed })
    Assert-Triage ((Find-DuplicateIssue $issues $sig.Id 40) -eq 12) 'The first open issue must be the reference.'
    Assert-Triage ($null -eq (Find-DuplicateIssue $issues $sig.Id 12 | Where-Object { $_ -lt 12 })) 'The reference itself has no earlier duplicate.'
    Assert-Triage ($null -eq (Find-DuplicateIssue $issues 'ffffffffffffffff' 40)) 'Another signature is a new crash.'
    # Not signed by the triage: never a reference, even with the same body.
    $unsigned = @(
        @{ Number = 2; Body = $body; Labels = @('world') },
        @{ Number = 3; Body = $body },
        @{ Number = 4; Body = $typed; Labels = $signed },
        @{ Number = 12; Body = $body; Labels = $signed })
    Assert-Triage ((Find-DuplicateIssue $unsigned $sig.Id 40) -eq 12) 'An issue without the label or the section must not be the reference.'
    Assert-Triage ($null -eq (Find-DuplicateIssue @($unsigned[0], $unsigned[1], $unsigned[2]) $sig.Id 40)) 'Unsigned issues must leave a new crash new.'
    # A GPU loss: grouped by card family, kind of loss and system, not by
    # its stack (the driver's submission), its version or its driver.
    $dot = [char]0x00B7
    $hangRow = '| GPU work at the loss | last submission frame 601, 1.101 s before, not finished, frame 599 finished 1.103 s before, a hang (the driver reset the card while that frame ran); noticed after about 1 s (detection latency; actual hang duration unknown) |'
    $lost = Read-CrashReport (New-Report 'GPU device lost' @('00 kernelbase+0x2dda7', '01 aurora_viewer+0x1015') "| Risk factors | contact shadows $dot GTAO $dot session 316s |`n$hangRow")
    Assert-Triage ($lost.Kind -eq 'GPU device lost') 'A GPU loss report must be read.'
    Assert-Triage ($lost.Risk -eq "contact shadows $dot GTAO $dot session 316s") "The risk factors must be read ($($lost.Risk))."
    $lostSig = Get-ReportSignature $lost (Get-SymbolizedFrames $lost $symFile)
    Assert-Triage ($lostSig.Grouped -and (@($lostSig.Frames) -join '|') -eq 'GPU device lost|NVIDIA RTX 40|hang|Windows') "Unexpected GPU loss keys: $(@($lostSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $lost $lostSig) -eq 'Crash: GPU device lost, NVIDIA RTX 40, hang (Windows)') "Unexpected GPU loss title: $(Get-TriageTitle $lost $lostSig)"
    $sameGroup = (New-Report 'GPU device lost' @('00 aurora_viewer+0x2011') $hangRow).Replace('| Version | 0.8.0 |', '| Version | 0.9.6 |').Replace('RTX 4070 (Vulkan, driver NVIDIA 581.57)', 'RTX 4060 Ti (Vulkan, driver NVIDIA 621.14)')
    $sameSig = Get-ReportSignature (Read-CrashReport $sameGroup) @()
    Assert-Triage ($sameSig.Id -eq $lostSig.Id) 'Another version, driver, card of the family or stack must stay in the group.'
    $fault = Read-CrashReport (New-Report 'GPU device lost' @('00 aurora_viewer+0x1015') '| GPU work at the loss | last submission frame 12, 0.008 s before, not finished, frame 11 finished 0.009 s before, a fault in the work of that frame (not a hang) |')
    Assert-Triage ((Get-ReportSignature $fault @()).Frames[2] -eq 'fault') 'A fault is told from a hang.'
    $stall = Read-CrashReport (New-Report 'GPU device lost' @('00 aurora_viewer+0x1015') '| GPU work at the loss | last submission frame 105, 0.005 s before, not finished, frame 100 finished 2.267 s before, a hang (the card had finished nothing for 0.5 s or more) |')
    Assert-Triage ((Get-ReportSignature $stall @()).Frames[2] -eq 'hang') 'A GPU that finished nothing is a hang, however fresh the last submission.'
    $start = Read-CrashReport (New-Report 'GPU device lost' @() '| GPU work at the loss | nothing submitted yet (lost while starting) |')
    $startKind = Read-CrashReport (New-Report 'GPU device lost at startup' @())
    Assert-Triage ((Get-ReportSignature $start @()).Id -eq (Get-ReportSignature $startKind @()).Id) 'A loss before the first submission is a loss at startup.'
    Assert-Triage ((Get-ReportSignature $start @()).Id -ne $lostSig.Id) 'A loss at startup is not a hang.'
    $bare = Read-CrashReport (New-Report 'GPU device lost' @())
    Assert-Triage ((Get-ReportSignature $bare @()).Frames[2] -eq 'loss not described') 'A loss without its work row has its own group.'
    $linux = Read-CrashReport ((New-Report 'GPU device lost' @() $hangRow).Replace('Windows 11 Pro (26200, x86_64)', 'Linux (CachyOS Linux rolling) (7.0.1, x86_64)'))
    Assert-Triage ((Get-ReportSignature $linux @()).Id -ne $lostSig.Id) 'The same card on another system is another group.'
    # The triage's endings are the viewer's (GPU_WORK_VERDICTS, in its order).
    $deviceLost = [IO.File]::ReadAllText("$PSScriptRoot/../crates/aurora-render/src/device_lost.rs")
    $listed = [regex]::Match($deviceLost, '(?s)pub const GPU_WORK_VERDICTS: .*?= \[(.*?)\n\];').Groups[1].Value
    $viewerEndings = @([regex]::Matches($listed, '(?m)^\s*"([^"]+)",') | ForEach-Object { $_.Groups[1].Value })
    $endings = @($GpuLossEndings | ForEach-Object { $_.Ending })
    Assert-Triage ($viewerEndings.Count -gt 0 -and ($viewerEndings -join '|') -ceq ($endings -join '|')) "The viewer's endings of a loss ($($viewerEndings -join ', ')) must be the triage's ($($endings -join ', '))."
    # Each ending has its kind, with or without the note the viewer adds.
    $workRow = '| GPU work at the loss | last submission frame 44795, 12.988 s before, finished, frame 44795 finished 3.456 s before, {0} |'
    $kinds = @('fault after its frame', 'hang', 'fault', 'hang or fault', 'hang')
    $byEnding = @()
    for ($i = 0; $i -lt $viewerEndings.Count; $i++) {
        foreach ($note in @('', '; noticed after about 1 s (detection latency; actual hang duration unknown)')) {
            $read = Get-ReportSignature (Read-CrashReport (New-Report 'GPU device lost' @() ($workRow -f "$($viewerEndings[$i])$note"))) @()
            Assert-Triage ($read.Frames[2] -eq $kinds[$i]) "The ending '$($viewerEndings[$i])$note' must be read as $($kinds[$i]) ($($read.Frames[2]))."
        }
        $byEnding += $read.Id
    }
    Assert-Triage (@($byEnding | Sort-Object -Unique).Count -eq 4 -and $byEnding[1] -eq $byEnding[4]) 'Each kind of loss is its own group, the two hangs one.'
    Assert-Triage ($byEnding[1] -eq $lostSig.Id) 'The hangs keep the signature of the issues already filed.'
    $unknown = Read-CrashReport (New-Report 'GPU device lost' @() ($workRow -f 'an ending of a later version'))
    Assert-Triage ((Get-ReportSignature $unknown @()).Id -eq (Get-ReportSignature $bare @()).Id) 'An ending the triage does not know is a loss not described.'

    # The issues signed before the triage told these two kinds apart keep
    # that signature: each is still the reference of its own kind, and of
    # no other. The ids are those of issues filed then (RTX 50, RX 7000).
    $filed = @(
        @{ Gpu = 'NVIDIA GeForce RTX 5090 (Vulkan, driver NVIDIA 621.01, memory 32187 MB dedicated)'; Id = '5d0266431ee56473' },
        @{ Gpu = 'AMD Radeon RX 7900 XTX (Vulkan, driver AMD 25.11.1)'; Id = '74955fdd4b6636fb' })
    foreach ($old in $filed) {
        $after = (New-Report 'GPU device lost' @() ($workRow -f $viewerEndings[0])).Replace('NVIDIA GeForce RTX 4070 (Vulkan, driver NVIDIA 581.57)', $old.Gpu)
        Assert-Triage ((Get-UndescribedSignatureId (Read-CrashReport $after)) -eq $old.Id) "The former signature must be the one filed ($($old.Gpu))."
    }
    function New-SignedIssue([int]$Number, [string]$Text, [string]$Id) {
        $section = Format-TriageSection @() $null @{ Id = $Id; Frames = @('GPU device lost'); Grouped = $true }
        @{ Number = $Number; Body = (Merge-TriageSection $Text $section); Labels = $signed }
    }
    $afterText = New-Report 'GPU device lost' @() ($workRow -f $viewerEndings[0])
    $eitherText = New-Report 'GPU device lost' @() ($workRow -f $viewerEndings[3])
    $afterReport = Read-CrashReport $afterText
    $eitherReport = Read-CrashReport $eitherText
    $bareText = New-Report 'GPU device lost' @()
    $bareId = (Get-ReportSignature $bare @()).Id
    $afterId = (Get-ReportSignature $afterReport @()).Id
    $eitherId = (Get-ReportSignature $eitherReport @()).Id
    Assert-Triage ((Get-UndescribedSignatureId $afterReport) -eq $bareId -and (Get-UndescribedSignatureId $eitherReport) -eq $bareId) 'Both kinds were signed as not described.'
    foreach ($same in @($lost, $fault, $stall, $start, $startKind)) {
        Assert-Triage ($null -eq (Get-UndescribedSignatureId $same)) 'The other losses keep their signature.'
    }
    $formerIssues = @(
        (New-SignedIssue 24 $bareText $bareId), (New-SignedIssue 21 $eitherText $bareId),
        (New-SignedIssue 22 $afterText $bareId), (New-SignedIssue 23 $afterText $afterId))
    Assert-Triage ((Find-DuplicateIssue $formerIssues $afterId 50 $afterReport) -eq 22) 'A fault after its frame must join the open issue signed before.'
    Assert-Triage ((Find-DuplicateIssue $formerIssues $eitherId 50 $eitherReport) -eq 21) 'An undecided loss must join its own open issue, not the other kind''s.'
    Assert-Triage ((Find-DuplicateIssue $formerIssues $bareId 50 $bare) -eq 24) 'A loss without its row joins an issue without it, not one signed alike before.'
    Assert-Triage ($null -eq (Find-DuplicateIssue @($formerIssues[0], $formerIssues[2]) $eitherId 50 $eitherReport)) 'An issue of another kind signed alike must not be the reference.'
    Assert-Triage ($null -eq (Find-DuplicateIssue @($formerIssues[2]) $afterId 22 $afterReport)) 'An issue triaged again is not its own duplicate.'
    Assert-Triage ($null -eq (Find-DuplicateIssue @(@{ Number = 22; Body = $formerIssues[2].Body; Labels = @() }) $afterId 50 $afterReport)) 'An issue without the label is no reference, signed before or not.'

    # The render pass the card stopped in, where the report names one.
    $passRow = '| GPU pass at the first loss | {0} |'
    $inPass = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f 'the ray-traced passes [ray-traced]')")
    $inPassSig = Get-ReportSignature $inPass @()
    Assert-Triage ((@($inPassSig.Frames) -join '|') -eq 'GPU device lost|NVIDIA RTX 40|hang|pass ray-traced|Windows') "GPU loss in a pass keys: $(@($inPassSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $inPass $inPassSig) -eq 'Crash: GPU device lost, NVIDIA RTX 40, hang, pass ray-traced (Windows)') "GPU loss in a pass title: $(Get-TriageTitle $inPass $inPassSig)"
    $inScene = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f 'scene pass A (sky, terrain, objects, far terrain) [scene-a]')")
    Assert-Triage ((Get-ReportSignature $inScene @()).Frames[3] -eq 'pass scene-a') 'A pass whose name has brackets of its own must be read.'
    $between = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f "after the frame's last pass, or at the next frame's start (the markers cannot tell which)")")
    Assert-Triage ((Get-ReportSignature $between @()).Frames[3] -eq 'between frames') 'A loss between two frames has its own group.'
    Assert-Triage (@($inPassSig.Id, (Get-ReportSignature $inScene @()).Id, (Get-ReportSignature $between @()).Id, $lostSig.Id | Sort-Object -Unique).Count -eq 4) 'Each pass is its own group.'
    # A row without a pass, or with one the viewer never writes, keeps the
    # group of the reports without the row.
    foreach ($noPass in @(
            'asked for; the driver does not offer them', 'asked for; this device opened without them', 'on; not read yet',
            'on; not saved at the loss', 'not read: the loss was simulated', 'not read: Vulkan did not confirm the loss',
            'none: no pass had finished', 'unreadable: values no frame sent',
            'the ray-traced passes [evil]', 'the ray-traced passes [RAY-TRACED]', '<img src=x> [ray-traced] x', '[ray-traced]')) {
        $without = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f $noPass)")
        Assert-Triage ((Get-ReportSignature $without @()).Id -eq $lostSig.Id) "A report without a pass ($noPass) must stay in the group of those before the row."
    }
    # The pass of a loss after a recovery, where the first loss names none.
    $laterRow = '| GPU pass at a later loss | {0} |'
    $later = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($laterRow -f 'loss 2: the ray-traced passes [ray-traced]')")
    Assert-Triage ((Get-ReportSignature $later @()).Id -eq $inPassSig.Id) 'A pass named at a later loss groups as one named at the first.'
    $laterBetween = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($laterRow -f "loss 3: after the frame's last pass, or at the next frame's start (the markers cannot tell which)")")
    Assert-Triage ($laterBetween.GpuPass -ceq 'between frames') 'A later loss between two frames must be read.'
    $both = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f 'the ray-traced passes [ray-traced]')`n$($laterRow -f 'loss 2: scene pass A [scene-a]')")
    Assert-Triage ($both.GpuPass -ceq 'pass ray-traced') 'The first loss''s pass goes before a later one''s.'
    $unread = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f 'not read: Vulkan did not confirm the loss')`n$($laterRow -f 'loss 2: scene pass A [scene-a]')")
    Assert-Triage ($unread.GpuPass -ceq 'pass scene-a') 'A first loss without a pass leaves it to the later one.'
    foreach ($noPass in @('loss 2: on; not read yet', 'loss 2: not read: Vulkan did not confirm the loss', 'the ray-traced passes [ray-traced]', 'loss x: the ray-traced passes [ray-traced]', 'loss 2: the ray-traced passes [evil]')) {
        $without = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($laterRow -f $noPass)")
        Assert-Triage ((Get-ReportSignature $without @()).Id -eq $lostSig.Id) "A later loss without a pass ($noPass) must stay in the group of those before the row."
    }
    $startPass = Read-CrashReport (New-Report 'GPU device lost' @() "| GPU work at the loss | nothing submitted yet (lost while starting) |`n$($passRow -f 'the ray-traced passes [ray-traced]')")
    Assert-Triage ((Get-ReportSignature $startPass @()).Id -eq (Get-ReportSignature $startKind @()).Id) 'A loss at startup has no pass.'
    # The triage's list is the viewer's (PASSES, in its order).
    $model = [IO.File]::ReadAllText("$PSScriptRoot/../crates/aurora-render/src/gpu_diagnostics/model.rs")
    $listed = [regex]::Match($model, '(?s)const PASSES: .*?= \[(.*?)\n\];').Groups[1].Value
    $viewerPasses = @([regex]::Matches($listed, '(?m)^\s*\("([^"]+)",') | ForEach-Object { $_.Groups[1].Value })
    Assert-Triage ($viewerPasses.Count -gt 0 -and ($viewerPasses -join '|') -ceq ($GpuPasses -join '|')) "The viewer's passes ($($viewerPasses -join ', ')) must be the triage's ($($GpuPasses -join ', '))."
    foreach ($pass in $viewerPasses) {
        $read = Read-CrashReport (New-Report 'GPU device lost' @() "$hangRow`n$($passRow -f "its name [$pass]")")
        Assert-Triage ($read.GpuPass -ceq "pass $pass") "The pass $pass must be read ($($read.GpuPass))."
    }
    # A row the user pasted above the viewer's report is not this report's.
    $pasted = ($passRow -f 'the ray-traced passes [ray-traced]') + "`n`n"
    foreach ($own in @($hangRow, "$hangRow`n$($passRow -f 'none: no pass had finished')")) {
        $quoting = Read-CrashReport ($pasted + (New-Report 'GPU device lost' @() $own))
        Assert-Triage ((Get-ReportSignature $quoting @()).Id -eq $lostSig.Id) 'A row above the marker must not be read.'
    }
    $section = Format-TriageSection @() $null $lostSig
    Assert-Triage ($section.Contains('Grouped by card family') -and (Get-TriageSignature ("x`n" + $section + "`n")) -eq $lostSig.Id) 'A grouped section must say so and give its signature.'
    $hostileRisk = Read-CrashReport (New-Report 'GPU device lost' @() '| Risk factors | <img src=x> |')
    Assert-Triage ($null -eq $hostileRisk.Risk) 'Malformed risk factors must be dropped.'
    foreach ($case in @(
            @('NVIDIA GeForce RTX 3060 Ti (Vulkan, driver NVIDIA 621.14, memory 8192 MB dedicated)', 'NVIDIA RTX 30'),
            @('NVIDIA GeForce RTX 4060 Laptop GPU (Vulkan)', 'NVIDIA RTX 40 laptop'),
            @('NVIDIA GeForce GTX 1660 SUPER', 'NVIDIA GTX 16'),
            @('NVIDIA GeForce GTX 960', 'NVIDIA GTX 900'),
            @('NVIDIA RTX A4500', 'NVIDIA RTX workstation'),
            @('NVIDIA RTX 2000 Ada Generation', 'NVIDIA RTX workstation'),
            @('AMD Radeon RX 9070 XT (Vulkan, driver AMD proprietary driver 26.10.2 (LLPC), memory 16304 MB dedicated)', 'AMD RX 9000'),
            @('AMD Radeon RX 580 Series', 'AMD RX 500'),
            @('AMD Radeon(TM) Graphics (Vulkan)', 'AMD integrated'),
            @('AMD Radeon (TM) Graphics (Vulkan, driver AMD proprietary driver 25.8.1 (AMD proprietary shader compiler), memory 2816 MB dedicated + 14542 MB shared)', 'AMD integrated'),
            @('Intel (R) Arc (TM) A770 Graphics (Vulkan)', 'Intel Arc'),
            @('AMD Radeon 780M Graphics', 'AMD integrated'),
            @('Intel(R) Iris(R) Xe Graphics', 'Intel integrated'),
            @('Intel(R) Arc(TM) A770 Graphics', 'Intel Arc'),
            @('Apple M2 Pro', 'Apple M2'),
            @('no discrete GPU visible to Vulkan on a hybrid PC the NVIDIA Control Panels Preferred graphics processor for aurora-viewer.exe', 'no discrete GPU visible'),
            @('', 'unknown GPU'),
            @('Some Card 9000', 'other GPU'))) {
        Assert-Triage ((Get-GpuFamily $case[0]) -eq $case[1]) "GPU $($case[0]) must be $($case[1]), not $(Get-GpuFamily $case[0])."
    }
    # An unexpected shutdown: how it ended and the window, on top of the card.
    $together = '| End of session | not seen: the viewer and its watcher stopped together (process tree ended, or Windows stopped) |'
    $shutdown = Read-CrashReport (New-Report 'Unexpected shutdown' @() "$together`n| Window | answering until the end |")
    $shutdownSig = Get-ReportSignature $shutdown @()
    Assert-Triage ((@($shutdownSig.Frames) -join '|') -eq 'unexpected shutdown|NVIDIA RTX 40|viewer and watcher stopped together|window answering|Windows') "Unexpected shutdown keys: $(@($shutdownSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $shutdown $shutdownSig) -eq 'Crash: unexpected shutdown, NVIDIA RTX 40, viewer and watcher stopped together, window answering (Windows)') 'Unexpected shutdown title.'
    $killed = Read-CrashReport (New-Report 'Unexpected shutdown' @() "| Exit code | 0x00000001 (ended from outside, as by Task Manager, or exit(1)) |`n| Window | never shown |")
    Assert-Triage ((@((Get-ReportSignature $killed @()).Frames) -join '|') -eq 'unexpected shutdown|NVIDIA RTX 40|ended from outside|window never shown|Windows') 'An exit from outside has its own group.'
    # A meaning the viewer gives a code later keeps the code's group: the
    # reports of older versions show the bare code.
    $hung = Read-CrashReport (New-Report 'Unexpected shutdown' @() "| Exit code | 0xCFFFFFFF (ended by Windows as not responding) |`n| Window | answering until the end |")
    $hungBare = Read-CrashReport (New-Report 'Unexpected shutdown' @() "| Exit code | 0xCFFFFFFF |`n| Window | answering until the end |")
    Assert-Triage ((@((Get-ReportSignature $hung @()).Frames) -join '|') -eq 'unexpected shutdown|NVIDIA RTX 40|exit code 0xCFFFFFFF|window answering|Windows') "A named exit code keys: $(@((Get-ReportSignature $hung @()).Frames) -join '|')"
    Assert-Triage ((Get-ReportSignature $hung @()).Id -eq (Get-ReportSignature $hungBare @()).Id) 'A named exit code is the group of the bare one.'
    $hungPass = Read-CrashReport (New-Report 'Unexpected shutdown' @() "| Exit code | 0xCFFFFFFF |`n| Window | answering until the end |`n$($passRow -f 'the ray-traced passes [ray-traced]')")
    Assert-Triage ((Get-ReportSignature $hungPass @()).Id -eq (Get-ReportSignature $hungBare @()).Id) 'The pass of a recovered loss does not group a shutdown.'
    $restart = Read-CrashReport (New-Report 'Unexpected shutdown' @() '| End of session | not seen: Windows started again right after (system crash, power loss or forced restart) |')
    Assert-Triage ((Get-ReportSignature $restart @()).Frames[2] -eq 'system restarted') 'A restart of the system has its own group.'
    Assert-Triage ((Get-ReportSignature $restart @()).Id -ne $shutdownSig.Id -and $shutdownSig.Id -ne $lostSig.Id) 'Each way of ending is its own group.'
    $oomKill = Read-CrashReport (New-Report 'Unexpected shutdown' @() '| End of session | seen in the kernel log: the out-of-memory killer ended the viewer |')
    Assert-Triage ((Get-ReportSignature $oomKill @()).Frames[2] -eq 'out-of-memory kill') "An out-of-memory kill keys: $(@((Get-ReportSignature $oomKill @()).Frames) -join '|')"
    # Linux, where the kernel's line is read: a control group's limit keys the same.
    $cgroupKill = Read-CrashReport ((New-Report 'Unexpected shutdown' @() '| End of session | seen in the kernel log: the out-of-memory killer ended the viewer at its memory limit (control group) |') -replace 'Windows 11 Pro \(26200, x86_64\)', 'Linux (Arch Linux) (7.3.8, x86_64)')
    $cgroupFrames = @((Get-ReportSignature $cgroupKill @()).Frames)
    Assert-Triage ($cgroupFrames[2] -eq 'out-of-memory kill' -and $cgroupFrames[-1] -eq 'Linux') "A control group's limit on Linux keys: $($cgroupFrames -join '|')"
    # A window that froze while the system thrashed, then the kill: grouped
    # with the kills, not by the stack it waited in.
    $killedFrozen = Read-CrashReport (New-Report 'Freeze' @('00 aurora_viewer+0x3005', '01 aurora_viewer+0x2011') "| End of session | seen in the kernel log: the out-of-memory killer ended the viewer |`n| Window | not answering for about 30 s at the end |")
    $killedFrozenSig = Get-ReportSignature $killedFrozen (Get-SymbolizedFrames $killedFrozen $symFile)
    Assert-Triage ((@($killedFrozenSig.Frames) -join '|') -eq 'unexpected shutdown|NVIDIA RTX 40|out-of-memory kill|window not answering|Windows') "A frozen window the killer ended keys: $(@($killedFrozenSig.Frames) -join '|')"
    Assert-Triage ((Get-TriageTitle $killedFrozen $killedFrozenSig) -eq 'Crash: unexpected shutdown, NVIDIA RTX 40, out-of-memory kill, window not answering (Windows)') 'A frozen window the killer ended has the kills'' title.'
    $killedStalled = Read-CrashReport (New-Report 'GPU not responding' @('00 aurora_viewer+0x3005', '01 aurora_viewer+0x2011') "| End of session | seen in the kernel log: the out-of-memory killer ended the viewer |`n| Window | not answering for about 30 s at the end |")
    $killedStalledSig = Get-ReportSignature $killedStalled (Get-SymbolizedFrames $killedStalled $symFile)
    Assert-Triage ((@($killedStalledSig.Frames) -join '|') -eq 'unexpected shutdown|NVIDIA RTX 40|out-of-memory kill|window not answering|Windows') "A GPU stall the killer ended keys: $(@($killedStalledSig.Frames) -join '|')"
    # A freeze the killer did not end keeps its stack.
    $frozen = Read-CrashReport (New-Report 'Freeze' @('00 aurora_viewer+0x3005', '01 aurora_viewer+0x2011') '| Window | not answering for about 30 s at the end |')
    Assert-Triage (-not (Get-ReportSignature $frozen (Get-SymbolizedFrames $frozen $symFile)).Grouped) 'A freeze without a kill is signed by its stack.'
    # A window that answered again just before the end stays with the
    # windows that answered: the same exit code keeps one group.
    $lateFreeze = Read-CrashReport (New-Report 'Unexpected shutdown' @() "| Exit code | 0xCFFFFFFF (ended by Windows as not responding) |`n| Window | answering again 1 s before the end, after not answering for about 12 s |")
    Assert-Triage ((Get-ReportSignature $lateFreeze @()).Frames[3] -eq 'window answering') "A late freeze keys: $(@((Get-ReportSignature $lateFreeze @()).Frames) -join '|')"
    Assert-Triage ((Get-ReportSignature $lateFreeze @()).Id -eq (Get-ReportSignature $hung @()).Id) 'A late freeze joins the group of the windows that answered.'
    Write-Host 'Crash triage tests passed.'
}
finally {
    Remove-Item -Recurse -Force $work
}
