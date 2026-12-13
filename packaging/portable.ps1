<#
.SYNOPSIS
    Builds and stages the portable Rust Studio archive for Windows.

.DESCRIPTION
    Builds the two ship binaries (rust-studio, rstudio) in release mode with a
    hidden cargo window, stages a fixed whitelist of files, writes a VERSION
    metadata file, compresses the result into a .zip and emits a SHA256 checksum.

    The archive contains only:
        rust-studio.exe, rstudio.exe, README.md,
        LICENSE-MIT, LICENSE-APACHE, VERSION

    It never contains target/debug output, fixtures, .freebuff, .coding-progress
    or the fake-* test binaries (fake-adb, fake-gradle, fake-lsp, fake-terminal).

.PARAMETER OutputDir
    Directory that receives the .zip and the .sha256 file.
    Defaults to D:\BACKUPS\RUST-STUDIO-PORTABLE.

.PARAMETER SkipBuild
    Reuse the existing target\release binaries instead of invoking cargo.

.PARAMETER DryRun
    Print the plan and exit without building, staging or writing anything.

.EXAMPLE
    .\packaging\portable.ps1 -DryRun

.EXAMPLE
    .\packaging\portable.ps1

.EXAMPLE
    .\packaging\portable.ps1 -SkipBuild -OutputDir D:\tmp\rust-studio-portable
#>
[CmdletBinding()]
param(
    [string]$OutputDir = 'D:\BACKUPS\RUST-STUDIO-PORTABLE',
    [switch]$SkipBuild,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ReleaseDir = Join-Path $ProjectRoot 'target\release'

function Get-CrateVersion {
    param([string]$ManifestPath)

    $manifest = Get-Content -LiteralPath $ManifestPath -Raw
    if ($manifest -match '(?ms)^\[package\].*?^\s*version\s*=\s*"([^"]+)"') {
        return $Matches[1]
    }
    throw "Could not read the [package] version from $ManifestPath"
}

function Get-ShortRevision {
    # Read-only: asks git for the current short revision; no working tree change.
    try {
        $rev = & git -C $ProjectRoot rev-parse --short HEAD 2>$null
        if ($LASTEXITCODE -eq 0 -and $rev) {
            return ((($rev | Select-Object -First 1) -join '')).Trim()
        }
    }
    catch {
        # git is not installed or this is not a checkout; VERSION records it.
    }
    return 'unknown'
}

$Version = Get-CrateVersion -ManifestPath (Join-Path $ProjectRoot 'Cargo.toml')
$Revision = Get-ShortRevision
$ArchiveName = "rust-studio-$Version-portable.zip"
$ArchivePath = Join-Path $OutputDir $ArchiveName
$ChecksumPath = "$ArchivePath.sha256"

# Fixed whitelist. Anything not listed here cannot reach the archive.
$Payload = @(
    'rust-studio.exe',
    'rstudio.exe',
    'LICENSE-MIT',
    'LICENSE-APACHE',
    'README.md'
)

if ($DryRun) {
    Write-Host 'Rust Studio portable packaging plan (dry run - nothing executed)'
    Write-Host ''
    Write-Host "  Project root : $ProjectRoot"
    Write-Host "  Version      : $Version"
    Write-Host "  Revision     : $Revision"
    Write-Host "  Output dir   : $OutputDir"
    Write-Host "  Archive      : $ArchivePath"
    Write-Host "  Checksum     : $ChecksumPath"
    Write-Host "  Skip build   : $($SkipBuild.IsPresent)"
    Write-Host ''
    Write-Host '  Build (unless -SkipBuild):'
    Write-Host '    cargo build --locked --release --bin rust-studio --bin rstudio'
    Write-Host '    (Start-Process, hidden window, output redirected to %TEMP%\rust-studio-portable-logs)'
    Write-Host ''
    Write-Host '  Stage:'
    foreach ($item in $Payload) {
        if ($item -like '*.exe') {
            Write-Host "    target\release\$item  ->  $item"
        }
        else {
            Write-Host "    $item  ->  $item"
        }
    }
    Write-Host '    VERSION (generated: product, version, revision, built, binaries, signed=false)'
    Write-Host ''
    Write-Host '  Compress:'
    Write-Host "    Compress-Archive -> $ArchivePath"
    Write-Host '  Checksum:'
    Write-Host "    SHA256 -> $ChecksumPath"
    exit 0
}

$stageDir = $null
try {
    if (-not $SkipBuild) {
        $logDir = Join-Path $env:TEMP 'rust-studio-portable-logs'
        New-Item -ItemType Directory -Force -Path $logDir | Out-Null
        $stdoutLog = Join-Path $logDir 'cargo-build.out.log'
        $stderrLog = Join-Path $logDir 'cargo-build.err.log'

        Write-Host 'Building release binaries (hidden window; this can take minutes on a slow machine)...'
        $cargoArgs = @('build', '--locked', '--release', '--bin', 'rust-studio', '--bin', 'rstudio')
        $proc = Start-Process -FilePath 'cargo' `
            -ArgumentList $cargoArgs `
            -WindowStyle Hidden `
            -Wait `
            -PassThru `
            -RedirectStandardOutput $stdoutLog `
            -RedirectStandardError $stderrLog

        if ($proc.ExitCode -ne 0) {
            Write-Host "cargo build failed with exit code $($proc.ExitCode)." -ForegroundColor Red
            if (Test-Path -LiteralPath $stderrLog) {
                Get-Content -LiteralPath $stderrLog -Tail 40 | ForEach-Object { Write-Host $_ }
            }
            throw 'Release build failed.'
        }
        Write-Host "Release build succeeded. Logs: $logDir"
    }
    else {
        Write-Host 'Skipping build (-SkipBuild); reusing target\release.'
    }

    foreach ($exe in @('rust-studio.exe', 'rstudio.exe')) {
        $exePath = Join-Path $ReleaseDir $exe
        if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
            throw "Missing $exePath. Run without -SkipBuild first."
        }
    }

    $stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rust-studio-portable-stage-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    foreach ($item in $Payload) {
        if ($item -like '*.exe') {
            $source = Join-Path $ReleaseDir $item
        }
        else {
            $source = Join-Path $ProjectRoot $item
        }
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw "Missing source file: $source"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stageDir $item)
    }

    $versionLines = @(
        'product=Rust Studio',
        "version=$Version",
        "revision=$Revision",
        "built=$([DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ'))",
        'binaries=rust-studio.exe,rstudio.exe',
        'kind=portable-windows-candidate',
        'signed=false'
    )
    Set-Content -LiteralPath (Join-Path $stageDir 'VERSION') -Value $versionLines -Encoding ASCII

    # Whitelist assertion: the staging directory may contain nothing else.
    $expected = @($Payload) + 'VERSION'
    $actual = @(Get-ChildItem -LiteralPath $stageDir -File | ForEach-Object { $_.Name })
    $unexpected = @($actual | Where-Object { $expected -notcontains $_ })
    $missing = @($expected | Where-Object { $actual -notcontains $_ })
    if ($unexpected.Count -gt 0) {
        throw "Unexpected staged entries: $($unexpected -join ', ')"
    }
    if ($missing.Count -gt 0) {
        throw "Missing staged entries: $($missing -join ', ')"
    }

    New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
    if (Test-Path -LiteralPath $ArchivePath) {
        Remove-Item -LiteralPath $ArchivePath -Force
    }
    Compress-Archive -Path (Join-Path $stageDir '*') -DestinationPath $ArchivePath -CompressionLevel Optimal

    $hash = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath $ChecksumPath -Value ("$hash  $ArchiveName") -Encoding ASCII

    Write-Host ''
    Write-Host 'Portable archive created:'
    Write-Host "  Archive  : $ArchivePath"
    Write-Host "  Checksum : $ChecksumPath"
    Write-Host "  SHA256   : $hash"
}
catch {
    Write-Host "ERROR: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    if ($stageDir -and (Test-Path -LiteralPath $stageDir)) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force
    }
}
