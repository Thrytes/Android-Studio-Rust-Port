# One-command reusable clean-host benchmark runner for REMU (Phase 18D).
# Usage:
#   .\scripts\run-clean-host-benchmark.ps1 -CheckOnly
#   .\scripts\run-clean-host-benchmark.ps1 -All -Resume
param(
    [switch]$CheckOnly,
    [switch]$AB,
    [switch]$Matrix,
    [switch]$All,
    [switch]$Resume,
    [switch]$AllowContended,
    [int]$Reps = 3,
    [string]$OutDir = "target\clean_bench"
)
$ErrorActionPreference = "Stop"
Push-Location (Join-Path $PSScriptRoot "..")
try {
    $argsList = @("scripts\clean_host_bench.py", "--out-dir", $OutDir, "--reps", "$Reps")
    if ($CheckOnly) { $argsList += "--check-only" }
    if ($AB) { $argsList += "--ab" }
    if ($Matrix) { $argsList += "--matrix" }
    if ($All) { $argsList += "--all" }
    if ($Resume) { $argsList += "--resume" }
    if ($AllowContended) { $argsList += "--allow-contended" }
    python @argsList
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
