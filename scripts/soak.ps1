<#
.SYNOPSIS
    Hidden soak run of the headless Studio cycle with a memory-growth check.
.DESCRIPTION
    Runs `cargo bench --bench soak -- --seconds <Duration>` as a hidden child,
    tees the harness output to the console, and fails when cargo failed, when
    any cycle reported an error, or when the process working set grew past a
    heuristic threshold.

    Memory heuristic (not a leak proof): the first two samples are treated as
    warm-up and dropped; the last sample is compared with the first remaining
    one. More than 3x is reported as a failure for review - allocator
    behaviour, caches and the fixture size all influence it.
.PARAMETER Duration
    Soak length in seconds (default 60).
.PARAMETER GrowthFactor
    Allowed last/first ratio after warm-up (default 3.0).
.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\soak.ps1 -Duration 120
#>
[CmdletBinding()]
param(
    [int]$Duration = 60,
    [double]$GrowthFactor = 3.0
)

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$logDir = Join-Path $env:TEMP "rstudio-soak\$stamp"
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir 'soak.log'

Write-Host "soak: $Duration s, logs in $logDir"
$watch = [System.Diagnostics.Stopwatch]::StartNew()
$process = Start-Process -FilePath 'cargo' `
    -ArgumentList 'bench', '--bench', 'soak', '--', '--seconds', "$Duration", '--json' `
    -WorkingDirectory $root -WindowStyle Hidden -Wait -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$watch.Stop()

# Tee the harness output to the console; the full log stays on disk.
$samples = @()
$summary = $null
foreach ($line in Get-Content $log -ErrorAction SilentlyContinue) {
    Write-Host $line
    if ($line -notmatch '^\s*\{') { continue }
    try { $entry = $line | ConvertFrom-Json } catch { continue }
    if ($entry.summary) {
        $summary = $entry
    } elseif ($null -ne $entry.workingSetBytes) {
        $samples += $entry
    }
}

$failed = $false
if ($process.ExitCode -ne 0) {
    Write-Host "FAIL cargo exited $($process.ExitCode) (see $log.err)"
    $failed = $true
}
if ($null -eq $summary) {
    Write-Host 'FAIL no summary line in the harness output'
    $failed = $true
} else {
    if ($summary.errors -gt 0) {
        Write-Host "FAIL $($summary.errors) cycle error(s)"
        $failed = $true
    }
    # Heuristic, documented in the header: drop the first two samples as
    # warm-up, then compare the last sample with the first remaining one.
    $measured = @($samples | Select-Object -Skip 2)
    if ($measured.Count -ge 2) {
        $baseline = [double]$measured[0].workingSetBytes
        $final = [double]$measured[-1].workingSetBytes
        if ($baseline -gt 0 -and $final -gt $GrowthFactor * $baseline) {
            Write-Host ("FAIL memory grew to {0:N2}x (last {1:N0} B vs {2:N1}x warm baseline {3:N0} B) - heuristic threshold, review before treating it as a leak" -f ($final / $baseline), $final, $GrowthFactor, $baseline)
            $failed = $true
        }
    } else {
        Write-Host 'WARN not enough memory samples for the growth heuristic'
    }
}

if ($null -ne $summary) {
    Write-Host ("summary: {0:N1}s wall, {1} cycles, {2} errors, {3} samples, memory first {4} / last {5} / peak {6} bytes" -f `
        $watch.Elapsed.TotalSeconds, $summary.cycles, $summary.errors, $summary.samples,
        $summary.firstBytes, $summary.lastBytes, $summary.peakBytes)
}
Write-Host "log: $log"
if ($failed) { exit 1 }
exit 0
