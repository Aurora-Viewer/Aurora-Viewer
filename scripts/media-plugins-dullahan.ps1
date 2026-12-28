<#
.SYNOPSIS
    Builds Dullahan for the Windows media plugins, in the "Media plugins"
    workflow, in place of Linden Lab's prebuilt library.

    packaging/media-plugins/dullahan-windows.patch runs the web pages in
    Chromium's sandbox. Once a Dullahan release has it, this script can go.

    Only dullahan.lib and its two headers are replaced: CEF itself, its
    bootstrap.exe and its wrapper library stay those of the prebuilt package,
    which was built from the same commit and the same CEF.

.EXAMPLE
    ./scripts/media-plugins-dullahan.ps1 -Work dullahan-build -Packages fs/build-vc170-64/packages
#>
param(
    # a new folder to build in
    [Parameter(Mandatory)][string]$Work,
    # the packages folder of the configured Firestorm build
    [Parameter(Mandatory)][string]$Packages
)
$ErrorActionPreference = 'Stop'
function Assert-Native([string]$What) { if ($LASTEXITCODE -ne 0) { throw "$What failed ($LASTEXITCODE)" } }

# Dullahan 1.50.0, the release the pinned Firestorm commit names
$commit = '7ea86f8c91a13f567aa1d6948ec8500f28c94c45'
$patch = Join-Path (Split-Path -Parent $PSScriptRoot) 'packaging/media-plugins/dullahan-windows.patch'
$Packages = (Resolve-Path -LiteralPath $Packages).Path
New-Item -ItemType Directory -Path $Work | Out-Null
$Work = (Resolve-Path -LiteralPath $Work).Path
$source = Join-Path $Work 'dullahan'

& git -c core.autocrlf=false init -q $source; Assert-Native 'git init'
& git -C $source config core.autocrlf false; Assert-Native 'git config'
& git -C $source fetch -q --depth 1 https://github.com/secondlife/dullahan $commit; Assert-Native 'git fetch'
& git -C $source checkout -q $commit; Assert-Native 'git checkout'
& git -C $source apply $patch; Assert-Native 'git apply'

# CEF's headers and import library: the package Dullahan's own autobuild.xml
# names, checked by autobuild against the hash there
$cef = Join-Path $Work 'packages'
Push-Location $source
try { & autobuild install -A 64 --install-dir $cef cef-bin; Assert-Native 'autobuild install' } finally { Pop-Location }

# the wrapper library of the prebuilt package, where Dullahan's CMake looks
$wrapper = Join-Path $Work 'wrapper'
$wrapperLib = Join-Path $wrapper 'libcef_dll_wrapper/Release'
New-Item -ItemType Directory -Force -Path $wrapperLib | Out-Null
Copy-Item -LiteralPath (Join-Path $Packages 'lib/release/libcef_dll_wrapper.lib') -Destination $wrapperLib

$out = Join-Path $Work 'out'
& cmake -S $source -B $out -G 'Visual Studio 17 2022' -A x64 "-DCEF_WRAPPER_DIR=$($cef.Replace('\', '/'))/cef" "-DCEF_WRAPPER_BUILD_DIR=$($wrapper.Replace('\', '/'))"
Assert-Native 'cmake'
& cmake --build $out --config Release --target dullahan --parallel; Assert-Native 'build of Dullahan'

Copy-Item -LiteralPath (Join-Path $out 'Release/dullahan.lib') -Destination (Join-Path $Packages 'lib/release') -Force
foreach ($header in 'dullahan.h', 'dullahan_version.h') {
    Copy-Item -LiteralPath (Join-Path $source "src/$header") -Destination (Join-Path $Packages 'include/cef') -Force
}
Write-Host "Dullahan $commit with $(Split-Path -Leaf $patch)"
