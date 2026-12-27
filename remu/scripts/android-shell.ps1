# Drives the Android serial console of a `remu boot --serial-in` session.
#
# Starts remu with its stdin on a pipe and its output redirected to a log file,
# waits for the guest shell prompt, sends commands one at a time and waits for a
# unique end marker after each one, then shuts the session down. Sending
# nothing before the prompt is visible avoids the early-input loss caused by
# the guest tty clearing its RX FIFO when the shell opens the console.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts/android-shell.ps1 `
#       -Initrd out/ramdisk.cpio `
#       -Disks out/system.img,out/vendor.img,out/userdata.img,out/metadata.img `
#       -Commands "getprop init.svc.zygote;;logcat -b crash -d"
#
# Separate several commands with ';;' (a comma would be mangled by the
# powershell -File argument binding).
#
# The guest serial log is kept at -LogPath (default: a temp file, printed at the
# end of the run).

param(
    [string]$Kernel = 'guest/android/artifacts/bzImage',
    [string]$Initrd,
    [string[]]$Disks = @(),
    [int]$RamMib = 2048,
    [string[]]$Commands = @('id'),
    [string]$CommandFile = '',
    [int]$BootTimeoutSecs = 120,
    [int]$CommandTimeoutSecs = 60,
    [string]$Cmdline = 'console=ttyS0 earlyprintk=serial,ttyS0,115200 loglevel=8 8250.nr_uarts=1 androidboot.hardware=ranchu androidboot.boot_devices=virtio-mmio-cmdline/virtio-mmio.0,virtio-mmio-cmdline/virtio-mmio.1,virtio-mmio-cmdline/virtio-mmio.2,virtio-mmio-cmdline/virtio-mmio.3 androidboot.serialno=REMU0001 androidboot.mode=normal',
    [string]$LogPath = (Join-Path $env:TEMP "remu-shell-$PID.log")
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repo 'target\release\remu.exe'
if (-not (Test-Path $exe)) { throw "missing $exe (run cargo build --release)" }

$bootTimeout = $BootTimeoutSecs + $CommandTimeoutSecs * ($Commands.Count + 1)
$remuArgs = "boot --serial-in --kernel `"$Kernel`" --ram-mib $RamMib --timeout $bootTimeout --cmdline `"$Cmdline`""
if ($Initrd) { $remuArgs += " --initrd `"$Initrd`"" }
foreach ($entry in $Disks) {
    foreach ($disk in ($entry -split ',')) {
        if ($disk) { $remuArgs += " --disk `"$disk`"" }
    }
}

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = "$env:ComSpec"
$psi.Arguments = "/c `"`"$exe`" $remuArgs > `"$LogPath`" 2>&1`""
$psi.WorkingDirectory = $repo
$psi.UseShellExecute = $false
$psi.RedirectStandardInput = $true
$psi.CreateNoWindow = $true

$process = [System.Diagnostics.Process]::Start($psi)
$stdin = $process.StandardInput
$position = 0L
$buffer = ''
$consumed = 0

# Returns the text appended to the log since the last call.
function Read-New {
    if (-not (Test-Path $LogPath)) { return '' }
    $stream = [System.IO.File]::Open($LogPath, 'Open', 'Read', 'ReadWrite')
    try {
        $null = $stream.Seek($script:position, 'Begin')
        $reader = New-Object System.IO.StreamReader($stream)
        $chunk = $reader.ReadToEnd()
        $script:position = $stream.Position
    } finally {
        $stream.Dispose()
    }
    return $chunk
}

# Waits until $pattern appears in the log after the current position.
function Wait-Pattern([string]$pattern, [int]$timeoutSecs) {
    $deadline = [datetime]::UtcNow.AddSeconds($timeoutSecs)
    while ([datetime]::UtcNow -lt $deadline) {
        $script:buffer += (Read-New)
        if ($script:buffer -match $pattern) { return $true }
        if ($process.HasExited) {
            $script:buffer += (Read-New)
            return ($script:buffer -match $pattern)
        }
        Start-Sleep -Milliseconds 50
    }
    return $false
}

try {
    if (-not (Wait-Pattern 'console:/ \$' $BootTimeoutSecs)) {
        throw "guest shell prompt not seen within $BootTimeoutSecs s (log: $LogPath)"
    }
    $results = @()
    $index = 0
    $flat = @()
    foreach ($entry in $Commands) { $flat += ($entry -split ';;') }
    if ($CommandFile) {
        $content = Get-Content -Path $CommandFile -Raw
        $stdin.WriteLine($content)
        $stdin.WriteLine('echo __REMU_DONE_FILE__')
        $stdin.Flush()
        $ok = Wait-Pattern '__REMU_DONE_FILE__' $CommandTimeoutSecs
        $results += [pscustomobject]@{ command = "file: $CommandFile"; completed = $ok; output = $buffer }
    }
    foreach ($command in $flat) {
        $index++
        $marker = "__REMU_DONE_${index}__"
        $before = $buffer.Length
        $stdin.WriteLine($command)
        $stdin.WriteLine("echo $marker")
        $stdin.Flush()
        $ok = Wait-Pattern ([regex]::Escape($marker)) $CommandTimeoutSecs
        $transcript = $buffer.Substring($before)
        $results += [pscustomobject]@{ command = $command; completed = $ok; output = $transcript }
        if (-not $ok) { break }
    }
    $stdin.WriteLine('exit')
    $stdin.Flush()
    $null = $process.WaitForExit(5000)
} finally {
    if (-not $process.HasExited) { $process.Kill() }
    "guest serial log: $LogPath"
}

foreach ($result in $results) {
    "===== $($result.command)  (completed: $($result.completed))"
    $result.output
}
if ($results | Where-Object { -not $_.completed }) { exit 1 }
exit 0
