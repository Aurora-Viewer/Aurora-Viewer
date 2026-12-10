param([switch]$Install, [switch]$Plan)

$ErrorActionPreference = 'Stop'
$root = if ($env:AURORA_MOTION_INSTALL_ROOT) { $env:AURORA_MOTION_INSTALL_ROOT } else { Join-Path $env:LOCALAPPDATA 'AuroraMotionCapture/v1' }
$release = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'runtime.tsv') |
    Where-Object { $_.StartsWith("windows-x64`t") }) -split "`t"
if ($release.Count -ne 5) { throw 'The Windows runtime manifest is invalid.' }
$runtime = Join-Path $root 'runtime'
$python = Join-Path $runtime 'python.exe'
$total = [math]::Round([int]$release[1] + ([long]$release[2] / 1000000))
$notice = Join-Path $PSScriptRoot 'THIRD-PARTY.md'
if ($Plan) {
    Write-Output "First download: about $total MB including Python."
    Get-Content -LiteralPath $notice
    exit 0
}

function Install-Companion {
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Windows x64 is required.' }
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    $guard = [IO.File]::Open((Join-Path $root '.setup-lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    try {
        Write-Output 'Starting Python runtime preparation.'
        $runtimeWorks = $false
        if (Test-Path -LiteralPath $python -PathType Leaf) {
            & $python -I -c 'import sys; assert sys.version_info[:3] == (3, 12, 13)'
            $runtimeWorks = $LASTEXITCODE -eq 0
        }
        if (-not $runtimeWorks) {
            $stage = Join-Path $root ('runtime-' + [Guid]::NewGuid().ToString('N'))
            New-Item -ItemType Directory -Path $stage | Out-Null
            try {
                $archive = Join-Path $stage 'python.tar.gz'
                Write-Output 'Downloading Python 3.12.13 ...'
                & curl.exe --silent --show-error --fail --location --connect-timeout 15 --max-time 600 --retry 2 --retry-max-time 120 --output $archive $release[4]
                if ($LASTEXITCODE -ne 0) { throw 'Python download failed.' }
                # The Viewer can inherit a module path without Get-FileHash.
                # Windows PowerShell always has the .NET SHA-256 implementation.
                $stream = [IO.File]::OpenRead($archive)
                try {
                    $sha256 = [Security.Cryptography.SHA256]::Create()
                    try {
                        $digest = [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '')
                    } finally {
                        $sha256.Dispose()
                    }
                } finally {
                    $stream.Dispose()
                }
                if ((Get-Item -LiteralPath $archive).Length -ne [long]$release[2] -or $digest -ine $release[3]) {
                    throw 'The Python archive did not match its published checksum.'
                }
                & tar.exe -xzf $archive -C $stage
                if ($LASTEXITCODE -ne 0) { throw 'Could not extract the Python archive.' }
                $extracted = Join-Path $stage 'python'
                if (-not (Test-Path -LiteralPath (Join-Path $extracted 'python.exe') -PathType Leaf)) {
                    throw 'The Python executable is missing from the archive.'
                }
                if (Test-Path -LiteralPath $runtime) {
                    Move-Item -LiteralPath $runtime -Destination (Join-Path $root ('damaged-runtime-' + [Guid]::NewGuid().ToString('N')))
                }
                Move-Item -LiteralPath $extracted -Destination $runtime
            } finally {
                $stageItem = Get-Item -LiteralPath $stage
                if ($stageItem.Parent.FullName -ieq (Get-Item -LiteralPath $root).FullName -and
                    $stageItem.Name -match '^runtime-[0-9a-f]{32}$' -and
                    -not ($stageItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                    Remove-Item -LiteralPath $stageItem.FullName -Recurse -Force
                }
            }
        }
        & $python -I (Join-Path $PSScriptRoot 'setup.py') --accept-licenses
        if ($LASTEXITCODE -ne 0) { throw 'The tracking packages could not be installed or initialized.' }
    } finally {
        $guard.Dispose()
    }
}

if ($Install) {
    try { Install-Companion; exit 0 } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }
}

Write-Output "First download: about $total MB including Python."
Get-Content -LiteralPath $notice
if ((Read-Host 'Type INSTALL to accept and install') -ceq 'INSTALL') { Install-Companion }
