<#
.SYNOPSIS
    Fast verification gate for Rust Studio.
.DESCRIPTION
    Runs each suite as its own hidden cargo process, keeps going after a
    failure and exits 1 when any step failed. Logs stay inside the project:
    target\verify-logs\<timestamp>\.

    Every child process is started with -WindowStyle Hidden and its output is
    redirected to a log file, so the script never opens a visible window.
.PARAMETER Full
    Also run the whole workspace test suite with --no-fail-fast.
.PARAMETER Bench
    Also run the IDE benchmark (5 runs).
.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1
.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Full -Bench
#>
[CmdletBinding()]
param(
    [switch]$Full,
    [switch]$Bench
)

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$logDir = Join-Path $root "target\verify-logs\$stamp"
New-Item -ItemType Directory -Force -Path $logDir | Out-Null

$steps = @()
function Add-Step([string]$Name, [string[]]$Arguments) {
    $script:steps += [pscustomobject]@{ Name = $Name; Arguments = $Arguments }
}

Add-Step 'cargo check'             @('check', '--locked')
Add-Step 'lib tests'               @('test', '--locked', '--lib')
Add-Step 'gui tests'               @('test', '--locked', '--test', 'gui')
Add-Step 'cli tests'               @('test', '--locked', '--test', 'cli')
Add-Step 'workflow e2e tests'      @('test', '--locked', '--test', 'workflow_e2e')
Add-Step 'terminal tests'          @('test', '--locked', '--test', 'terminal')
Add-Step 'lsp tests'               @('test', '--locked', '--test', 'lsp')
Add-Step 'subprocess output tests' @('test', '--locked', '--test', 'subprocess_output')
if ($Full) {
    Add-Step 'workspace tests' @('test', '--locked', '--workspace', '--no-fail-fast')
}
if ($Bench) {
    Add-Step 'ide benchmark' @('bench', '--bench', 'ide', '--', '--runs', '5')
}

$failed = 0
$index = 0
foreach ($step in $steps) {
    $index++
    $slug = ($step.Name -replace '[^A-Za-z0-9]+', '-').Trim('-').ToLower()
    $log = Join-Path $logDir ('{0:d2}-{1}.log' -f $index, $slug)
    $commandLine = 'cargo ' + ($step.Arguments -join ' ')
    Write-Host "RUN   $commandLine"

    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath 'cargo' -ArgumentList $step.Arguments `
        -WorkingDirectory $root -WindowStyle Hidden -Wait -PassThru `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $watch.Stop()
    $seconds = '{0:N1}s' -f $watch.Elapsed.TotalSeconds

    if ($process.ExitCode -eq 0) {
        Write-Host ("PASS  {0}  {1}  log: {2}" -f $seconds, $commandLine, $log)
    } else {
        $failed++
        Write-Host ("FAIL  {0}  {1}  exit {2}  log: {3}" -f $seconds, $commandLine, $process.ExitCode, $log)
    }
}

$passed = $steps.Count - $failed
Write-Host ''
Write-Host ("summary: {0} passed, {1} failed, {2} steps  logs: {3}" -f $passed, $failed, $steps.Count, $logDir)
if ($failed -gt 0) {
    exit 1
}
exit 0
