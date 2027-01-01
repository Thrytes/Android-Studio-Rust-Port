# Optional Windows host adapter. Does not install or enable features.
param([string]$Engine = "$PSScriptRoot\remu.exe",[int]$ProcessId=0)
$ErrorActionPreference='Stop'
$bin = (Resolve-Path -LiteralPath $Engine).Path
$os=Get-CimInstance Win32_OperatingSystem
$cpu=Get-CimInstance Win32_Processor
$gpu=Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion
$root=if ($env:REMU_INSTANCES_DIR) {$env:REMU_INSTANCES_DIR} else {Join-Path $env:LOCALAPPDATA 'remu\instances'}
$probe=[IO.Path]::GetFullPath($root)
while (!(Test-Path -LiteralPath $probe -PathType Container)) {
    $parent=Split-Path $probe
    if (!$parent -or $parent -eq $probe){throw 'Missing instance volume'}
    $probe=$parent
}
$canWrite=$false
try {
    $test=[IO.FileStream]::new((Join-Path $probe ([IO.Path]::GetRandomFileName())),[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None,1,[IO.FileOptions]::DeleteOnClose)
    $test.Dispose()
    $canWrite=$true
} catch { $canWrite=$false }
$dll=if ($env:REMU_GFXSTREAM_DLL) {$env:REMU_GFXSTREAM_DLL} else {Join-Path (Split-Path $bin) 'renderer\gfxstream_backend.dll'}
$pinned=(Test-Path -LiteralPath $dll -PathType Leaf) -and (Get-FileHash -LiteralPath $dll).Hash -eq 'F8234FA5BF235C6C792725526F00C25E233D363BA0371DD369F8BA72F0EFE7BC'
$runtime=$null
if ($ProcessId -gt 0) {
    $p=Get-Process -Id $ProcessId
    if ($p.Path -ne $bin) {throw 'PID is not the requested engine'}
    $runtime=[ordered]@{pid=$p.Id;started_utc=$p.StartTime.ToUniversalTime().ToString('o');cpu_seconds=$p.CPU;working_set=$p.WorkingSet64;private_commit=$p.PrivateMemorySize64;threads=$p.Threads.Count}
}
[ordered]@{
    protocol=1; engine=(& $bin capabilities | ConvertFrom-Json); windows=$os.Caption;build=$os.BuildNumber
    cpu=$cpu.Name; firmware_virtualization=$cpu.VirtualizationFirmwareEnabled
    ram_available_bytes=[long]$os.FreePhysicalMemory*1024
    instance_volume_free_bytes=[IO.DriveInfo]::new([IO.Path]::GetPathRoot($probe)).AvailableFreeSpace
    parent_writable=$canWrite;gpu=@($gpu);vulkan_loader=(Test-Path "$env:SystemRoot\System32\vulkan-1.dll")
    renderer_hash_matches=$pinned; runtime=$runtime
} | ConvertTo-Json -Depth 6
