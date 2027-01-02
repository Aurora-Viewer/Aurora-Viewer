<#
.SYNOPSIS
    Writes one translation worklist per catalogue of a folder.

.DESCRIPTION
    Builds the catalog_delta example of aurora-i18n once, runs it for every
    .ftl file of -CatalogDirectory and writes <language>.txt to
    -ReportDirectory. A worklist lists the missing messages, the changed
    English and the keys removed from English. Only community catalogues are
    checked: the English ones, fr and ja are skipped, because every pull
    request maintains them (docs/TRANSLATING.md).

.EXAMPLE
    ./scripts/review-catalogs.ps1 -PreviousEnglish .scratch/previous-en.ftl -CatalogDirectory crates/aurora-i18n/locales -ReportDirectory .scratch/reports
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PreviousEnglish,
    [Parameter(Mandatory)][string]$CatalogDirectory,
    [Parameter(Mandatory)][string]$ReportDirectory,
    [string]$CurrentEnglish
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$previous = (Resolve-Path -LiteralPath $PreviousEnglish).ProviderPath
$current = if ($CurrentEnglish) {
    (Resolve-Path -LiteralPath $CurrentEnglish).ProviderPath
} else {
    Join-Path $repo 'crates/aurora-i18n/locales/en.ftl'
}
# A failed `git show ... > file` leaves an empty file: as the previous English
# it lists every translation as changed, as the current one every key as
# removed. -Force also finds hidden files.
foreach ($english in $previous, $current) {
    if ((Get-Item -LiteralPath $english -Force).Length -eq 0) {
        throw "The English file is empty: $english"
    }
}
$catalogs = @(Get-ChildItem -LiteralPath $CatalogDirectory -Filter '*.ftl' -File |
    Where-Object { $_.Extension -eq '.ftl' -and $_.BaseName -notin 'en', 'en-GB', 'en-AU', 'fr', 'ja' } | Sort-Object Name)
if ($catalogs.Count -eq 0) {
    throw 'No translated Fluent files were found.'
}
$reports = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReportDirectory)

$originalEncoding = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
    Push-Location $repo
    try {
        # Windows PowerShell 5.1 turns redirected stderr of a native program
        # into error records, which 'Stop' would throw on.
        $build = & {
            $ErrorActionPreference = 'Continue'
            & cargo build --quiet --locked -p aurora-i18n --example catalog_delta --message-format=json-render-diagnostics
        }
        if ($LASTEXITCODE -ne 0) { throw "Building catalog_delta failed with exit $LASTEXITCODE." }
    } finally {
        Pop-Location
    }
    $artifact = $build | ForEach-Object { $_ | ConvertFrom-Json } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'catalog_delta' -and $_.executable } |
        Select-Object -Last 1
    if (!$artifact) { throw 'Cargo did not report a catalog_delta executable.' }

    $null = New-Item -ItemType Directory -Path $reports -Force
    # If a run fails here, an old report of these catalogues may not pass as new.
    foreach ($catalog in $catalogs) {
        $report = Join-Path $reports ($catalog.BaseName + '.txt')
        if (Test-Path -LiteralPath $report) { Remove-Item -LiteralPath $report -Force }
    }
    foreach ($catalog in $catalogs) {
        $report = Join-Path $reports ($catalog.BaseName + '.txt')
        $worklist = & {
            $ErrorActionPreference = 'Continue'
            & $artifact.executable $previous $current $catalog.FullName
        }
        if ($LASTEXITCODE -ne 0) { throw "Checking $($catalog.Name) failed with exit $LASTEXITCODE." }
        Set-Content -LiteralPath $report -Encoding UTF8 -Value $worklist
        Write-Output $report
    }
} finally {
    [Console]::OutputEncoding = $originalEncoding
}
