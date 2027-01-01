<#
.SYNOPSIS
    Builds a single Windows installer (.exe) for Rust Studio bundled with all
    native Rust plugins (410 manifests + 6 verified native executables).

.DESCRIPTION
    Stages rust-studio.exe, rstudio.exe, license/docs, VERSION, TESTER-GUIDE.txt,
    the 6 native toolchain executables (rstudio-lang-lsp, rstudio-devtools,
    rstudio-files, dart-rust-lsp, dart-rust-dap, dart-rust), and all 410 native
    plugin manifests (100 LSP + 308 DevTools + dart-flutter + rstudio-files),
    then compiles packaging\rust-studio.iss via Inno Setup 6 (ISCC.exe) and emits
    a .sha256 checksum next to the installer.

.PARAMETER OutputDir
    Directory receiving RustStudio-Setup-<version>.exe and .sha256.

.PARAMETER SkipBuild
    Reuse existing target\release binaries instead of invoking cargo.

.PARAMETER DryRun
    Print what would be staged and compiled without writing files.
#>
[CmdletBinding()]
param(
    [string]$OutputDir = 'D:\BACKUPS\RUST-STUDIO-PORTABLE',
    [switch]$SkipBuild,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ReleaseDir = Join-Path $ProjectRoot 'target\release'
$IssPath = Join-Path $PSScriptRoot 'rust-studio.iss'

function Find-Iscc {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($candidate in @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    )) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            return $candidate
        }
    }
    throw 'Inno Setup 6 (ISCC.exe) not found.'
}

function Get-CrateVersion {
    param([string]$ManifestPath)
    $manifest = Get-Content -LiteralPath $ManifestPath -Raw
    if ($manifest -match '(?ms)^\[package\].*?^\s*version\s*=\s*"([^"]+)"') {
        return $Matches[1]
    }
    throw "Could not read version from $ManifestPath"
}

function Get-ShortRevision {
    try {
        $rev = & git -C $ProjectRoot rev-parse --short HEAD 2>$null
        if ($LASTEXITCODE -eq 0 -and $rev) {
            return ((($rev | Select-Object -First 1) -join '')).Trim()
        }
    } catch {}
    return 'unknown'
}

$Iscc = Find-Iscc
$Version = Get-CrateVersion -ManifestPath (Join-Path $ProjectRoot 'Cargo.toml')
$Revision = Get-ShortRevision
$OutputBase = "RustStudio-Setup-$Version"
$InstallerPath = Join-Path $OutputDir "$OutputBase.exe"
$ChecksumPath = "$InstallerPath.sha256"

$NativeBins = @(
    'native-toolchains\additional-languages\dist\rstudio-lang-lsp.exe',
    'native-toolchains\dev-tools\dist\rstudio-devtools.exe',
    'native-toolchains\file-plugins\dist\rstudio-files.exe',
    'native-toolchains\dart-flutter\dist\dart-rust-lsp.exe',
    'native-toolchains\dart-flutter\dist\dart-rust-dap.exe',
    'native-toolchains\dart-flutter\dist\dart-rust.exe'
)

if ($DryRun) {
    Write-Host "ISCC      : $Iscc"
    Write-Host "Version   : $Version ($Revision)"
    Write-Host "Output    : $InstallerPath"
    Write-Host "SkipBuild : $($SkipBuild.IsPresent)"
    Write-Host "Native bins: $($NativeBins.Count)"
    exit 0
}

if (-not $SkipBuild) {
    Write-Host 'Building release binaries (rust-studio, rstudio)...'
    & cargo build --locked --offline --release --bin rust-studio --bin rstudio
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
}

foreach ($exe in @('rust-studio.exe', 'rstudio.exe')) {
    $p = Join-Path $ReleaseDir $exe
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {
        throw "Missing $p. Run without -SkipBuild first."
    }
}
foreach ($rel in $NativeBins) {
    $p = Join-Path $ProjectRoot $rel
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {
        throw "Missing native plugin binary: $p"
    }
}

$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rust-studio-setup-stage-' + [guid]::NewGuid().ToString('N'))
$appStage = Join-Path $stageDir 'app'
$binStage = Join-Path $stageDir 'tools\bin'
$pluginsStage = Join-Path $stageDir 'plugins'
New-Item -ItemType Directory -Force -Path $appStage, $binStage, $pluginsStage | Out-Null

try {
    # 1. Core IDE files
    foreach ($exe in @('rust-studio.exe', 'rstudio.exe')) {
        Copy-Item -LiteralPath (Join-Path $ReleaseDir $exe) -Destination (Join-Path $appStage $exe)
    }
    foreach ($doc in @('LICENSE-MIT', 'LICENSE-APACHE', 'README.md')) {
        Copy-Item -LiteralPath (Join-Path $ProjectRoot $doc) -Destination (Join-Path $appStage $doc)
    }

    # 2. Pre-installed native plugin executables -> %APPDATA%\RustStudio\tools\bin\
    foreach ($rel in $NativeBins) {
        $src = Join-Path $ProjectRoot $rel
        Copy-Item -LiteralPath $src -Destination (Join-Path $binStage ([System.IO.Path]::GetFileName($src)))
    }

    # 3. Pre-installed native plugin manifests -> %APPDATA%\RustStudio\plugins\<id>\plugin.toml
    $manifestCount = 0
    foreach ($dir in @(
        (Join-Path $ProjectRoot 'native-toolchains\additional-languages\manifests'),
        (Join-Path $ProjectRoot 'native-toolchains\dev-tools\manifests')
    )) {
        Get-ChildItem -LiteralPath $dir -Filter '*.toml' -File | ForEach-Object {
            $id = [System.IO.Path]::GetFileNameWithoutExtension($_.Name)
            $dstDir = Join-Path $pluginsStage $id
            New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
            Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $dstDir 'plugin.toml')
            $manifestCount++
        }
    }
    foreach ($bundle in @(
        @{ Id = 'dart-flutter'; Src = 'native-toolchains\dart-flutter\plugin.toml' },
        @{ Id = 'rstudio-files'; Src = 'native-toolchains\file-plugins\plugin.toml' }
    )) {
        $dstDir = Join-Path $pluginsStage $bundle.Id
        New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
        Copy-Item -LiteralPath (Join-Path $ProjectRoot $bundle.Src) -Destination (Join-Path $dstDir 'plugin.toml')
        $manifestCount++
    }

    # 4. Metadata & Team Tester Guide
    $built = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
    @(
        'product=Rust Studio'
        "version=$Version"
        "revision=$Revision"
        "built=$built"
        'kind=windows-installer-team-preview'
        'signed=false'
        'bundled_native_binaries=6'
        "bundled_plugin_manifests=$manifestCount"
    ) | Set-Content -LiteralPath (Join-Path $appStage 'VERSION') -Encoding ASCII

    @(
        "Rust Studio $Version (Team Preview Installer)"
        '================================================'
        ''
        'NOTE: This is an UNSIGNED pre-release testing build.'
        'If Windows SmartScreen warns on launch, click "More info" -> "Run anyway".'
        ''
        'What this installer bundled for you:'
        '  - rust-studio.exe        Native GUI IDE'
        '  - rstudio.exe            Headless CLI & MCP server (stdio)'
        "  - $manifestCount native plugin manifests in %APPDATA%\RustStudio\plugins\"
        '  - 6 verified native Rust tool executables in %APPDATA%\RustStudio\tools\bin\:'
        '      * rstudio-lang-lsp.exe   (100 language LSP profiles)'
        '      * rstudio-devtools.exe   (308 developer tools, formatters, linters, diagrams, SQL)'
        '      * rstudio-files.exe      (file language bundle)'
        '      * dart-rust-lsp.exe      (native Dart LSP)'
        '      * dart-rust-dap.exe      (native Dart DAP debugger)'
        '      * dart-rust.exe          (native Dart VM prototype)'
        ''
        'Quick smoke tests after install:'
        '  1. Launch Rust Studio from the Start Menu or Desktop shortcut.'
        '  2. Open Plugins -> Installed: confirm Dart & Flutter, LSPs, and devtools appear.'
        '     Clicking "Set up" / "Verify" verifies the bundled local binaries offline.'
        '  3. Optional terminal check:'
        '       %APPDATA%\RustStudio\tools\bin\rstudio-devtools.exe --self-test'
        '       %APPDATA%\RustStudio\tools\bin\rstudio-lang-lsp.exe --self-test'
        ''
        'Official SDKs (still required for full Android/Flutter production builds):'
        '  - Android SDK + JDK (for real Gradle/APK builds and adb deploy)'
        '  - Flutter SDK (optional fallback for production Flutter APK/AAB builds)'
        ''
        'Install location: %LOCALAPPDATA%\Programs\Rust Studio'
        'Uninstall: Windows Settings -> Apps -> Rust Studio (or Start Menu shortcut)'
    ) | Set-Content -LiteralPath (Join-Path $appStage 'TESTER-GUIDE.txt') -Encoding ASCII

    # 5. Safety assertion: no forbidden files anywhere in stage
    $forbidden = '(?i)(^|\\|/)(fake[-_](adb|gradle|lsp|terminal)|fixtures|\.freebuff|\.coding-progress|target\\debug)(\\|/|\.|$)|\.pdb$'
    $bad = @(Get-ChildItem -LiteralPath $stageDir -Recurse -File | Where-Object {
        $_.FullName.Substring($stageDir.Length) -match $forbidden
    })
    if ($bad.Count -gt 0) {
        throw "Forbidden file(s) found in stage: $(($bad | ForEach-Object Name) -join ', ')"
    }

    New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
    Write-Host "Staged $manifestCount plugin manifests + $($NativeBins.Count) native binaries."
    Write-Host "Compiling Inno Setup installer -> $InstallerPath ..."
    & $Iscc `
        "/DAppVersion=$Version" `
        "/DStageDir=$stageDir" `
        "/DOutputDir=$OutputDir" `
        "/DOutputBase=$OutputBase" `
        "/DRepoRoot=$ProjectRoot" `
        $IssPath
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }

    if (-not (Test-Path -LiteralPath $InstallerPath -PathType Leaf)) {
        throw "Expected installer missing at $InstallerPath"
    }
    $hash = (Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([System.IO.Path]::GetFileName($InstallerPath))" | Set-Content -LiteralPath $ChecksumPath -Encoding ASCII
    $sizeMB = [math]::Round((Get-Item -LiteralPath $InstallerPath).Length / 1MB, 2)
    Write-Host ''
    Write-Host "SUCCESS: $InstallerPath ($sizeMB MB)"
    Write-Host "SHA256 : $hash"
    Write-Host "Check  : $ChecksumPath"
}
finally {
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
