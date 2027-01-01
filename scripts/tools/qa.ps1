# Rules of the QA routine (scripts/qa.ps1, .claude/skills/qa, HUMANS.md "The
# QA routine"): its scenes, which published versions it compares, what counts
# as a failure in a scene's log, what is taken out of the files before they
# are shared, and the report. Pure functions: nothing here starts a viewer,
# downloads or writes a file. scripts/qa.ps1 applies them,
# scripts/test-qa.ps1 tests them.
#
# The scenes and most of the checks come from the graphics test script that
# KuraiKitsune and a maintainer used by hand in December 2026.
#
# Needs scripts/tools/nightly.ps1 (the order of the versions).

# --- The scenes ----------------------------------------------------------------
# Name: also the name of the scene's files. Look: what a person looks at in its
# picture. Frames: when the picture is taken, 60 frames a second at best. Set:
# the scene's own variables (docs/TESTING.md). Mac: on a Mac only.
#
# AURORA_PROFILE is there where a check reads the settings the viewer drew
# with; the other scenes run without it, as users do. Deluxe waits longer: its
# ray traced light took up to 12 seconds to show, and at frame 700 one version
# could have it and the other not yet.
$QaScenes = @(
    @{ Name = 'plaza'; Title = 'Plaza, High preset'; Frames = 700; Set = @{ AURORA_PROFILE = '1' }
        Look = 'The square with its objects and avatars: nothing missing, black or grey.' }
    @{ Name = 'preset-potato'; Title = 'Plaza, Potato preset'; Frames = 700; Set = @{ AURORA_GRAPHICS_PRESET = 'potato'; AURORA_PROFILE = '1' }
        Look = 'The same square, plainer. Everything is still there.' }
    @{ Name = 'preset-low'; Title = 'Plaza, Low preset'; Frames = 700; Set = @{ AURORA_GRAPHICS_PRESET = 'low'; AURORA_PROFILE = '1' }
        Look = 'The same square. Everything is still there.' }
    @{ Name = 'preset-medium'; Title = 'Plaza, Medium preset'; Frames = 700; Set = @{ AURORA_GRAPHICS_PRESET = 'medium'; AURORA_PROFILE = '1' }
        Look = 'The same square. Everything is still there.' }
    @{ Name = 'preset-deluxe'; Title = 'Plaza, Deluxe preset'; Frames = 2400; Set = @{ AURORA_GRAPHICS_PRESET = 'deluxe'; AURORA_PROFILE = '1' }
        Look = 'The same square with the finest shadows. With ray tracing it is darker than High where little light gets: under the ring and on the back of the avatar.' }
    @{ Name = 'rain'; Title = 'Rain'; Frames = 1200; Set = @{ AURORA_RAIN = '1' }
        Look = 'Rain falling, wet and shiny ground, no rain under a roof.' }
    @{ Name = 'snow'; Title = 'Snow'; Frames = 1200; Set = @{ AURORA_SNOW = '1'; AURORA_SNOW_LYING = '0.6' }
        Look = 'Snow falling and lying on the ground, no holes or flat white patches.' }
    @{ Name = 'water-run'; Title = 'Running into the water'; Frames = 3000; Set = @{ AURORA_DEMO_WATER = 'medium:avatar:run' }
        Look = 'The avatar and the splashes and foam around it.' }
    @{ Name = 'sea'; Title = 'Sea'; Frames = 1000; Set = @{ AURORA_DEMO_WATER = 'medium:sea' }
        Look = 'Waves up to the horizon, no seams or square patches.' }
    @{ Name = 'wet'; Title = 'Wet avatars'; Frames = 1500; Set = @{ AURORA_DEMO_WATER = 'high:wet' }
        Look = 'Bathers with wet, shiny skin and clothes.' }
    @{ Name = 'studio'; Title = 'Avatar in the studio'; Frames = 700; Set = @{ AURORA_DEMO_AVATAR_STUDIO = '1' }
        Look = 'The avatar from close by: skin, eyes, hair and clothes.' }
    @{ Name = 'clouds'; Title = 'Clouds'; Frames = 900; Set = @{ AURORA_DEMO_CLOUDS = 'broken' }
        Look = 'Soft clouds, no stripes, blocks or grain.' }
    @{ Name = 'fog'; Title = 'Fog with neon lights'; Frames = 900; Set = @{ AURORA_DEMO_FOG = 'neon' }
        Look = 'Coloured light glowing in the fog, no hard edges in it.' }
    @{ Name = 'night'; Title = 'Night sky'; Frames = 700; Set = @{ AURORA_DEMO_NIGHT_SKY = 'real' }
        Look = 'Stars and the Milky Way.' }
    @{ Name = 'projectors'; Title = 'Shadows from several lights'; Frames = 900
        Set = @{ AURORA_DEMO_PROJECTOR = 'cluster'; AURORA_PROJECTOR_SHADOWS = '1'; AURORA_PROJECTOR_SHADOW_LIMIT = '12' }
        Look = 'Several lights, and each one throws its own shadows.' }
    @{ Name = 'mirror'; Title = 'Mirror (a photo in best quality)'; Frames = 1300; Set = @{ AURORA_DEMO_MIRROR = '1'; AURORA_DEMO_SNAPSHOT_FRAME = '900' }
        Look = 'The front of the avatar in the mirror.' }
    @{ Name = 'crowd'; Title = 'Crowd'; Frames = 900; Set = @{ AURORA_DEMO_CROWD = '40' }
        Look = 'Many avatars, all of them whole.' }
    @{ Name = 'rt-lamps'; Title = 'Ray traced lamps'; Frames = 900; Traced = $true
        Set = @{ AURORA_DEMO_LAMP_ROWS = '1'; AURORA_RT_SHADOWS = '1'; AURORA_RT_LIGHTS = '1' }
        Look = 'Soft shadows from every lamp, little grain.' }
    @{ Name = 'rt-glass'; Title = 'Ray traced stained glass'; Frames = 900; Traced = $true
        Set = @{ AURORA_DEMO_STAINED_GLASS = 'sun'; AURORA_RT_SHADOWS = '1'; AURORA_RT_GI = '1'; AURORA_RT_REFLECTIONS = '1' }
        Look = 'Coloured light on the floor behind the glass.' }
    @{ Name = 'upscaled'; Title = 'Upscaled picture'; Frames = 900; Set = @{ AURORA_AA = '7' }
        Look = 'The square again: sharp, no shimmering edges.' }
    @{ Name = 'metalfx'; Title = 'Upscaled by Apple MetalFX'; Frames = 900; Mac = $true; Set = @{ AURORA_AA = '7'; AURORA_METALFX = '1' }
        Look = 'The square again: sharp, no shimmering edges.' }
    @{ Name = 'resize'; Title = 'Window resized under MetalFX'; Frames = 1100; Mac = $true
        Set = @{ AURORA_AA = '7'; AURORA_METALFX = '1'; AURORA_DEMO_WINDOW_SIZE_SWITCH = '700:1280x720,710:1400x800' }
        Look = 'The square again, filling the whole window.' }
) | ForEach-Object { [pscustomobject]@{ Name = $_.Name; Title = $_.Title; Look = $_.Look; Frames = $_.Frames; Set = $_.Set; Mac = [bool]$_.Mac; Traced = [bool]$_.Traced } }

# The scenes of this computer, or those of them named in $Only, in the list's
# order. A name that is none of them stops the run: a scene left out by a typing
# error would read as tried.
function Select-QaScene([bool]$OnMac, [string[]]$Only) {
    $all = @($QaScenes | Where-Object { $OnMac -or -not $_.Mac })
    $wanted = @($Only | ForEach-Object { "$_".Split(',') } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    if (-not $wanted.Count) { return $all }
    $unknown = @($wanted | Where-Object { $all.Name -notcontains $_ })
    if ($unknown.Count) { throw "There is no scene called '$($unknown -join "', '")' here. The scenes are: $($all.Name -join ', ')." }
    @($all | Where-Object { $wanted -contains $_.Name })
}

# Every variable of a scene's run: the same for both versions. $Folder is where
# the run may write; $Picture is the scene's picture.
function Get-QaVariables($Scene, [string]$Folder, [string]$Picture) {
    $set = @{
        AURORA_DEMO = '1'; AURORA_SPLASH = '0'; AURORA_DEMO_MEDIA_PACK = 'declined'
        AURORA_GRAPHICS_PRESET = 'high'; AURORA_WINDOW_SIZE = '1280,800'; AURORA_FPS_LIMIT = '60'
        AURORA_DEMO_CRASH_DIR = (Join-Path $Folder 'crash')
        AURORA_CAPTURE = $Picture; AURORA_CAPTURE_FRAMES = "$($Scene.Frames)"; AURORA_CAPTURE_EXIT = '1'
    }
    foreach ($name in $Scene.Set.Keys) { $set[$name] = $Scene.Set[$name] }
    # Every graphics preset has mirrors off and no variable turns them on, but
    # a photo in best quality has them: the mirror's picture is that photo, not
    # the live view. The viewer names the file: it goes in a folder of its own.
    if ($Scene.Name -eq 'mirror') { $set.AURORA_DEMO_SNAPSHOT = "save-quality:1280x800:png:$(Join-Path $Folder 'photo')" }
    $set
}

# --- The versions --------------------------------------------------------------

# Whether $Path is in the folder $Dir (both whole paths).
function Test-QaInside([string]$Path, [string]$Dir) {
    $kind = if ((Get-QaSystem) -eq 'linux') { 'Ordinal' } else { 'OrdinalIgnoreCase' }
    [IO.Path]::GetFullPath($Path).StartsWith([IO.Path]::GetFullPath($Dir).TrimEnd('/', '\') + [IO.Path]::DirectorySeparatorChar, [StringComparison]$kind)
}

# windows, linux or macos. $IsWindows is unset on Windows PowerShell 5.1.
function Get-QaSystem {
    if ($PSVersionTable.PSEdition -eq 'Desktop' -or $IsWindows) { return 'windows' }
    if ($IsMacOS) { return 'macos' }
    'linux'
}

# The name of a version's package (.github/workflows/release.yml).
function Get-QaPackageName([string]$Tag, [string]$System) {
    $end = @{ windows = 'windows-x64.zip'; linux = 'linux-x64.tar.gz'; macos = 'macos-arm64.dmg' }[$System]
    "Aurora-Viewer-$Tag-$end"
}

# A release of GitHub's list as the rules read it, or nothing when it is no
# version of the viewer (the media plugins have releases too) or a draft. Its
# title and notes are other people's text: never read. Ready: the package of
# this system and its .sha256 are both there; Linux and the Mac get theirs some
# time after Windows.
function ConvertTo-QaRelease($Release, [string]$System) {
    $version = ConvertTo-ReleaseVersion ([string]$Release.tag_name)
    if (-not $version -or $Release.draft) { return }
    $name = Get-QaPackageName $version.Tag $System
    $package = @($Release.assets | Where-Object { $_.name -ceq $name })[0]
    $sum = @($Release.assets | Where-Object { $_.name -ceq "$name.sha256" })[0]
    $size = [long]0
    if ($package) { $size = [long]$package.size }
    [pscustomobject]@{ Tag = $version.Tag; Version = $version; Package = $name; Size = $size; Ready = [bool]($package -and $sum) }
}

# The newest beta that can be downloaded, and the last stable version.
# Passed: a newer beta whose package is not there yet.
function Select-QaRelease($Releases) {
    $beta = $null; $stable = $null; $passed = $null
    foreach ($r in $Releases) {
        if (-not $r) { continue }
        if (Test-BetaVersion $r.Version) {
            if ($r.Ready) {
                if (-not $beta -or (Compare-ReleaseVersion $r.Version $beta.Version) -gt 0) { $beta = $r }
            } elseif (-not $passed -or (Compare-ReleaseVersion $r.Version $passed.Version) -gt 0) { $passed = $r }
        } elseif (-not @($r.Version.Pre).Count -and $r.Ready) {
            if (-not $stable -or (Compare-ReleaseVersion $r.Version $stable.Version) -gt 0) { $stable = $r }
        }
    }
    if ($passed -and $beta -and (Compare-ReleaseVersion $passed.Version $beta.Version) -lt 0) { $passed = $null }
    [pscustomobject]@{ Beta = $beta; Stable = $stable; Passed = $passed }
}

# The hash a .sha256 file gives for $Package ("hash  name"), or nothing when
# the file is about something else.
function Get-QaSum([string]$Text, [string]$Package) {
    if ($Text.Trim() -match '^([0-9A-Fa-f]{64})\s+\*?(\S+)$' -and $Matches[2] -ceq $Package) { $Matches[1].ToLowerInvariant() }
}

# The version `--version` prints: the last word of "Aurora Viewer 0.9.15".
function Get-QaPrintedVersion([string]$Text) {
    if ($Text.Trim() -match '^\S.*\s(\d+\.\d+\.\d+\S*)$') { $Matches[1] }
}

# The version a log says it was written by, in its first line.
function Get-QaLogVersion([string]$Log) {
    if ($Log -match '\] Aurora Viewer (\S+) starting \(') { $Matches[1] }
}

# --- What a scene's log says ---------------------------------------------------

# The graphics card and its driver, as the viewer names them.
function Get-QaCard([string]$Log) {
    if ($Log -match '(?m)\] GPU: (.+?)\s*$') { $Matches[1] }
}

# Whether the viewer drew with ray tracing.
function Test-QaTraced([string]$Log) { $Log -match '\] ray tracing on: ' }

# The settings the viewer drew with (AURORA_PROFILE), the last ones it named.
function Get-QaSettings([string]$Log) {
    $lines = [regex]::Matches($Log, '(?m)\] perf settings: (.+?)\s*$')
    if ($lines.Count) { $lines[$lines.Count - 1].Groups[1].Value }
}

# Graphics errors: how many, and how many of them are a crash of Apple's
# shader compiler (issue 6308): a folded pipeline not made because the
# connection to the compiler broke. The second kind is only named apart.
function Measure-QaError([string]$Log) {
    $all = 0; $apple = 0; $folded = $false
    foreach ($line in $Log -split "`r?`n") {
        if ($line -match 'wgpu error|panicked at|device lost') { $all++ }
        if ($line.StartsWith('[')) { $folded = $line -match 'wgpu error: pipeline .*\(folded\).* not made' }
        if ($folded -and $line -cmatch 'XPC_ERROR_CONNECTION_INTERRUPTED') { $apple++; $folded = $false }
    }
    [pscustomobject]@{ Other = [Math]::Max(0, $all - $apple); Apple = $apple }
}

# What a scene's log lacks, if anything. A picture can look fine and the
# viewer end well when what the scene is for never ran: a scene drawn by FSR
# because MetalFX gave up, a mirror with nothing in it, lights without shadows.
function Get-QaMissing($Scene, [string]$Log) {
    switch ($Scene.Name) {
        'mirror' {
            if ($Log -notmatch 'photo quality: on') { 'the photo was not taken in best quality, so the mirror was off' }
        }
        'projectors' {
            $active = [regex]::Matches($Log, 'projector shadow maps active: (\d+)')
            if (-not $active.Count -or $active[$active.Count - 1].Groups[1].Value -eq '0') { 'none of the lights had a shadow' }
        }
        { $_ -in 'metalfx', 'resize' } {
            $scaler = $null
            foreach ($m in [regex]::Matches($Log, 'MetalFX: temporal scaler .* to (\S+) made in')) { $scaler = $m.Groups[1].Value }
            $windows = @([regex]::Matches($Log, 'world resolution: .*\(output ([^,)]+)') | ForEach-Object { $_.Groups[1].Value })
            if (-not $scaler) { 'MetalFX did not start' }
            elseif ($windows.Count -and $scaler -ne $windows[-1]) { "MetalFX drew at $scaler, but the window is $($windows[-1])" }
            if ($Log -match 'MetalFX: .*FSR draws') { 'MetalFX gave up and FSR drew instead' }
            if ($Scene.Name -eq 'resize') {
                $sizes = @($windows | Select-Object -Unique).Count
                if ($sizes -lt 3) { "the window had $sizes size(s) instead of 3" }
                if ($Log -match 'has not finished a frame') { 'a frame got stuck' }
            }
        }
    }
}

# Why a scene failed, in plain words; nothing when it is fine. $Run: Hung,
# Limit, Code, Picture, Crash (its text), Log.
# The variables of the scene itself that $Known (the names found in a viewer's
# file) does not have. Such a viewer ignores them and draws the plain plaza:
# that is a scene it does not have, not a fault. (A new value of a variable it
# does know is not seen here.)
function Get-QaUnknown($Scene, [string[]]$Known) { @($Scene.Set.Keys | Where-Object { $Known -notcontains $_ } | Sort-Object) }

# What stands for the run of a scene that $Version does not have.
function New-QaAbsent([string]$Version) {
    [pscustomobject]@{ Result = 'not there'; Why = @("not in $Version"); Seconds = 0; Log = ''; LogVersion = $null; PictureFile = $null; LogFile = $null; CrashFile = $null }
}

function Get-QaFailure($Scene, $Run) {
    if ($Run.Hung) { "it was still running after $($Run.Limit) seconds and was stopped" }
    elseif ($Run.Code -ne 0) { "it closed with an error (code $($Run.Code))" }
    if ($Run.Crash) { 'it crashed' }
    if (-not $Run.Picture) { 'it took no picture' }
    if (-not $Run.Log) { 'it wrote no log'; return }
    $errors = Measure-QaError $Run.Log
    if ($errors.Apple) { "Apple's shader compiler crashed: $($errors.Apple) shader(s) not made" }
    if ($errors.Other) { "$($errors.Other) graphics error(s) in its log" }
    Get-QaMissing $Scene $Run.Log
}

# --- Sharing -------------------------------------------------------------------

# The text without the home folder's name, the user's name in a path, or a
# headset's name, which often holds its owner's. What looks like someone's home
# folder goes too, whoever it is: Windows also writes it shortened (JOHNDO~1).
function Hide-QaPersonal([string]$Text, [string]$HomeFolder, [string]$User) {
    if (-not $Text) { return '' }
    $end = '(?=[\\/\s"''<>|:;,)\]]|$)'
    $parts = @("$HomeFolder".Split([char[]]'\/', [StringSplitOptions]::RemoveEmptyEntries) | ForEach-Object { [regex]::Escape($_) })
    if ($parts.Count -ge 2) {
        $start = if ($HomeFolder -match '^[\\/]') { '[\\/]+' } else { '' }
        $Text = [regex]::Replace($Text, "(?i)$start$($parts -join '[\\/]+')$end", '~')
    }
    $Text = [regex]::Replace($Text, '(?i)([\\/](?:Users|home|run[\\/]media)[\\/]+)[^\\/\s"''<>|:;,)\]]+', '$1~')
    if ("$User".Length -ge 2) { $Text = [regex]::Replace($Text, "(?i)([\\/])$([regex]::Escape($User))$end", '$1~') }
    $Text = [regex]::Replace($Text, '(?im)(\] (?:audio output|audio input|microphone|voice (?:output|input))[^:\r\n]*: ).+?(?=\r?$)', '$1(name left out)')
    $Text = [regex]::Replace($Text, '(?im)(\] audio: ).+?(?= \(\d+ Hz)', '$1(name left out)')
    [regex]::Replace($Text, '(?im)(local time zone ).+?(?=\r?$)', '$1(left out)')
}

# --- The report ----------------------------------------------------------------

# Two versions of a scene drawn on ray tracing: a card that cannot do it runs
# them without, and the scene then shows nothing of what it is for. In both
# versions: not tried. In one only: that one failed.
function Resolve-QaTraced($Pair) {
    if (-not $Pair.Scene.Traced) { return }
    $sides = @($Pair.New, $Pair.Old | Where-Object { $_ -and $_.Log })
    $on = @($sides | Where-Object { Test-QaTraced $_.Log })
    foreach ($side in $sides) {
        if ($on -contains $side) { continue }
        if ($on.Count) { $side.Why = @($side.Why) + 'it did not switch ray tracing on, and the other version did'; $side.Result = 'failed' }
        elseif ($side.Result -eq 'ok') { $side.Why = @('ray tracing was not switched on (this graphics card may not have it)'); $side.Result = 'not tried' }
    }
}

# A graphics preset that draws with the very settings of another one did not
# take effect. $Pairs: the scenes run so far; $Side: New or Old.
function Resolve-QaPreset($Pairs, [string]$Side) {
    $seen = @{}
    foreach ($pair in $Pairs) {
        if ($pair.Scene.Name -ne 'plaza' -and $pair.Scene.Name -notlike 'preset-*') { continue }
        $run = $pair.$Side
        if (-not $run -or -not $run.Log) { continue }
        $settings = Get-QaSettings $run.Log
        if (-not $settings) { $run.Why = @($run.Why) + 'its log does not say which settings it used'; $run.Result = 'failed'; continue }
        if ($seen[$settings]) { $run.Why = @($run.Why) + "it used the same settings as '$($seen[$settings])'"; $run.Result = 'failed'; continue }
        $seen[$settings] = $pair.Scene.Title
    }
}

# The share compare-demo-frames.py prints ("12.5% of the cells..."), or nothing.
function Get-QaShare([string]$Text) {
    if ($Text -match '^\s*(\d+(?:\.\d+)?)%') { [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) }
}

# The same share without Python, for Windows, where it is seldom installed: the
# mean brightness of 64 x 40 cells, as compare-demo-frames.py takes it.
function Measure-QaShare([string]$One, [string]$Other) {
    Add-Type -AssemblyName System.Drawing
    if (-not ('QaCells' -as [type])) {
        Add-Type -TypeDefinition @'
public static class QaCells {
    public static double[] Means(byte[] pixels, int stride, int width, int height) {
        var means = new double[64 * 40];
        for (int cell = 0; cell < means.Length; cell++) {
            int row = cell / 64, column = cell % 64, count = 0; double sum = 0;
            for (int y = row * height / 40; y < (row + 1) * height / 40; y++)
                for (int x = column * width / 64; x < (column + 1) * width / 64; x++, count++) {
                    int at = y * stride + x * 3;
                    sum += 0.114 * pixels[at] + 0.587 * pixels[at + 1] + 0.299 * pixels[at + 2];
                }
            means[cell] = count == 0 ? 0 : sum / count;
        }
        return means;
    }
}
'@
    }
    $means = foreach ($path in $One, $Other) {
        $picture = New-Object Drawing.Bitmap $path
        try {
            $all = New-Object Drawing.Rectangle 0, 0, $picture.Width, $picture.Height
            $data = $picture.LockBits($all, [Drawing.Imaging.ImageLockMode]::ReadOnly, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
            $pixels = New-Object byte[] ($data.Stride * $data.Height)
            [Runtime.InteropServices.Marshal]::Copy($data.Scan0, $pixels, 0, $pixels.Length)
            $picture.UnlockBits($data)
            , [QaCells]::Means($pixels, $data.Stride, $picture.Width, $picture.Height)
        } finally { $picture.Dispose() }
    }
    $apart = 0
    for ($i = 0; $i -lt $means[0].Length; $i++) { if ([Math]::Round([Math]::Abs($means[0][$i] - $means[1][$i]), 6) -gt 20) { $apart++ } }
    [Math]::Round(100 * $apart / $means[0].Length, 1)
}

# How a pair of pictures compares, in words. Over 5 %, the limit of
# compare-demo-frames.py: worth a look, never a failure.
function Get-QaDifference($Pair) {
    if (-not $Pair.Old -or $Pair.New.Result -eq 'not there' -or $Pair.Old.Result -eq 'not there') { return '' }
    if ($null -eq $Pair.Share) { return 'not compared' }
    $share = $Pair.Share.ToString('0.0', [Globalization.CultureInfo]::InvariantCulture)
    if ($Pair.Share -gt 5) { "$share % differs, look here" } else { "$share % differs" }
}

# The run in one line: what a person reads first.
function Get-QaVerdict($Report) {
    $runs = @($Report.Pairs | ForEach-Object { $_.New; $_.Old } | Where-Object { $_ })
    $new = @($Report.Pairs | ForEach-Object { $_.New } | Where-Object { $_ -and $_.Result -eq 'failed' }).Count
    $old = @($Report.Pairs | ForEach-Object { $_.Old } | Where-Object { $_ -and $_.Result -eq 'failed' }).Count
    $skipped = @($runs | Where-Object { $_.Result -eq 'not tried' }).Count
    $text = if (-not $new -and -not $old) { 'No scene failed.' }
    elseif (-not $old) { "$new scene(s) failed in the new version." }
    elseif (-not $new) { "No scene failed in the new version; $old failed in the old one." }
    else { "$new scene(s) failed in the new version, $old in the old one." }
    if ($skipped) { $text += " $skipped not tried." }
    $absent = @($runs | Where-Object { $_.Result -eq 'not there' }).Count
    if ($absent) { $text += " $absent not in one of the versions." }
    if ($Report.Stopped) { $text = "The run stopped before its end: $($Report.Stopped) $text" }
    $text
}

function Format-QaRun($Run) {
    if (-not $Run) { return '-' }
    if ($Run.Result -eq 'ok') { return 'ok' }
    if ($Run.Result -eq 'not there') { return "$($Run.Why)" }
    "$($Run.Result): $(@($Run.Why) -join '; ')"
}

# summary.txt.
function Format-QaSummary($Report) {
    $lines = @("Aurora Viewer QA, $($Report.Made)", '', "New version: $($Report.New)")
    if ($Report.Old) { $lines += "Old version: $($Report.Old)" }
    $lines += "Computer: $($Report.Computer)"
    foreach ($card in $Report.Cards) { $lines += "Graphics card: $card" }
    foreach ($note in $Report.Notes) { $lines += "Note: $note" }
    $lines += '', (Get-QaVerdict $Report), ''
    foreach ($pair in $Report.Pairs) {
        $lines += '{0,-14} new {1}' -f $pair.Scene.Name, (Format-QaRun $pair.New)
        if ($pair.Old) { $lines += '{0,-14} old {1}' -f '', (Format-QaRun $pair.Old); $lines += '{0,-14} {1}' -f '', (Get-QaDifference $pair) }
    }
    $lines += '', 'A picture can be wrong in a scene that says ok: please look at them in report.html.'
    ($lines -join "`n") + "`n"
}

# results.json: the same for a program, without the logs' text.
function ConvertTo-QaJson($Report) {
    $side = {
        param($Run)
        if ($Run) { [ordered]@{ result = $Run.Result; why = @($Run.Why); seconds = $Run.Seconds; picture = $Run.PictureFile; log = $Run.LogFile; crash = $Run.CrashFile } }
    }
    [ordered]@{
        made = $Report.Made; new = $Report.New; old = $Report.Old; computer = $Report.Computer; cards = @($Report.Cards); notes = @($Report.Notes)
        verdict = Get-QaVerdict $Report
        scenes = @($Report.Pairs | ForEach-Object {
            [ordered]@{ name = $_.Scene.Name; title = $_.Scene.Title; look = $_.Scene.Look; differs_percent = $_.Share; new = (& $side $_.New); old = (& $side $_.Old) }
        })
    } | ConvertTo-Json -Depth 6
}

$QaPageHead = @'
<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self' file:; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<title>Aurora Viewer QA</title>
<style>
:root { color-scheme: light dark; --line: #8884; --soft: #8881; --bad: #c0392b; --look: #9a6700; --good: #2d7d46; }
@media (prefers-color-scheme: dark) { :root { --bad: #ff8577; --look: #e3b341; --good: #6fcf8e; } }
body { font: 16px/1.5 system-ui, sans-serif; max-width: 1500px; margin: 0 auto; padding: 24px; }
h1 { font-size: 26px; margin: 0 0 4px; } h2 { font-size: 19px; margin: 0; }
.verdict { font-size: 19px; margin: 12px 0 20px; } dl { display: grid; grid-template-columns: max-content 1fr; gap: 4px 16px; margin: 0 0 20px; }
dt { opacity: .7; } dd { margin: 0; overflow-wrap: anywhere; }
nav { display: flex; flex-wrap: wrap; gap: 6px 14px; margin: 0 0 24px; }
section { border-top: 1px solid var(--line); padding: 20px 0; } section p { margin: 2px 0 10px; }
.pair { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; } .pair.one { grid-template-columns: minmax(0, 900px); }
figure { margin: 0; min-width: 0; } figcaption { padding: 4px 0; overflow-wrap: anywhere; }
figure button { all: unset; display: block; width: 100%; cursor: zoom-in; } figure button:focus-visible { outline: 3px solid Highlight; }
figure img { display: block; width: 100%; height: auto; background: var(--soft); }
.none { display: grid; place-items: center; aspect-ratio: 16 / 10; background: var(--soft); }
.failed { color: var(--bad); font-weight: 600; } .look, .skipped { color: var(--look); font-weight: 600; } .ok { color: var(--good); }
dialog { border: 0; padding: 0; max-width: none; max-height: none; width: 100vw; height: 100vh; background: #111; color: #fff; }
dialog img { width: 100%; height: calc(100vh - 44px); object-fit: contain; display: block; cursor: pointer; }
dialog p { margin: 0; height: 44px; display: flex; align-items: center; justify-content: center; gap: 24px; } dialog button { font: inherit; }
</style></head><body>
'@

$QaPageTail = @'
<dialog id="big"><p><b id="which"></b><span>Click the picture, or press the space bar, to change between new and old.</span><button id="close">Close</button></p><img id="shown" alt=""></dialog>
<script>
const big = document.getElementById('big'), shown = document.getElementById('shown'), which = document.getElementById('which');
let sides = [], at = 0;
const draw = () => { shown.src = sides[at].src; which.textContent = sides[at].dataset.side; };
const flip = () => { at = (at + 1) % sides.length; draw(); };
document.querySelectorAll('figure button').forEach(b => b.onclick = () => {
  sides = [...b.closest('.pair').querySelectorAll('img')]; at = sides.indexOf(b.querySelector('img')); draw(); big.showModal(); });
shown.onclick = flip;
document.getElementById('close').onclick = () => big.close();
big.onkeydown = e => { if (e.key === ' ' || e.key.startsWith('Arrow')) { e.preventDefault(); flip(); } };
</script></body></html>
'@

# report.html: one page, no file from elsewhere. Everything that came from a
# log or a release goes through the encoder.
function Format-QaPage($Report) {
    $e = { param($Text) [Net.WebUtility]::HtmlEncode("$Text") }
    $out = New-Object Text.StringBuilder
    $add = { param($Line) [void]$out.AppendLine($Line) }
    & $add $QaPageHead
    & $add '<h1>Aurora Viewer QA</h1>'
    & $add "<p class=`"verdict`">$(& $e (Get-QaVerdict $Report))</p><dl>"
    $rows = @(, @('New version', $Report.New))
    if ($Report.Old) { $rows += , @('Old version', $Report.Old) }
    $rows += , @('Computer', $Report.Computer)
    foreach ($card in $Report.Cards) { $rows += , @('Graphics card', $card) }
    $rows += , @('Made', $Report.Made)
    foreach ($note in $Report.Notes) { $rows += , @('Note', $note) }
    foreach ($row in $rows) { & $add "<dt>$(& $e $row[0])</dt><dd>$(& $e $row[1])</dd>" }
    & $add '</dl>'
    if ($Report.Old) { & $add '<p>Rain, clouds, fog, water and avatars move, so two pictures are never quite the same. A difference is a place to look, not a fault. Click a picture to see it large and change between new and old.</p>' }
    & $add '<nav>'
    foreach ($pair in $Report.Pairs) {
        $runs = @($pair.New, $pair.Old | Where-Object { $_ })
        $class = if (@($runs | Where-Object { $_.Result -eq 'failed' }).Count) { 'failed' }
        elseif ($pair.Share -gt 5) { 'look' }
        elseif (@($runs | Where-Object { $_.Result -ne 'ok' }).Count) { 'skipped' } else { 'ok' }
        & $add "<a class=`"$class`" href=`"#$($pair.Scene.Name)`">$(& $e $pair.Scene.Title)</a>"
    }
    & $add '</nav>'
    foreach ($pair in $Report.Pairs) {
        $scene = $pair.Scene
        & $add "<section id=`"$($scene.Name)`"><h2>$(& $e $scene.Title)</h2><p>$(& $e $scene.Look)"
        $difference = Get-QaDifference $pair
        if ($difference) { & $add " <span class=`"$(if ($pair.Share -gt 5) { 'look' } else { 'plain' })`">$(& $e $difference)</span>" }
        & $add "</p><div class=`"pair$(if (-not $pair.Old) { ' one' })`">"
        foreach ($side in 'New', 'Old') {
            $run = $pair.$side
            if (-not $run) { continue }
            if ($run.PictureFile) { $picture = "<button><img src=`"$($run.PictureFile)`" data-side=`"$side`" alt=`"$side`: $(& $e $scene.Title)`" loading=`"lazy`"></button>" }
            else { $picture = '<div class="none">No picture</div>' }
            $class = switch ($run.Result) { 'ok' { 'ok' } 'failed' { 'failed' } default { 'skipped' } }
            $links = @()
            if ($run.LogFile) { $links += "<a href=`"$($run.LogFile)`">log</a>" }
            if ($run.CrashFile) { $links += "<a href=`"$($run.CrashFile)`">crash report</a>" }
            & $add "<figure>$picture<figcaption><b>$side</b> <span class=`"$class`">$(& $e (Format-QaRun $run))</span>, $($run.Seconds) s $($links -join ' ')</figcaption></figure>"
        }
        & $add '</div></section>'
    }
    & $add $QaPageTail
    $out.ToString()
}
