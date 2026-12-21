<#
.SYNOPSIS
    Builds the Steam Frame (Linux ARM64) package of Aurora Viewer from Windows,
    inside the Steam Linux Runtime 3.0 (sniper) SDK container, with Docker
    Desktop or Podman (both run Linux containers through WSL 2).

.DESCRIPTION
    -Mode Emulated (default): the native ARM64 SDK image under QEMU emulation.
        Slow (expect hours for a first build) but the same set-up as the
        GitHub workflow, so the most likely to just work.
    -Mode Cross: the arm64-on-amd64 SDK image, cross-compiling at full speed.
        Faster, but experimental: the C/CMake parts must cross-compile.

    The package lands in dist\steamframe\ of the repository. The faster and
    easier route is usually the GitHub workflow (.github/workflows/steam-frame.yml).

.EXAMPLE
    .\packaging\steamframe\build-steamframe.ps1
.EXAMPLE
    .\packaging\steamframe\build-steamframe.ps1 -Mode Cross -VersionTag v0.9.14
#>
param(
    [ValidateSet('Emulated', 'Cross')][string]$Mode = 'Emulated',
    # e.g. v0.9.14: names the version of a source snapshot that has no .git
    [string]$VersionTag = '',
    # '' to build without the built-in OpenXR loader
    [string]$Features = 'xr-static-loader',
    [string]$Engine = ''
)
$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $Engine) {
    foreach ($candidate in 'docker', 'podman') {
        if (Get-Command $candidate -ErrorAction SilentlyContinue) { $Engine = $candidate; break }
    }
}
if (-not $Engine) {
    throw 'Neither docker nor podman was found. Install Docker Desktop (or Podman Desktop) with WSL 2, or use the GitHub workflow .github/workflows/steam-frame.yml.'
}

$registry = 'registry.gitlab.steamos.cloud/steamrt/sniper/sdk'
if ($Mode -eq 'Emulated') {
    $image = "$registry/arm64:latest"
    $platform = @('--platform', 'linux/arm64')
    # Docker Desktop and Podman Desktop ship QEMU arm64 emulation already
} else {
    $image = "$registry/arm64-on-amd64:latest"
    $platform = @('--platform', 'linux/amd64')
}

# Cargo's registry and the Rust toolchain persist between runs in volumes
$volumes = @(
    '-v', "${repo}:/src",
    '-v', "aurora-steamframe-cargo-$($Mode.ToLower()):/root/.cargo",
    '-v', "aurora-steamframe-rustup-$($Mode.ToLower()):/root/.rustup"
)
$envs = @('-e', 'CARGO_PROFILE_RELEASE_STRIP=debuginfo', '-e', "AURORA_FEATURES=$Features",
          '-e', 'CARGO_TARGET_DIR=/src/target/steamframe', '-e', 'HOME=/root')
if ($VersionTag) { $envs += @('-e', "AURORA_VERSION_TAG=$VersionTag") }

Write-Host "==> $Engine, $Mode build with $image" -ForegroundColor Cyan
& $Engine pull @platform $image
if ($LASTEXITCODE -ne 0) { throw "pull of $image failed" }

& $Engine run --rm @platform @volumes @envs -w /src $image bash packaging/steamframe/build-linux-arm64.sh
if ($LASTEXITCODE -ne 0) { throw "build failed (exit $LASTEXITCODE)" }

Write-Host "`nPackage: $repo\dist\steamframe" -ForegroundColor Green
