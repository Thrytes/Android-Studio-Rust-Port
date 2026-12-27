# Reproducible portable distribution bundler for REMU (Phase 9D).
#
# Creates a standalone folder layout under dist/remu-<version>-win-x64/
# containing remu.exe, Start-REMU.bat, docs, license notices, and optional
# hard-linked/copied guest artifacts when -IncludeImages is supplied.
#
# Does NOT modify source code, delete caches/backups, or touch outer IDE files.

param(
    [string]$OutDir = "dist\remu-0.1.0-win-x64",
    [switch]$IncludeImages
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$dest = Join-Path $root $OutDir
$remuExe = Join-Path $root "target\release\remu.exe"

if (-not (Test-Path $remuExe)) {
    throw "Release binary not found at $remuExe. Run `cargo build --release --offline` first."
}

New-Item -ItemType Directory -Force -Path $dest | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $dest "kernel") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $dest "images") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $dest "data") | Out-Null

Copy-Item -Force $remuExe (Join-Path $dest "remu.exe")
Copy-Item -Force (Join-Path $root "scripts\Start-REMU.bat") (Join-Path $dest "Start-REMU.bat")

foreach ($doc in @("README.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "RELEASE_NOTES.md", "SECURITY.md", "INTEGRATION.md")) {
    $src = Join-Path $root $doc
    if (Test-Path $src) {
        Copy-Item -Force $src (Join-Path $dest $doc)
    }
}

if ($IncludeImages) {
    $kernel = Join-Path $root "guest\android\artifacts\bzImage"
    $work = Join-Path $root "guest\android\images\cuttlefish-17174557\work"
    Copy-Item -Force $kernel (Join-Path $dest "kernel\bzImage")
    Copy-Item -Force (Join-Path $work "ramdisk-adb.cpio") (Join-Path $dest "images\ramdisk-adb.cpio")
    Copy-Item -Force (Join-Path $work "super_gpt.img") (Join-Path $dest "images\super_gpt.img")
    foreach ($rw in @("metadata.img", "aux_gpt.img", "userdata.img")) {
        Copy-Item -Force (Join-Path $work $rw) (Join-Path $dest "data\$rw")
    }
}

Write-Host "Packaged REMU distribution at: $dest"
Get-ChildItem $dest | Select-Object Name,Length | Format-Table -AutoSize
