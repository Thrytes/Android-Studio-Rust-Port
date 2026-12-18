<#
.SYNOPSIS
    Compatibility laboratory harness. Tier 0 = deterministic local fixtures.

.DESCRIPTION
    Reads compatibility/manifest.json, exercises the selected tier and writes
    compatibility/results.json. Every project operation gets exactly one
    outcome: pass | partial | failed | blocked | untested | n/a.

    Tier 0 runs the fast harness suites once (cargo test --locked --test
    workflow_e2e and --test gui) and records a per-fixture Android file
    inventory as the import-level check. Import/sync runs a hidden Gradle
    configuration check only when a Gradle wrapper and an Android SDK are
    present; deployment is blocked without a device. Every cargo/test/Gradle
    child process is started with Start-Process -WindowStyle Hidden.

    Higher tiers read realProjects from the manifest but are not executable in
    this scaffold yet.

    Exit codes: 0 = no failed outcome, 1 = at least one failed check or
    operation, 2 = usage error or unimplemented tier.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --dry-run

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 0
#>

#Requires -Version 5.1

$ErrorActionPreference = "Stop"

$scriptDir = $PSScriptRoot
$repoRoot = Split-Path -Parent $scriptDir
$manifestPath = Join-Path $scriptDir "manifest.json"
$resultsPath = Join-Path $scriptDir "results.json"

# ---------------------------------------------------------------------------
# Command line (manual parsing so both `--dry-run` and `-DryRun` work)
# ---------------------------------------------------------------------------
$Tier = 0
$DryRun = $false
$argumentIndex = 0
while ($argumentIndex -lt $args.Count) {
    $argument = [string]$args[$argumentIndex]
    switch -Regex ($argument) {
        '^(--dry-run|-dryrun)$' {
            $DryRun = $true
        }
        '^(--tier|-tier)$' {
            $argumentIndex++
            if ($argumentIndex -ge $args.Count) {
                Write-Host "Usage error: --tier requires a value. Usage: run.ps1 [--tier N] [--dry-run]" -ForegroundColor Red
                exit 2
            }
            $value = [string]$args[$argumentIndex]
            $parsedTier = 0
            if (-not [int]::TryParse($value, [ref]$parsedTier)) {
                Write-Host "Usage error: --tier expects a number, got '$value'. Usage: run.ps1 [--tier N] [--dry-run]" -ForegroundColor Red
                exit 2
            }
            $Tier = $parsedTier
        }
        '^--tier=(\d+)$' {
            $Tier = [int]$Matches[1]
        }
        default {
            Write-Host "Usage error: unknown argument '$argument'. Usage: run.ps1 [--tier N] [--dry-run]" -ForegroundColor Red
            exit 2
        }
    }
    $argumentIndex++
}

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------
$script:AllowedOutcomes = @("pass", "partial", "failed", "blocked", "untested", "n/a")

function Get-TextTail {
    param([string]$Text, [int]$Max = 4000)
    if ([string]::IsNullOrEmpty($Text)) { return "" }
    $trimmed = $Text.Trim()
    if ($trimmed.Length -le $Max) { return $trimmed }
    return $trimmed.Substring($trimmed.Length - $Max).Trim()
}

function Invoke-HiddenProcess {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$Arguments = @(),
        [string]$WorkingDirectory = $repoRoot,
        [int]$TimeoutSeconds = 900
    )

    $stamp = [guid]::NewGuid().ToString("N")
    $stdoutPath = Join-Path $env:TEMP "rstudio-compat-$stamp.out.log"
    $stderrPath = Join-Path $env:TEMP "rstudio-compat-$stamp.err.log"

    # Start-Process with -RedirectStandardOutput loses ExitCode on PowerShell
    # 5.1, so the child is launched hidden and cmd.exe does the redirection.
    $quotedArguments = @()
    foreach ($argument in $Arguments) {
        if ($argument -match '\s') { $quotedArguments += ('"' + $argument + '"') }
        else { $quotedArguments += $argument }
    }
    $innerCommand = '"' + $FilePath + '"'
    if ($quotedArguments.Count -gt 0) { $innerCommand = $innerCommand + " " + ($quotedArguments -join " ") }
    $innerCommand = $innerCommand + ' > "' + $stdoutPath + '" 2> "' + $stderrPath + '"'
    $cmdText = '"' + $innerCommand + '"'

    $startedAt = Get-Date
    $timedOut = $false
    $exitCode = $null
    $errorText = $null

    try {
        $process = Start-Process -FilePath $env:ComSpec `
            -ArgumentList @("/d", "/s", "/c", $cmdText) `
            -WorkingDirectory $WorkingDirectory `
            -WindowStyle Hidden `
            -PassThru

        $finished = $process.WaitForExit($TimeoutSeconds * 1000)
        if (-not $finished) {
            $timedOut = $true
            try { & taskkill.exe /T /F /PID $process.Id 2>$null | Out-Null } catch { }
            try { $process.WaitForExit() } catch { }
        }
        $process.Refresh()
        if (-not $timedOut) { $exitCode = $process.ExitCode }
    }
    catch {
        $errorText = $_.Exception.Message
    }

    $durationMs = [int]((Get-Date) - $startedAt).TotalMilliseconds
    $stdoutText = ""
    if (Test-Path -LiteralPath $stdoutPath) { $stdoutText = [System.IO.File]::ReadAllText($stdoutPath) }
    $stderrText = ""
    if (Test-Path -LiteralPath $stderrPath) { $stderrText = [System.IO.File]::ReadAllText($stderrPath) }
    Remove-Item -LiteralPath $stdoutPath, $stderrPath -ErrorAction SilentlyContinue

    $commandLine = $FilePath
    if ($Arguments.Count -gt 0) { $commandLine = $commandLine + " " + ($Arguments -join " ") }

    return [ordered]@{
        commandLine = $commandLine
        exitCode    = $exitCode
        timedOut    = $timedOut
        durationMs  = $durationMs
        error       = $errorText
        stdoutTail  = Get-TextTail -Text ([string]$stdoutText) -Max 4000
        stderrTail  = Get-TextTail -Text ([string]$stderrText) -Max 4000
    }
}

function New-Operation {
    param(
        [Parameter(Mandatory = $true)][string]$Outcome,
        $Reason = $null,
        $Details = $null
    )
    if ($script:AllowedOutcomes -notcontains $Outcome) {
        throw "Invalid outcome '$Outcome'. Allowed: $($script:AllowedOutcomes -join ', ')."
    }
    $reasonValue = $null
    if ($Reason) { $reasonValue = [string]$Reason }
    $operation = [ordered]@{
        outcome = $Outcome
        reason  = $reasonValue
    }
    if ($null -ne $Details) { $operation["details"] = $Details }
    return $operation
}

function Get-TestSummary {
    param([string]$Text)
    if ([string]::IsNullOrEmpty($Text)) { return $null }
    $found = [regex]::Matches($Text, 'test result: (ok|FAILED)\. \d+ passed; \d+ failed; \d+ ignored')
    if ($found.Count -eq 0) { return $null }
    return $found[$found.Count - 1].Value
}

function Get-AndroidSdkPath {
    param([string]$ProjectPath)
    if ($ProjectPath) {
        $localProperties = Join-Path $ProjectPath "local.properties"
        if (Test-Path -LiteralPath $localProperties) {
            foreach ($line in Get-Content -LiteralPath $localProperties) {
                if ($line -match '^\s*sdk\.dir\s*=\s*(.+?)\s*$') {
                    $value = $Matches[1]
                    $value = $value -replace '\\\\', '\'
                    $value = $value -replace '\\:', ':'
                    if (Test-Path -LiteralPath $value) { return $value }
                }
            }
        }
    }
    foreach ($candidate in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT)) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { return $candidate }
    }
    return $null
}

function Get-DeviceInfo {
    $adbCandidates = @()
    foreach ($sdk in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT)) {
        if ($sdk) { $adbCandidates += (Join-Path $sdk "platform-tools\adb.exe") }
    }
    $adbCommand = Get-Command adb -ErrorAction SilentlyContinue
    if ($adbCommand) { $adbCandidates += $adbCommand.Source }

    $adb = $null
    foreach ($candidate in $adbCandidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { $adb = $candidate; break }
    }

    $devices = @()
    if ($adb) {
        try {
            foreach ($line in (& $adb devices 2>$null)) {
                if ($line -match '^\S+\s+device$') { $devices += ($line -split '\s+')[0] }
            }
        }
        catch { }
    }
    return [ordered]@{ adb = $adb; devices = @($devices) }
}

function Get-AndroidInventory {
    param(
        [Parameter(Mandatory = $true)][string]$ProjectPath,
        $InventoryConfig
    )
    $extensions = @($InventoryConfig.extensions)
    $excluded = @($InventoryConfig.excludeDirectories)
    $counts = [ordered]@{}
    foreach ($extension in $extensions) { $counts[$extension.ToLowerInvariant()] = 0 }
    $total = 0

    $root = (Resolve-Path -LiteralPath $ProjectPath).Path
    foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File) {
        $relative = $file.FullName.Substring($root.Length).TrimStart('\', '/')
        $segments = $relative -split '[\\/]'
        $skip = $false
        foreach ($segment in $segments) {
            if ($excluded -contains $segment) { $skip = $true; break }
        }
        if ($skip) { continue }

        $extension = $file.Extension.ToLowerInvariant()
        if ($counts.Contains($extension)) {
            $counts[$extension] = $counts[$extension] + 1
            $total++
        }
    }

    $kotlin = 0
    if ($counts.Contains(".kt")) { $kotlin = [int]$counts[".kt"] }
    $java = 0
    if ($counts.Contains(".java")) { $java = [int]$counts[".java"] }
    $xml = 0
    if ($counts.Contains(".xml")) { $xml = [int]$counts[".xml"] }

    return [ordered]@{
        kotlin     = $kotlin
        java       = $java
        xml        = $xml
        total      = $total
        extensions = $counts
    }
}

function Get-UnitTestSourceCount {
    param([string]$ProjectPath)
    $count = 0
    foreach ($pattern in @("*.kt", "*.java")) {
        foreach ($file in Get-ChildItem -LiteralPath $ProjectPath -Recurse -File -Filter $pattern) {
            if ($file.FullName -match '\\src\\(test|androidTest)\\') { $count++ }
        }
    }
    return $count
}

function Get-ProjectFacts {
    param([string]$ProjectPath, $InventoryConfig)
    $exists = Test-Path -LiteralPath $ProjectPath
    $wrapper = $false
    $sdk = $null
    $inventory = $null
    $unitTestSources = 0
    if ($exists) {
        $wrapper = Test-Path -LiteralPath (Join-Path $ProjectPath "gradlew.bat")
        $sdk = Get-AndroidSdkPath -ProjectPath $ProjectPath
        $inventory = Get-AndroidInventory -ProjectPath $ProjectPath -InventoryConfig $InventoryConfig
        $unitTestSources = Get-UnitTestSourceCount -ProjectPath $ProjectPath
    }
    return [ordered]@{
        exists          = $exists
        gradleWrapper   = $wrapper
        androidSdk      = $sdk
        inventory       = $inventory
        unitTestSources = $unitTestSources
    }
}

function Invoke-FixtureChecks {
    param(
        [Parameter(Mandatory = $true)]$Fixture,
        [Parameter(Mandatory = $true)]$InventoryConfig,
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)]$DeviceInfo
    )

    $name = [string]$Fixture.name
    $relativePath = ([string]$Fixture.path).Replace('/', '\')
    $projectPath = Join-Path $RepoRoot $relativePath
    $facts = Get-ProjectFacts -ProjectPath $projectPath -InventoryConfig $InventoryConfig

    $operations = [ordered]@{}

    # --- import/sync -------------------------------------------------------
    $importDetails = [ordered]@{
        inventory     = $facts.inventory
        gradleWrapper = $facts.gradleWrapper
        androidSdk    = $facts.androidSdk
    }
    if (-not $facts.exists) {
        $operations["importSync"] = New-Operation -Outcome "failed" -Reason "Fixture directory not found: $relativePath" -Details $importDetails
    }
    elseif (-not $facts.gradleWrapper) {
        $operations["importSync"] = New-Operation -Outcome "blocked" -Reason "No Gradle wrapper (gradlew.bat) in the fixture." -Details $importDetails
    }
    elseif (-not $facts.androidSdk) {
        $operations["importSync"] = New-Operation -Outcome "blocked" -Reason "Android SDK not found (local.properties sdk.dir, ANDROID_HOME or ANDROID_SDK_ROOT)." -Details $importDetails
    }
    else {
        $gradlew = Join-Path $projectPath "gradlew.bat"
        $run = Invoke-HiddenProcess -FilePath $gradlew `
            -Arguments @("--quiet", "projects") `
            -WorkingDirectory $projectPath `
            -TimeoutSeconds 300
        $importDetails["command"] = $run.commandLine
        $importDetails["exitCode"] = $run.exitCode
        $importDetails["durationMs"] = $run.durationMs
        $importDetails["timedOut"] = $run.timedOut
        $importDetails["stdoutTail"] = $run.stdoutTail
        $importDetails["stderrTail"] = $run.stderrTail

        if ($run.timedOut) {
            $operations["importSync"] = New-Operation -Outcome "failed" -Reason "Gradle configuration timed out after 300s." -Details $importDetails
        }
        elseif ($run.error) {
            $operations["importSync"] = New-Operation -Outcome "blocked" -Reason ("Could not start the Gradle wrapper: " + $run.error) -Details $importDetails
        }
        elseif ($run.exitCode -ne 0) {
            $operations["importSync"] = New-Operation -Outcome "failed" -Reason "Gradle configuration exited with code $($run.exitCode)." -Details $importDetails
        }
        elseif ($facts.inventory.total -eq 0) {
            $operations["importSync"] = New-Operation -Outcome "failed" -Reason "Gradle configured the fixture but the Android file inventory is empty." -Details $importDetails
        }
        else {
            $operations["importSync"] = New-Operation -Outcome "pass" -Details $importDetails
        }
    }

    # --- unit tests --------------------------------------------------------
    $unitDetails = [ordered]@{ testSourceFiles = $facts.unitTestSources }
    if (-not $facts.exists) {
        $operations["unitTests"] = New-Operation -Outcome "failed" -Reason "Fixture directory not found." -Details $unitDetails
    }
    elseif ($facts.unitTestSources -eq 0) {
        $operations["unitTests"] = New-Operation -Outcome "n/a" -Reason "No Android unit test sources (src/test or src/androidTest) in the fixture." -Details $unitDetails
    }
    else {
        $operations["unitTests"] = New-Operation -Outcome "untested" -Reason "Fixture tier does not run Android unit tests." -Details $unitDetails
    }

    # --- build -------------------------------------------------------------
    if (-not $facts.exists) {
        $operations["build"] = New-Operation -Outcome "failed" -Reason "Fixture directory not found."
    }
    else {
        $operations["build"] = New-Operation -Outcome "untested" -Reason "Gradle build is not part of the fast fixture tier."
    }

    # --- deployment --------------------------------------------------------
    $deployDetails = [ordered]@{
        adb     = $DeviceInfo.adb
        devices = @($DeviceInfo.devices)
    }
    if (@($DeviceInfo.devices).Count -eq 0) {
        $operations["deployment"] = New-Operation -Outcome "blocked" -Reason "No connected Android device or emulator." -Details $deployDetails
    }
    else {
        $operations["deployment"] = New-Operation -Outcome "untested" -Reason "Device detected but fixture deployment is not automated." -Details $deployDetails
    }

    return [ordered]@{
        name       = $name
        kind       = "fixture"
        path       = $relativePath
        operations = $operations
    }
}

function Invoke-HarnessCheck {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][string[]]$CargoArguments,
        [Parameter(Mandatory = $true)][string]$RepoRoot
    )

    $command = "cargo " + ($CargoArguments -join " ")
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        return [ordered]@{
            name       = $Name
            command    = $command
            outcome    = "blocked"
            reason     = "cargo not found on PATH."
            exitCode   = $null
            durationMs = $null
            summary    = $null
            outputTail = $null
        }
    }

    $run = Invoke-HiddenProcess -FilePath $cargo.Source -Arguments $CargoArguments -WorkingDirectory $RepoRoot -TimeoutSeconds 1800
    $outcome = "failed"
    $reason = $null
    if ($run.timedOut) {
        $reason = "Timed out after 1800s."
    }
    elseif ($run.error) {
        $outcome = "blocked"
        $reason = "Could not start cargo: $($run.error)"
    }
    elseif ($run.exitCode -eq 0) {
        $outcome = "pass"
    }
    else {
        $reason = "Exited with code $($run.exitCode)."
    }

    return [ordered]@{
        name       = $Name
        command    = $command
        outcome    = $outcome
        reason     = $reason
        exitCode   = $run.exitCode
        durationMs = $run.durationMs
        summary    = Get-TestSummary -Text $run.stdoutTail
        outputTail = $run.stdoutTail
    }
}

# ---------------------------------------------------------------------------
# Inputs
# ---------------------------------------------------------------------------
if (-not (Test-Path -LiteralPath $manifestPath)) {
    throw "Manifest not found: $manifestPath"
}
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
$inventoryConfig = $manifest.inventory
$deviceInfo = Get-DeviceInfo

# ---------------------------------------------------------------------------
# Dry run
# ---------------------------------------------------------------------------
if ($DryRun) {
    Write-Host "Compatibility harness - dry run (nothing is executed)"
    Write-Host "Repository: $repoRoot"
    Write-Host "Manifest:   $manifestPath"
    Write-Host "Tier:       $Tier"
    Write-Host ""
    if ($Tier -eq 0) {
        $fixtures = @($manifest.fixtures)
        Write-Host "Tier 0 - deterministic local fixtures ($($fixtures.Count))"
        foreach ($fixture in $fixtures) {
            $relativePath = ([string]$fixture.path).Replace('/', '\')
            $projectPath = Join-Path $repoRoot $relativePath
            $facts = Get-ProjectFacts -ProjectPath $projectPath -InventoryConfig $inventoryConfig
            Write-Host "  $($fixture.name) ($relativePath)"
            if (-not $facts.exists) {
                Write-Host "    missing: fixture directory not found"
                continue
            }
            $inventory = $facts.inventory
            Write-Host "    inventory: .kt=$($inventory.kotlin) .java=$($inventory.java) .xml=$($inventory.xml) (excludes build/.gradle/.idea)"
            if ($facts.gradleWrapper -and $facts.androidSdk) {
                Write-Host "    import/sync: would run hidden 'gradlew.bat --quiet projects'"
            }
            elseif (-not $facts.gradleWrapper) {
                Write-Host "    import/sync: blocked - no Gradle wrapper"
            }
            else {
                Write-Host "    import/sync: blocked - Android SDK not found"
            }
            if ($facts.unitTestSources -eq 0) {
                Write-Host "    unit tests: n/a - no test sources"
            }
            else {
                Write-Host "    unit tests: untested - fixture tier does not run Android unit tests"
            }
            Write-Host "    build: untested - not part of the fast fixture tier"
            if (@($deviceInfo.devices).Count -eq 0) {
                Write-Host "    deployment: blocked - no connected device"
            }
            else {
                Write-Host "    deployment: untested - device present, deployment not automated"
            }
        }
        Write-Host ""
        Write-Host "Tier checks (run once, hidden windows):"
        Write-Host "  cargo test --locked --test workflow_e2e"
        Write-Host "  cargo test --locked --test gui"
    }
    else {
        $realProjects = @($manifest.realProjects)
        Write-Host "Tier $Tier - pinned real projects ($($realProjects.Count) configured)"
        foreach ($project in $realProjects) {
            Write-Host "  - $($project.name) @ $($project.revision) $($project.url)"
        }
        Write-Host "  NOTE: this scaffold executes tier 0 only; no real project is run."
    }
    Write-Host ""
    Write-Host "Dry run: no command executed, compatibility/results.json not written."
    exit 0
}

# ---------------------------------------------------------------------------
# Higher tiers are manifest-only in this scaffold
# ---------------------------------------------------------------------------
if ($Tier -ne 0) {
    Write-Host "Tier $Tier is not implemented in this scaffold." -ForegroundColor Red
    Write-Host "Tier 0 (fixtures) is the only executable tier. Add pinned projects to realProjects and extend run.ps1 before running higher tiers." -ForegroundColor Red
    exit 2
}

# ---------------------------------------------------------------------------
# Tier 0 - fixtures
# ---------------------------------------------------------------------------
$projects = @()
foreach ($fixture in @($manifest.fixtures)) {
    Write-Host "Running fixture $($fixture.name)..."
    $projects += Invoke-FixtureChecks -Fixture $fixture -InventoryConfig $inventoryConfig -RepoRoot $repoRoot -DeviceInfo $deviceInfo
}

$checks = @()
Write-Host "Running harness check: cargo test --locked --test workflow_e2e ..."
$checks += Invoke-HarnessCheck -Name "workflow_e2e" -CargoArguments @("test", "--locked", "--test", "workflow_e2e") -RepoRoot $repoRoot
Write-Host "Running harness check: cargo test --locked --test gui ..."
$checks += Invoke-HarnessCheck -Name "gui" -CargoArguments @("test", "--locked", "--test", "gui") -RepoRoot $repoRoot

# ---------------------------------------------------------------------------
# Results
# ---------------------------------------------------------------------------
$operationCounts = [ordered]@{ "pass" = 0; "partial" = 0; "failed" = 0; "blocked" = 0; "untested" = 0; "n/a" = 0 }
foreach ($project in $projects) {
    foreach ($operation in $project.operations.Values) {
        $operationCounts[$operation.outcome] = $operationCounts[$operation.outcome] + 1
    }
}
$checkCounts = [ordered]@{ "pass" = 0; "partial" = 0; "failed" = 0; "blocked" = 0; "untested" = 0; "n/a" = 0 }
foreach ($check in $checks) {
    $checkCounts[$check.outcome] = $checkCounts[$check.outcome] + 1
}

$sdkForEnvironment = $null
foreach ($candidate in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT)) {
    if ($candidate) { $sdkForEnvironment = $candidate; break }
}
$cargoCommand = Get-Command cargo -ErrorAction SilentlyContinue
$cargoPath = $null
if ($cargoCommand) { $cargoPath = $cargoCommand.Source }

$results = [ordered]@{
    schemaVersion = 1
    generatedAt   = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    tier          = 0
    tierName      = "fixtures"
    environment   = [ordered]@{
        os         = [System.Environment]::OSVersion.VersionString
        powershell = $PSVersionTable.PSVersion.ToString()
        androidSdk = $sdkForEnvironment
        javaHome   = $env:JAVA_HOME
        adb        = $deviceInfo.adb
        devices    = @($deviceInfo.devices)
        cargo      = $cargoPath
    }
    checks   = @($checks)
    projects = @($projects)
    summary  = [ordered]@{
        operations = $operationCounts
        checks     = $checkCounts
    }
}

$json = $results | ConvertTo-Json -Depth 12
[System.IO.File]::WriteAllText($resultsPath, $json, (New-Object System.Text.UTF8Encoding($false)))

# ---------------------------------------------------------------------------
# Console summary
# ---------------------------------------------------------------------------
Write-Host ""
Write-Host "Results written to $resultsPath"
foreach ($check in $checks) {
    $line = "  check {0}: {1}" -f $check.name, $check.outcome
    if ($check.summary) { $line = $line + " ($($check.summary))" }
    Write-Host $line
}
foreach ($project in $projects) {
    $parts = @()
    foreach ($key in $project.operations.Keys) {
        $parts += ("{0}={1}" -f $key, $project.operations[$key].outcome)
    }
    Write-Host ("  {0}: {1}" -f $project.name, ($parts -join " "))
}
Write-Host ""
Write-Host ("Summary: operations pass={0} partial={1} failed={2} blocked={3} untested={4} n/a={5}; checks pass={6} failed={7}" -f `
    $operationCounts["pass"], $operationCounts["partial"], $operationCounts["failed"], $operationCounts["blocked"], $operationCounts["untested"], $operationCounts["n/a"], `
    $checkCounts["pass"], $checkCounts["failed"])

if ($operationCounts["failed"] -gt 0 -or $checkCounts["failed"] -gt 0) { exit 1 }
exit 0
