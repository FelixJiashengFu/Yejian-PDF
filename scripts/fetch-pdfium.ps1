<#
.SYNOPSIS
    Downloads and extracts prebuilt PDFium (chromium/8193) into vendor/pdfium/.
.PARAMETER Target
    Target platform archive: win-x64 (default), win-arm64, mac-arm64, mac-x64, linux-x64, linux-arm64.
.PARAMETER DestDir
    Destination directory (defaults to <repo-root>\vendor\pdfium).
#>
param(
    [ValidateSet("win-x64", "win-arm64", "mac-arm64", "mac-x64", "linux-x64", "linux-arm64")]
    [string]$Target = "win-x64",
    [string]$DestDir = ""
)

$ErrorActionPreference = "Stop"

$PdfiumTag = "chromium/8193"
$PdfiumTagEncoded = "chromium%2F8193"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
if ([string]::IsNullOrWhiteSpace($DestDir)) {
    $DestDir = Join-Path $RepoRoot "vendor\pdfium"
}

switch ($Target) {
    "win-x64"     { $Asset = "pdfium-win-x64.tgz";     $LibRel = "bin\pdfium.dll";      $LibName = "pdfium.dll" }
    "win-arm64"   { $Asset = "pdfium-win-arm64.tgz";   $LibRel = "bin\pdfium.dll";      $LibName = "pdfium.dll" }
    "mac-arm64"   { $Asset = "pdfium-mac-arm64.tgz";   $LibRel = "lib\libpdfium.dylib"; $LibName = "libpdfium.dylib" }
    "mac-x64"     { $Asset = "pdfium-mac-x64.tgz";     $LibRel = "lib\libpdfium.dylib"; $LibName = "libpdfium.dylib" }
    "linux-x64"   { $Asset = "pdfium-linux-x64.tgz";   $LibRel = "lib\libpdfium.so";    $LibName = "libpdfium.so" }
    "linux-arm64" { $Asset = "pdfium-linux-arm64.tgz"; $LibRel = "lib\libpdfium.so";    $LibName = "libpdfium.so" }
}

$Url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$PdfiumTagEncoded/$Asset"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("yejian-pdfium-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    $ArchivePath = Join-Path $TmpDir $Asset
    $ExtractDir = Join-Path $TmpDir "extract"
    New-Item -ItemType Directory -Path $ExtractDir -Force | Out-Null

    Write-Host "[yejian] Downloading PDFium $PdfiumTag ($Target) from $Url"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $Url -OutFile $ArchivePath -UseBasicParsing
    if ($env:YEJIAN_PDFIUM_ARCHIVE_SHA256) {
        $actual = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash
        if ($actual -ine $env:YEJIAN_PDFIUM_ARCHIVE_SHA256) {
            throw "SHA-256 mismatch for $Asset"
        }
    }

    Write-Host "[yejian] Extracting $Asset..."
    tar -xzf $ArchivePath -C $ExtractDir
    if ($LASTEXITCODE -ne 0) {
        throw "tar extraction failed with exit code $LASTEXITCODE"
    }

    $SourceLib = Join-Path $ExtractDir $LibRel
    if (-not (Test-Path $SourceLib)) {
        throw "Expected library '$LibRel' not found inside $Asset"
    }

    New-Item -ItemType Directory -Path $DestDir -Force | Out-Null
    $DestLib = Join-Path $DestDir $LibName
    Copy-Item -Path $SourceLib -Destination $DestLib -Force

    foreach ($meta in @("LICENSE", "VERSION")) {
        $srcMeta = Join-Path $ExtractDir $meta
        if (Test-Path $srcMeta) {
            Copy-Item -Path $srcMeta -Destination (Join-Path $DestDir $meta) -Force
        }
    }
    $srcLicenses = Join-Path $ExtractDir "licenses"
    if (Test-Path $srcLicenses) {
        $dstLicenses = Join-Path $DestDir "licenses"
        if (Test-Path $dstLicenses) { Remove-Item -Recurse -Force $dstLicenses }
        Copy-Item -Path $srcLicenses -Destination $dstLicenses -Recurse -Force
    }

    $Info = Get-Item $DestLib
    if ($Info.Length -lt 1000000) {
        throw "Sanity check failed: $DestLib is unexpectedly small ($($Info.Length) bytes)"
    }

    $Hash = (Get-FileHash -Path $DestLib -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "[yejian] Installed $DestLib ($($Info.Length) bytes)"
    Write-Host "[yejian] SHA-256: $Hash"
}
finally {
    if (Test-Path $TmpDir) {
        Remove-Item -Recurse -Force $TmpDir
    }
}
