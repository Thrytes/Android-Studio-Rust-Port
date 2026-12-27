# Boots the emulator repeatedly and reports success rate and timing.
#
# Each run is an independent cold boot (fresh emulator process and WHPX
# partition). A run is a success only if the process exits 0 AND the serial
# console contains REMU_BOOT_OK, i.e. the initramfs init program actually ran.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/boot-benchmark.ps1 -Runs 30
#   ... -LoadCpu 8        # run with 8 background CPU burners
#   ... -Csv results.csv  # export per-run rows

param(
    [int]$Runs = 10,
    [int]$TimeoutSecs = 30,
    [string]$Kernel = 'guest/artifacts/bzImage',
    [string]$Initrd = 'guest/artifacts/initramfs.cpio.gz',
    [string]$Disk = '',
    [string]$Cmdline = 'console=ttyS0 earlyprintk=serial,ttyS0,115200',
    [string]$Exe = 'target/release/remu.exe',
    [int]$LoadCpu = 0,
    [string]$Csv = ''
)

$ErrorActionPreference = 'Stop'
$exePath = (Resolve-Path $Exe).Path
$argLine = "boot --kernel `"$Kernel`" --initrd `"$Initrd`" --cmdline `"$Cmdline`" --timeout $TimeoutSecs"
if ($Disk) {
    $argLine += " --disk `"$Disk`""
}

$burners = @()
if ($LoadCpu -gt 0) {
    for ($i = 0; $i -lt $LoadCpu; $i++) {
        $burners += Start-Process -FilePath powershell -ArgumentList '-NoProfile', '-Command', 'while ($true) { }' -PassThru -WindowStyle Hidden
    }
    Start-Sleep -Milliseconds 500
}

try {
    $rows = @()
    for ($i = 1; $i -le $Runs; $i++) {
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $exePath
        $psi.Arguments = $argLine
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $process = [System.Diagnostics.Process]::Start($psi)
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        $sw.Stop()

        $stdout = $outTask.Result
        $stderr = $errTask.Result
        $reached = $stdout.Contains('REMU_BOOT_OK')
        $ok = ($process.ExitCode -eq 0) -and $reached
        $resultLine = ($stdout -split "`r?`n" | Where-Object { $_ -match '^\s+result\s' } | Select-Object -First 1)
        $resultText = if ($resultLine) { $resultLine.Trim() } else { 'no summary' }
        $ms = [math]::Round($sw.Elapsed.TotalMilliseconds)
        $rows += [pscustomobject]@{
            Run              = $i
            Ok               = $ok
            ExitCode         = $process.ExitCode
            ReachedUserspace = $reached
            Milliseconds     = $ms
            Result           = $resultText
        }
        $status = if ($ok) { 'PASS' } else { 'FAIL' }
        Write-Host ("{0,3}: {1} {2,7} ms  {3}" -f $i, $status, $ms, $resultText)
        if (-not $ok -and $stderr) {
            Write-Host ("     stderr: {0}" -f ($stderr.Trim() -split "`r?`n" | Select-Object -First 2) -join ' ')
        }
    }
} finally {
    foreach ($burner in $burners) {
        Stop-Process -Id $burner.Id -Force -ErrorAction SilentlyContinue
    }
}

$passed = @($rows | Where-Object { $_.Ok })
$times = @($passed | ForEach-Object { $_.Milliseconds } | Sort-Object)

function Get-Percentile([int[]]$values, [double]$percent) {
    if (-not $values -or $values.Count -eq 0) { return $null }
    $index = [math]::Ceiling(($percent / 100.0) * $values.Count) - 1
    $index = [math]::Max(0, [math]::Min($index, $values.Count - 1))
    return $values[$index]
}

Write-Host '---'
Write-Host ("runs={0} pass={1} fail={2} success_rate={3}%" -f $Runs, $passed.Count, ($rows.Count - $passed.Count), [math]::Round(100.0 * $passed.Count / $Runs, 1))
if ($times.Count -gt 0) {
    Write-Host ("boot_ms min={0} median={1} p95={2} max={3}" -f $times[0], (Get-Percentile $times 50), (Get-Percentile $times 95), $times[$times.Count - 1])
}
if ($LoadCpu -gt 0) {
    Write-Host ("background CPU load: {0} busy processes" -f $LoadCpu)
}
if ($Csv) {
    $rows | Export-Csv -Path $Csv -NoTypeInformation
    Write-Host ("wrote {0}" -f $Csv)
}
