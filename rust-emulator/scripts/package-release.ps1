# Engine-only allowlist. Always use a new leaf directory.
param(
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run,
    [ValidateSet('sw','gfx')][string]$Variant='sw',
    [Parameter(Mandatory)][string]$Name
)
$ErrorActionPreference = 'Stop'
if ($Name -notmatch '^[\p{L}0-9_-][\p{L}0-9 _-]{0,70}$' -or $Name.EndsWith(' ')) {
    throw 'Expected a single directory name'
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $exe = "target/$Run/$Variant.exe"
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Missing $exe" }
    $dest = "dist/$Name"
    if (!(Test-Path dist)) { New-Item -ItemType Directory -Path dist | Out-Null }
    if ((Get-Item -LiteralPath dist).Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Refuse redirected dist'}
    New-Item -ItemType Directory -Path $dest | Out-Null
    Copy-Item -LiteralPath $exe -Destination "$dest/remu.exe"
    foreach ($file in 'LICENSE','THIRD_PARTY_NOTICES.md','USER_GUIDE.md','KNOWN_ISSUES.md','TROUBLESHOOTING.md','RUST_STUDIO_INTEGRATION.md','scripts/host-report.ps1') {
        Copy-Item -LiteralPath $file -Destination $dest
    }
    $meta = cargo metadata --format-version 1 --locked --offline --all-features --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE) {throw 'Dependency inventory failed'}
    $packages = ($meta | ConvertFrom-Json).packages | Where-Object source | Sort-Object name,version
    $packages | Select-Object name,version,license | ConvertTo-Json | Set-Content -Encoding utf8 "$dest/dependencies.json"
    foreach ($p in $packages) {
        $licenses = Get-ChildItem -LiteralPath (Split-Path $p.manifest_path) -File |
            Where-Object Name -Match '^(LICENSE|COPYING|NOTICE)([.-].*)?$'
        if (!$licenses) {throw "Check license for $($p.name)"}
        $sub = "$dest/licenses/$($p.name)-$($p.version)"
        New-Item -ItemType Directory -Path $sub | Out-Null
        foreach ($file in $licenses) {
            Copy-Item -LiteralPath $file.FullName -Destination $sub
            (Get-Item -LiteralPath (Join-Path $sub $file.Name)).LastWriteTimeUtc = [datetime]'2026-01-01T00:00:00Z'
        }
    }
    $root=(Resolve-Path $dest).Path
    $files = @(Get-ChildItem -LiteralPath $root -Recurse -File | Sort-Object FullName | ForEach-Object {
        [ordered]@{path=$_.FullName.Substring($root.Length + 1).Replace('\','/'); bytes=$_.Length; sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}
    })
    [ordered]@{format=1;variant=$Variant;guest_included=$false;files=$files} | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 "$dest/manifest.json"
    $files | ForEach-Object { "$($_.sha256)  $($_.path)" } | Set-Content -Encoding utf8 "$dest/SHA256SUMS"
    Compress-Archive -LiteralPath $root -DestinationPath "$dest.zip"
    Get-FileHash -LiteralPath "$dest.zip"
} finally { Pop-Location }
