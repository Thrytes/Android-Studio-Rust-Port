<#
.SYNOPSIS
    Verifies a Rust Studio portable archive produced by portable.ps1.

.DESCRIPTION
    Lists every archive entry, rejects forbidden entries, requires the two
    executables and the license files, and recomputes the SHA256 checksum
    against the .sha256 file next to the archive (or an explicit one).

    Forbidden entries include the fake-* test binaries (fake-adb, fake-gradle,
    fake-lsp, fake-terminal), .coding-progress, fixtures, .freebuff,
    target/debug output and .pdb symbols.

.PARAMETER Archive
    Path to the portable .zip.

.PARAMETER ChecksumFile
    Path to the checksum file. Defaults to <Archive>.sha256 when it exists.

.EXAMPLE
    .\packaging\verify.ps1 -Archive D:\BACKUPS\RUST-STUDIO-PORTABLE\rust-studio-0.1.0-portable.zip

.EXAMPLE
    .\packaging\verify.ps1 D:\tmp\rust-studio-0.1.0-portable.zip D:\tmp\rust-studio-0.1.0-portable.zip.sha256
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Archive,

    [string]$ChecksumFile = ''
)

$ErrorActionPreference = 'Stop'

# Paths are normalized to forward slashes before matching.
$forbiddenPattern = '(?i)(^|/)(fake-(adb|gradle|lsp|terminal)|fake_(adb|gradle|lsp|terminal)|fixtures|\.freebuff|\.coding-progress|target/debug)(/|\.|$)|\.pdb$'
$requiredFiles = @('rust-studio.exe', 'rstudio.exe', 'LICENSE-MIT', 'LICENSE-APACHE')
$expectedMetadata = @('README.md', 'VERSION')

$failures = New-Object System.Collections.Generic.List[string]
$exitCode = 0
$extractDir = $null

try {
    $archivePath = (Resolve-Path -LiteralPath $Archive).Path
    if (-not (Test-Path -LiteralPath $archivePath -PathType Leaf)) {
        throw "Not a file: $archivePath"
    }

    if (-not $ChecksumFile) {
        $candidate = "$archivePath.sha256"
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $ChecksumFile = $candidate
        }
    }

    $extractDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rust-studio-verify-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $extractDir | Out-Null
    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force

    $entries = @(Get-ChildItem -LiteralPath $extractDir -Recurse -File)

    Write-Host "Archive : $archivePath"
    Write-Host "Entries : $($entries.Count)"
    foreach ($entry in $entries) {
        $relative = $entry.FullName.Substring($extractDir.Length).TrimStart('\', '/') -replace '\\', '/'
        Write-Host ("  {0,10}  {1}" -f $entry.Length, $relative)
        if ($relative -match $forbiddenPattern) {
            $failures.Add("Forbidden entry: $relative")
        }
    }

    $names = @($entries | ForEach-Object { $_.Name })
    foreach ($required in $requiredFiles) {
        if ($names -notcontains $required) {
            $failures.Add("Missing required file: $required")
        }
    }
    foreach ($metadata in $expectedMetadata) {
        if ($names -notcontains $metadata) {
            Write-Warning "Expected metadata file missing: $metadata"
        }
    }

    $actualHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "SHA256 : $actualHash"
    if ($ChecksumFile) {
        $checksumPath = (Resolve-Path -LiteralPath $ChecksumFile).Path
        $firstLine = Get-Content -LiteralPath $checksumPath -TotalCount 1
        $expectedHash = ($firstLine -split '\s+')[0].ToLowerInvariant()
        if ($expectedHash -ne $actualHash) {
            $failures.Add("Checksum mismatch: file says $expectedHash, archive is $actualHash")
        }
        else {
            Write-Host "Checksum matches: $checksumPath"
        }
    }
    else {
        Write-Warning 'No checksum file supplied or found next to the archive; the checksum was computed but not compared.'
    }

    if ($failures.Count -gt 0) {
        Write-Host ''
        Write-Host 'FAIL' -ForegroundColor Red
        foreach ($failure in $failures) {
            Write-Host "  - $failure" -ForegroundColor Red
        }
        $exitCode = 1
    }
    else {
        Write-Host ''
        Write-Host 'PASS - expected portable payload present, no forbidden entries, checksum consistent.'
    }
}
catch {
    Write-Host "ERROR: $($_.Exception.Message)" -ForegroundColor Red
    $exitCode = 1
}
finally {
    if ($extractDir -and (Test-Path -LiteralPath $extractDir)) {
        Remove-Item -LiteralPath $extractDir -Recurse -Force
    }
}

exit $exitCode
