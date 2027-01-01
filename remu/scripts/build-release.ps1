# From a clean shell, run with PowerShell 7. Existing evidence is never overwritten.
param([Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $out = "target/$Run"
    New-Item -ItemType Directory -Path $out | Out-Null
    function Invoke-RemuCheck([string]$name, [string[]]$options) {
        & cargo @options *> "$out/$name.log"
        if ($LASTEXITCODE -ne 0) {
            Get-Content "$out/$name.log" -Tail 30
            throw "$name failed"
        }
    }
    Invoke-RemuCheck fmt @('fmt','--all','--','--check')
    foreach ($variant in 'sw','gfx') {
        $flags = if ($variant -eq 'gfx') { @('--features','gfxstream') } else { @() }
        Invoke-RemuCheck "$variant-clippy" (@('clippy','--workspace','--all-targets','--offline') + $flags + @('--','-D','warnings'))
        Invoke-RemuCheck "$variant-test" (@('test','--locked','--offline','--workspace') + $flags)
    }
    foreach ($variant in 'gfx','sw') {
        $flags = if ($variant -eq 'gfx') { @('--features','gfxstream') } else { @() }
        Invoke-RemuCheck "$variant-release" (@('build','--release','--locked','--offline') + $flags)
        Copy-Item -LiteralPath 'target/release/remu.exe' -Destination "$out/$variant.exe"
        Get-FileHash "$out/$variant.exe"
    }
} finally { Pop-Location }
