# Portable read-only Windows hardware qualification script (Phase 16B).
# Does NOT modify any Windows settings, drivers, or virtualization features.
param(
    [string]$RemuExe = "remu.exe"
)
$ErrorActionPreference = "Stop"

$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$vulkanIcds = @{}
Get-ChildItem "HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}" -ErrorAction SilentlyContinue | ForEach-Object {
    $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
    if ($p.DriverDesc -and $p.VulkanDriverName) {
        $icd = ($p.VulkanDriverName -split "`0")[0]
        if (Test-Path -LiteralPath $icd) {
            $vulkanIcds[$p.DriverDesc] = $icd
        }
    }
}
$gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object {
    [ordered]@{
        name = $_.Name
        driver = $_.DriverVersion
        adapter_ram_bytes = $_.AdapterRAM
        vulkan_icd = if ($vulkanIcds.ContainsKey($_.Name)) { $vulkanIcds[$_.Name] } else { $null }
    }
})
$caps = $null
if (Test-Path -LiteralPath $RemuExe) {
    $raw = & $RemuExe capabilities
    if ($LASTEXITCODE -eq 0) {
        $caps = $raw | ConvertFrom-Json
    }
}
$report = [ordered]@{
    timestamp = (Get-Date).ToUniversalTime().ToString("o")
    os_caption = $os.Caption
    os_version = $os.Version
    os_build = $os.BuildNumber
    cpu_name = $cpu.Name
    cpu_cores = $cpu.NumberOfCores
    cpu_logical = $cpu.NumberOfLogicalProcessors
    total_ram_mib = [int]($os.TotalVisibleMemorySize / 1024)
    free_ram_mib = [int]($os.FreePhysicalMemory / 1024)
    gpus = $gpus
    remu_capabilities = $caps
}
$report | ConvertTo-Json -Depth 6
