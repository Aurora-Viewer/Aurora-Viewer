<#
.SYNOPSIS
    Builds Vulpex from a clean commit and zips a portable Windows x64 tester
    package: vulpex.exe, assets, licences (through package.ps1), the
    app-local Visual C++ runtime, the exact committed source, Vulpex.cmd and
    notes, with a .sha256 beside the zip. It is the packaging step of the
    Vulpex release routine (until the Forgejo releases of phase 5).
.EXAMPLE
    ./scripts/vulpex-package.ps1
.EXAMPLE
    ./scripts/vulpex-package.ps1 -Task F:\DEV\work\vulpex -OutDir E:\Packages
#>
param(
    # the worktree to build (default: this script's repository)
    [string]$Task = (Split-Path $PSScriptRoot -Parent),
    # where the zip goes (default: the worktree's .scratch\dist)
    [string]$OutDir = '',
    # The release profile is slow (LTO); the dev profile is the project's default.
    [switch]$Release
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.IO.Compression

function Get-Git([string[]]$GitArgs) {
    $text = @(& git -C $Task @GitArgs)
    if ($LASTEXITCODE -ne 0) { throw "Git failed ($LASTEXITCODE): $($GitArgs -join ' ')" }
    ($text -join "`n").Trim()
}

function Find-Crt {
    $where = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $where)) { throw 'Visual Studio C++ build tools are required.' }
    $vs = (& $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Out-String).Trim()
    if (-not $vs) { throw 'Visual Studio with the x64 C++ build tools was not found.' }
    $versions = Get-ChildItem -LiteralPath (Join-Path $vs 'VC\Redist\MSVC') -Directory |
        Where-Object { $_.Name -match '^\d+\.\d+\.\d+$' } |
        Sort-Object { [version]$_.Name } -Descending
    foreach ($version in $versions) {
        $x64 = Join-Path $version.FullName 'x64'
        if (Test-Path -LiteralPath $x64) {
            $crt = Get-ChildItem -LiteralPath $x64 -Directory -Filter 'Microsoft.VC*.CRT' |
                Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'vcruntime140.dll') } |
                Select-Object -First 1
            if ($crt) { return $crt.FullName }
        }
    }
    throw 'The app-local x64 Visual C++ runtime was not found.'
}

function Get-Sha([string]$File) {
    $stream = [IO.File]::OpenRead($File)
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose(); $stream.Dispose() }
}

function New-Zip([string]$Folder, [string]$Path) {
    $prefix = [IO.Path]::GetFullPath($Folder).TrimEnd('\') + '\'
    $base = Split-Path $Folder -Leaf
    $archive = [IO.Compression.ZipFile]::Open($Path, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($file in Get-ChildItem -LiteralPath $Folder -Recurse -File) {
            $relative = $file.FullName.Substring($prefix.Length).Replace('\', '/')
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, "$base/$relative", [IO.Compression.CompressionLevel]::Optimal)
        }
    } finally { $archive.Dispose() }
}

try {
    if (-not (Test-Path -LiteralPath (Join-Path $Task 'scripts\package.ps1'))) { throw "Not a Vulpex worktree: $Task" }
    $Task = (Resolve-Path -LiteralPath $Task).Path
    if (-not $OutDir) { $OutDir = Join-Path $Task '.scratch\dist' }
    $commit = Get-Git @('rev-parse', 'HEAD')
    $short = Get-Git @('rev-parse', '--short=9', 'HEAD')
    $profile = if ($Release) { 'release' } else { 'dev' }
    $targetProfile = if ($Release) { 'release' } else { 'debug' }
    if (Get-Git @('status', '--porcelain', '--untracked-files=no')) {
        throw 'Commit or stash tracked changes first: the package must match its commit.'
    }
    Write-Host "Vulpex commit: $short | profile: $profile"
    $crt = Find-Crt

    Push-Location -LiteralPath $Task
    try {
        $buildArgs = @('build', '--locked', '-p', 'aurora-viewer')
        if ($Release) { $buildArgs += '--release' }
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    } finally { Pop-Location }

    if ((Get-Git @('rev-parse', 'HEAD')) -ne $commit) { throw 'HEAD changed during the build. Run it again.' }
    # The aurora-viewer crate builds vulpex.exe ([[bin]] of its Cargo.toml).
    $exeName = 'vulpex.exe'; $launcherName = 'Vulpex.cmd'; $brand = 'Vulpex'
    $exe = Join-Path $Task "target\$targetProfile\$exeName"
    if (-not (Test-Path -LiteralPath $exe)) { throw "Built executable not found: $exe" }

    # --version still prints the upstream "Aurora Viewer <version>" text; the
    # Vulpex name is accepted too, for when that text is rebranded.
    $reported = (& $exe --language en --version | Out-String).Trim()
    if ($reported -notmatch '^(?:Aurora|Vulpex) Viewer (\S+)$') { throw "Unexpected version output: $reported" }
    $version = $Matches[1]

    $stamp = [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss')
    $name = "$brand-$version-$short-$profile-windows-x64-$stamp"
    $stage = Join-Path $Task '.scratch\package'
    $folder = Join-Path $stage $name
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $zip = Join-Path $OutDir "$name.zip"
    if ((Test-Path -LiteralPath $folder) -or (Test-Path -LiteralPath $zip)) { throw 'This output already exists.' }

    & (Join-Path $Task 'scripts\package.ps1') -Exe $exe -Out $folder -Source $Task
    Get-ChildItem -LiteralPath $crt -Filter '*.dll' -File | Copy-Item -Destination $folder

    $sourceName = "$brand-source-$short.zip"
    & git -C $Task archive --format=zip "--output=$(Join-Path $folder $sourceName)" $commit
    if ($LASTEXITCODE -ne 0) { throw 'git archive failed' }

    $launcher = @"
@echo off
setlocal
set "AURORA_DEMO="
set "AURORA_CAPTURE="
set "AURORA_CAPTURE_EXIT="
start "" /D "%~dp0" "%~dp0$exeName" --title "$brand Test" %*
exit /b %ERRORLEVEL%
"@
    Set-Content -LiteralPath (Join-Path $folder $launcherName) -Value $launcher -Encoding ASCII

    $notes = @"
Vulpex Viewer Windows x64 - tester build (based on Aurora Viewer)
Version: $version
Source commit: $commit
Build profile: $profile

Extract the WHOLE ZIP into a new folder, then run $launcherName.
No Rust or Visual Studio installation is needed on this PC.
Both testers must use the SAME ZIP for shared pings and acknowledgements.
Sign in yourself; nothing of your account is ever included in this package.

This is an unsigned test build of Vulpex, not an Aurora Viewer release.
The exact committed source is in $sourceName.
"@
    Set-Content -LiteralPath (Join-Path $folder 'TESTING.txt') -Value $notes -Encoding UTF8

    $info = [ordered]@{
        product = 'Vulpex Viewer'; version = $version; commit = $commit; profile = $profile
        built_utc = [DateTime]::UtcNow.ToString('o')
        executable_sha256 = Get-Sha (Join-Path $folder $exeName)
        source_archive = $sourceName
    }
    $info | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $folder 'build-info.json') -Encoding UTF8

    if ((Get-Git @('rev-parse', 'HEAD')) -ne $commit) { throw 'HEAD changed while packaging. Run it again.' }
    $partial = "$zip.partial"
    New-Zip $folder $partial
    $check = [IO.Compression.ZipFile]::OpenRead($partial)
    try {
        foreach ($required in @($exeName, $launcherName, 'LICENSE', 'NOTICE.md', 'TESTING.txt', 'build-info.json', $sourceName, 'vcruntime140.dll')) {
            if (-not $check.GetEntry("$name/$required")) { throw "Missing package entry: $required" }
        }
    } finally { $check.Dispose() }
    Move-Item -LiteralPath $partial -Destination $zip

    $hash = Get-Sha $zip
    Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $name.zip" -Encoding ASCII
    Write-Host ''
    Write-Host "READY TO SHARE: $zip"
    Write-Host "SHA256: $hash"
    exit 0
} catch {
    Write-Host ''
    Write-Host "Packaging failed: $($_.Exception.Message)"
    exit 1
}
