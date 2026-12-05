[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Low')]
param(
    [switch]$Plan,
    [string]$OutputDir = '',
    [string]$TargetDir = '',
    [string]$ColdTargetDir = '',
    [switch]$Cold,
    [ValidateSet('dev', 'release')]
    [string]$Profile = 'dev',
    [ValidateRange(0, 1024)]
    [int]$Jobs = 0,
    [string]$BuildFeatures = 'embedded-dxbc',
    [string]$TestFeatures = 'capture,embedded-dxbc',
    [string]$TouchFile = 'src/lib.rs',
    [ValidateSet(0, 1)]
    [int]$CargoIncremental = 0,
    [switch]$SkipIncremental,
    [switch]$SkipTests,
    [switch]$SkipTestCompile,
    [switch]$SkipDocsCommentsGate,
    [switch]$IncludeFastGate,
    [switch]$IncludeIntegration,
    [switch]$IncludeFullGate,
    [switch]$IncludeE2E,
    [switch]$ContinueOnFailure,
    [switch]$RequireClean
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:AppRoot = Split-Path -Parent $PSScriptRoot
$script:RepositoryRoot = Split-Path -Parent $script:AppRoot
$script:CallerDirectory = (Get-Location).Path
$script:PlanOnly = $Plan.IsPresent -or $WhatIfPreference
$script:NoWrites = $script:PlanOnly
$script:LogFile = $null
$script:RunDirectory = $null
$script:Failed = $false
$script:Scenarios = @()
$script:StartedAtUtc = [DateTime]::UtcNow

function Write-Log {
    param([string]$Message)
    $line = '[{0}] {1}' -f ([DateTime]::UtcNow.ToString('o')), $Message
    Write-Host $line
    if ($null -ne $script:LogFile) {
        Add-Content -LiteralPath $script:LogFile -Value $line -Encoding UTF8
    }
}

function Resolve-FullPath {
    param([string]$PathValue, [string]$Base)
    if ([string]::IsNullOrWhiteSpace($PathValue)) {
        return $null
    }
    if ([System.IO.Path]::IsPathRooted($PathValue)) {
        return [System.IO.Path]::GetFullPath($PathValue)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $Base $PathValue))
}

function Get-CargoProcesses {
    $names = @('cargo', 'rustc', 'cargo-clippy', 'clippy-driver', 'rustdoc')
    return @(Get-Process -Name $names -ErrorAction SilentlyContinue)
}

function Assert-NoCargoProcess {
    $busy = @(Get-CargoProcesses)
    if ($busy.Count -eq 0) {
        return
    }
    $list = ($busy | ForEach-Object { '{0}({1})' -f $_.ProcessName, $_.Id }) -join ', '
    throw "Refusing to measure while another cargo or rustc process is active: $list"
}

function Get-NativeText {
    param([string]$File, [string[]]$Arguments)
    try {
        $output = & $File @Arguments 2>&1
        if ($LASTEXITCODE -ne 0) {
            return $null
        }
        return (($output | ForEach-Object { $_.ToString() }) -join "`n").Trim()
    } catch {
        return $null
    }
}

function Get-GitText {
    param([string[]]$Arguments)
    try {
        $output = & git -C $script:RepositoryRoot @Arguments 2>&1
        if ($LASTEXITCODE -ne 0) {
            return $null
        }
        return (($output | ForEach-Object { $_.ToString() }) -join "`n").Trim()
    } catch {
        return $null
    }
}

function Get-GitLines {
    param([string[]]$Arguments)
    try {
        $output = & git -C $script:RepositoryRoot @Arguments 2>&1
        if ($LASTEXITCODE -ne 0) {
            return @()
        }
        $lines = @()
        foreach ($line in $output) {
            $text = $line.ToString()
            if (-not [string]::IsNullOrWhiteSpace($text)) {
                $lines += $text
            }
        }
        return $lines
    } catch {
        return @()
    }
}

function Get-CimFirst {
    param([string]$ClassName, [string]$Namespace = 'root\cimv2')
    try {
        return Get-CimInstance -ClassName $ClassName -Namespace $Namespace -ErrorAction Stop |
            Select-Object -First 1
    } catch {
        return $null
    }
}

function Get-VideoControllers {
    try {
        $controllers = @(Get-CimInstance -ClassName Win32_VideoController -Namespace 'root\cimv2' -ErrorAction Stop)
        $result = @()
        foreach ($controller in $controllers) {
            $result += [ordered]@{
                name = $controller.Name
                driver_version = $controller.DriverVersion
                width = $controller.CurrentHorizontalResolution
                height = $controller.CurrentVerticalResolution
                refresh_hz = $controller.CurrentRefreshRate
            }
        }
        return $result
    } catch {
        return @()
    }
}

function Set-ProcessEnvironment {
    param([string]$Name, [string]$Value)
    [Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
}

function Restore-ProcessEnvironment {
    param([string]$Name, [string]$Value)
    if ($null -eq $Value) {
        [Environment]::SetEnvironmentVariable($Name, $null, 'Process')
    } else {
        [Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
    }
}

function Format-Command {
    param([string]$File, [string[]]$Arguments)
    $parts = @($File)
    foreach ($argument in $Arguments) {
        if ($argument -match '\s') {
            $parts += ('"{0}"' -f $argument)
        } else {
            $parts += $argument
        }
    }
    return ($parts -join ' ')
}

function Get-TestMetrics {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return $null
    }
    $matches = @(Select-String -LiteralPath $Path -Pattern 'test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored')
    if ($matches.Count -eq 0) {
        return $null
    }
    $passed = 0
    $failed = 0
    $ignored = 0
    foreach ($match in $matches) {
        $passed += [int]$match.Matches[0].Groups[2].Value
        $failed += [int]$match.Matches[0].Groups[3].Value
        $ignored += [int]$match.Matches[0].Groups[4].Value
    }
    return [ordered]@{
        test_result_lines = $matches.Count
        passed = $passed
        failed = $failed
        ignored = $ignored
    }
}

function Get-BuildArtifacts {
    param([string]$Target, [bool]$Release)
    $profileDirectory = 'debug'
    if ($Release) {
        $profileDirectory = 'release'
    }
    $root = Join-Path $Target $profileDirectory
    $candidates = @(
        (Join-Path $root 'mediadeka.exe'),
        (Join-Path $root 'examples\capture-window.exe')
    )
    $artifacts = @()
    foreach ($candidate in $candidates) {
        if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            continue
        }
        $item = Get-Item -LiteralPath $candidate
        $hash = Get-FileHash -LiteralPath $candidate -Algorithm SHA256
        $artifacts += [ordered]@{
            path = $item.FullName
            length_bytes = $item.Length
            last_write_utc = $item.LastWriteTimeUtc.ToString('o')
            sha256 = $hash.Hash
        }
    }
    return $artifacts
}

function Invoke-Scenario {
    param(
        [string]$Name,
        [string]$Role,
        [string]$File,
        [string[]]$Arguments,
        [string]$Target,
        [string]$LogPath,
        [hashtable]$Environment
    )
    $command = Format-Command -File $File -Arguments $Arguments
    if ($script:PlanOnly) {
        Write-Log ('PLAN {0}: {1}' -f $Name, $command)
        Write-Log ('PLAN {0}: CARGO_TARGET_DIR={1}' -f $Name, $Target)
        if ($null -ne $Environment) {
            foreach ($key in $Environment.Keys) {
                Write-Log ('PLAN {0}: {1}={2}' -f $Name, $key, $Environment[$key])
            }
        }
        return [ordered]@{
            name = $Name
            role = $Role
            command = $command
            working_directory = $script:AppRoot
            target_dir = $Target
            environment = $Environment
            started_at_utc = $null
            duration_seconds = $null
            exit_code = $null
            outcome = 'planned'
            log = $null
            metrics = $null
            artifacts = @()
        }
    }

    Add-Content -LiteralPath $LogPath -Value ('[{0}] command: {1}' -f ([DateTime]::UtcNow.ToString('o')), $command) -Encoding UTF8
    Write-Log ('START {0}: {1}' -f $Name, $command)

    $savedTarget = [Environment]::GetEnvironmentVariable('CARGO_TARGET_DIR', 'Process')
    $savedJobs = [Environment]::GetEnvironmentVariable('CARGO_BUILD_JOBS', 'Process')
    $savedIncremental = [Environment]::GetEnvironmentVariable('CARGO_INCREMENTAL', 'Process')
    $extraNames = @()
    $extraValues = @{}
    if ($null -ne $Environment) {
        foreach ($key in $Environment.Keys) {
            $extraNames += $key
            $extraValues[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
        }
    }

    $started = [DateTime]::UtcNow
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $exitCode = -1
    $pushedLocation = $false
    try {
        Push-Location -LiteralPath $script:AppRoot
        $pushedLocation = $true
        Set-ProcessEnvironment -Name 'CARGO_TARGET_DIR' -Value $Target
        Set-ProcessEnvironment -Name 'CARGO_BUILD_JOBS' -Value ([string]$Jobs)
        Set-ProcessEnvironment -Name 'CARGO_INCREMENTAL' -Value ([string]$CargoIncremental)
        if ($null -ne $Environment) {
            foreach ($key in $Environment.Keys) {
                Set-ProcessEnvironment -Name $key -Value ([string]$Environment[$key])
            }
        }
        & $File @Arguments 2>&1 | Tee-Object -FilePath $LogPath -Append | Out-Host
        $exitCode = $LASTEXITCODE
    } catch {
        $exitCode = 127
        Write-Log ('ERROR {0}: {1}' -f $Name, $_.Exception.Message)
        Add-Content -LiteralPath $LogPath -Value ('[{0}] error: {1}' -f ([DateTime]::UtcNow.ToString('o')), $_.Exception.Message) -Encoding UTF8
    } finally {
        $timer.Stop()
        if ($pushedLocation) {
            Pop-Location
        }
        Restore-ProcessEnvironment -Name 'CARGO_TARGET_DIR' -Value $savedTarget
        Restore-ProcessEnvironment -Name 'CARGO_BUILD_JOBS' -Value $savedJobs
        Restore-ProcessEnvironment -Name 'CARGO_INCREMENTAL' -Value $savedIncremental
        foreach ($key in $extraNames) {
            Restore-ProcessEnvironment -Name $key -Value $extraValues[$key]
        }
    }

    $outcome = 'passed'
    if ($exitCode -ne 0) {
        $outcome = 'failed'
        $script:Failed = $true
    }
    $duration = [Math]::Round($timer.Elapsed.TotalSeconds, 3)
    Write-Log ('END {0}: exit={1} duration={2}s outcome={3}' -f $Name, $exitCode, $duration, $outcome)

    return [ordered]@{
        name = $Name
        role = $Role
        command = $command
        working_directory = $script:AppRoot
        target_dir = $Target
        environment = $Environment
        started_at_utc = $started.ToString('o')
        duration_seconds = $duration
        exit_code = $exitCode
        outcome = $outcome
        log = $LogPath
        metrics = $null
        artifacts = @()
    }
}

$release = $Profile -eq 'release'
if ($Jobs -le 0) {
    $configuredJobs = [Environment]::GetEnvironmentVariable('CARGO_BUILD_JOBS', 'Process')
    $parsedJobs = 0
    if (-not [string]::IsNullOrWhiteSpace($configuredJobs) -and [int]::TryParse($configuredJobs, [ref]$parsedJobs) -and $parsedJobs -gt 0) {
        $Jobs = $parsedJobs
    } else {
        $Jobs = [Environment]::ProcessorCount
    }
}

$ambientTarget = [Environment]::GetEnvironmentVariable('CARGO_TARGET_DIR', 'Process')
$targetArgument = $TargetDir
if ([string]::IsNullOrWhiteSpace($targetArgument)) {
    $targetArgument = Join-Path $script:AppRoot 'target'
}
$targetRoot = Resolve-FullPath -PathValue $targetArgument -Base $script:CallerDirectory
$repositoryPrefix = $script:RepositoryRoot.TrimEnd('\') + '\'
$targetWithSeparator = $targetRoot.TrimEnd('\') + '\'
if ($targetRoot.TrimEnd('\') -ieq $script:RepositoryRoot.TrimEnd('\')) {
    throw "TargetDir must not be the repository root: $targetRoot"
}
if (-not $targetWithSeparator.StartsWith($repositoryPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "TargetDir must belong to this worktree: $targetRoot"
}

if ($Cold) {
    if ([string]::IsNullOrWhiteSpace($ColdTargetDir)) {
        throw 'Cold measurement is opt-in and requires -ColdTargetDir with an empty or absent directory.'
    }
    $coldRoot = Resolve-FullPath -PathValue $ColdTargetDir -Base $script:CallerDirectory
    if ($coldRoot.TrimEnd('\') -eq $targetRoot.TrimEnd('\')) {
        throw 'ColdTargetDir must differ from TargetDir.'
    }
    if (Test-Path -LiteralPath $coldRoot -PathType Leaf) {
        throw "ColdTargetDir is a file: $coldRoot"
    }
    if (Test-Path -LiteralPath $coldRoot -PathType Container) {
        $existing = @(Get-ChildItem -LiteralPath $coldRoot -Force)
        if ($existing.Count -gt 0) {
            throw "ColdTargetDir is not empty: $coldRoot"
        }
    }
} else {
    $coldRoot = $null
}

if (-not $script:PlanOnly) {
    Assert-NoCargoProcess
}

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $outputRoot = Join-Path $targetRoot 'acceptance\build-measurement'
} else {
    $outputRoot = Resolve-FullPath -PathValue $OutputDir -Base $script:CallerDirectory
}
$runName = '{0}-{1}' -f ([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssZ')), ([guid]::NewGuid().ToString('N').Substring(0, 8))

if (-not $script:NoWrites) {
    $script:RunDirectory = Join-Path $outputRoot $runName
    New-Item -ItemType Directory -Path $script:RunDirectory -Force | Out-Null
    $script:LogFile = Join-Path $script:RunDirectory 'measure-build.log'
    Write-Log ("Mediadeka build measurement {0}" -f $runName)
} else {
    Write-Log ("Mediadeka build measurement plan {0} (no files written)" -f $runName)
    Write-Log "Plan mode: True"
}

if ($script:PlanOnly) {
    $busy = @(Get-CargoProcesses)
    if ($busy.Count -gt 0) {
        $list = ($busy | ForEach-Object { '{0}({1})' -f $_.ProcessName, $_.Id }) -join ', '
        Write-Log "WARNING: cargo or rustc is active; a real run would refuse: $list"
    }
}

$touchPath = Resolve-FullPath -PathValue $TouchFile -Base $script:AppRoot
if (-not $script:SkipIncremental) {
    if (-not (Test-Path -LiteralPath $touchPath -PathType Leaf)) {
        throw "TouchFile does not exist: $touchPath"
    }
}

$gitStatus = @(Get-GitLines -Arguments @('status', '--porcelain'))
$gitCommit = Get-GitText -Arguments @('rev-parse', 'HEAD')
$gitBranch = Get-GitText -Arguments @('rev-parse', '--abbrev-ref', 'HEAD')
$gitSubject = Get-GitText -Arguments @('log', '-1', '--format=%s')
$dirty = $gitStatus.Count -gt 0
if ($RequireClean -and $dirty) {
    throw 'The working tree is dirty and -RequireClean was requested.'
}

$processor = Get-CimFirst -ClassName 'Win32_Processor'
$operatingSystem = Get-CimFirst -ClassName 'Win32_OperatingSystem'
$videoControllers = @(Get-VideoControllers)
$sccacheCommand = Get-Command sccache -ErrorAction SilentlyContinue

$rustcVersion = $null
$cargoVersion = $null
$rustcVerbose = $null
$rustupToolchain = $null
$sccacheVersion = $null
if (-not $script:PlanOnly) {
    $rustcVersion = Get-NativeText -File 'rustc' -Arguments @('--version')
    $rustcVerbose = Get-NativeText -File 'rustc' -Arguments @('--version', '--verbose')
    $cargoVersion = Get-NativeText -File 'cargo' -Arguments @('--version')
    $rustupToolchain = Get-NativeText -File 'rustup' -Arguments @('show', 'active-toolchain')
    if ($null -ne $sccacheCommand) {
        $sccacheVersion = Get-NativeText -File 'sccache' -Arguments @('--version')
    }
}

$buildArguments = @('build', '--locked')
if ($release) {
    $buildArguments += '--release'
}
if (-not [string]::IsNullOrWhiteSpace($BuildFeatures)) {
    $buildArguments += @('--features', $BuildFeatures)
}
$buildArguments += @('-j', [string]$Jobs)

$testArguments = @('test', '--locked')
if ($release) {
    $testArguments += '--release'
}
if (-not [string]::IsNullOrWhiteSpace($TestFeatures)) {
    $testArguments += @('--features', $TestFeatures)
}
$testArguments += @('--lib', '-j', [string]$Jobs)

$testCompileArguments = @('test', '--no-run', '--locked')
if ($release) {
    $testCompileArguments += '--release'
}
if (-not [string]::IsNullOrWhiteSpace($TestFeatures)) {
    $testCompileArguments += @('--features', $TestFeatures)
}
$testCompileArguments += @('--lib', '-j', [string]$Jobs)

$docsCommentsArguments = @('xtask', 'quality', '--docs', '--comments')
$fastArguments = @('xtask', 'quality', '--fast')
$integrationArguments = @('xtask', 'quality', '--integration')
$fullArguments = @('xtask', 'quality')
$e2eArguments = @('xtask', 'quality', '--e2e')

$scenarioPlan = @()
if ($Cold) {
    $scenarioPlan += [ordered]@{
        name = 'cold-build'
        role = 'cold'
        file = 'cargo'
        arguments = $buildArguments
        target = $coldRoot
        log_name = 'cold-build.log'
        environment = @{}
        touches_file = $false
    }
}
if (-not $SkipIncremental) {
    $scenarioPlan += [ordered]@{
        name = 'warmup-build'
        role = 'warmup'
        file = 'cargo'
        arguments = $buildArguments
        target = $targetRoot
        log_name = 'warmup-build.log'
        environment = @{}
        touches_file = $false
    }
    $scenarioPlan += [ordered]@{
        name = 'noop-incremental-build'
        role = 'noop'
        file = 'cargo'
        arguments = $buildArguments
        target = $targetRoot
        log_name = 'noop-incremental-build.log'
        environment = @{}
        touches_file = $false
    }
    $scenarioPlan += [ordered]@{
        name = 'touched-file-incremental-build'
        role = 'touched'
        file = 'cargo'
        arguments = $buildArguments
        target = $targetRoot
        log_name = 'touched-file-incremental-build.log'
        environment = @{}
        touches_file = $true
    }
}
if (-not $SkipTestCompile) {
    $scenarioPlan += [ordered]@{
        name = 'test-binary-compile'
        role = 'test-compile'
        file = 'cargo'
        arguments = $testCompileArguments
        target = $targetRoot
        log_name = 'test-binary-compile.log'
        environment = @{}
        touches_file = $false
    }
}
if (-not $SkipTests) {
    $scenarioPlan += [ordered]@{
        name = 'library-tests'
        role = 'tests'
        file = 'cargo'
        arguments = $testArguments
        target = $targetRoot
        log_name = 'library-tests.log'
        environment = @{}
        touches_file = $false
    }
}
if (-not $SkipDocsCommentsGate) {
    $scenarioPlan += [ordered]@{
        name = 'docs-comments-gate'
        role = 'docs-comments-gate'
        file = 'cargo'
        arguments = $docsCommentsArguments
        target = $targetRoot
        log_name = 'docs-comments-gate.log'
        environment = @{}
        touches_file = $false
    }
}
if ($IncludeFastGate) {
    $scenarioPlan += [ordered]@{
        name = 'fast-quality-gate'
        role = 'fast-gate'
        file = 'cargo'
        arguments = $fastArguments
        target = $targetRoot
        log_name = 'fast-quality-gate.log'
        environment = @{}
        touches_file = $false
    }
}
if ($IncludeIntegration) {
    $scenarioPlan += [ordered]@{
        name = 'integration-quality-gate'
        role = 'integration-gate'
        file = 'cargo'
        arguments = $integrationArguments
        target = $targetRoot
        log_name = 'integration-quality-gate.log'
        environment = @{}
        touches_file = $false
    }
}
if ($IncludeFullGate) {
    $scenarioPlan += [ordered]@{
        name = 'full-quality-gate'
        role = 'full-gate'
        file = 'cargo'
        arguments = $fullArguments
        target = $targetRoot
        log_name = 'full-quality-gate.log'
        environment = @{}
        touches_file = $false
    }
}
if ($IncludeE2E) {
    $scenarioPlan += [ordered]@{
        name = 'compact-native-e2e'
        role = 'e2e'
        file = 'cargo'
        arguments = $e2eArguments
        target = $targetRoot
        log_name = 'compact-native-e2e.log'
        environment = @{}
        touches_file = $false
    }
}

foreach ($scenario in $scenarioPlan) {
    if ($script:PlanOnly) {
        $null = Invoke-Scenario -Name $scenario.name -Role $scenario.role -File $scenario.file -Arguments $scenario.arguments -Target $scenario.target -LogPath $null -Environment $scenario.environment
        continue
    }
    $logPath = Join-Path $script:RunDirectory $scenario.log_name
    $touchInfo = $null
    if ($scenario.touches_file) {
        $beforeHash = (Get-FileHash -LiteralPath $touchPath -Algorithm SHA256).Hash
        $item = Get-Item -LiteralPath $touchPath
        $originalTimestamp = $item.LastWriteTimeUtc
        $touchInfo = [ordered]@{
            path = $touchPath
            original_last_write_utc = $originalTimestamp.ToString('o')
            touched_last_write_utc = $null
            sha256_before = $beforeHash
            sha256_after = $null
        }
        try {
            $item.LastWriteTimeUtc = [DateTime]::UtcNow
            $touchInfo.touched_last_write_utc = $item.LastWriteTimeUtc.ToString('o')
            $result = Invoke-Scenario -Name $scenario.name -Role $scenario.role -File $scenario.file -Arguments $scenario.arguments -Target $scenario.target -LogPath $logPath -Environment $scenario.environment
        } finally {
            $item.LastWriteTimeUtc = $originalTimestamp
            $touchInfo.sha256_after = (Get-FileHash -LiteralPath $touchPath -Algorithm SHA256).Hash
        }
        $result.metrics = [ordered]@{ touch = $touchInfo }
    } else {
        $result = Invoke-Scenario -Name $scenario.name -Role $scenario.role -File $scenario.file -Arguments $scenario.arguments -Target $scenario.target -LogPath $logPath -Environment $scenario.environment
    }
    if ($scenario.role -eq 'tests') {
        $testMetrics = Get-TestMetrics -Path $logPath
        if ($null -ne $testMetrics) {
            $result.metrics = $testMetrics
        }
    }
    if ($scenario.role -in @('cold', 'warmup', 'noop', 'touched')) {
        $result.artifacts = Get-BuildArtifacts -Target $scenario.target -Release $release
    }
    $script:Scenarios += $result
    if ($result.outcome -eq 'failed' -and -not $ContinueOnFailure) {
        Write-Log 'Stopping after the first failed scenario; use -ContinueOnFailure to measure the rest.'
        break
    }
}

if ($script:PlanOnly) {
    foreach ($scenario in $scenarioPlan) {
        $script:Scenarios += [ordered]@{
            name = $scenario.name
            role = $scenario.role
            command = Format-Command -File $scenario.file -Arguments $scenario.arguments
            working_directory = $script:AppRoot
            target_dir = $scenario.target
            environment = $scenario.environment
            started_at_utc = $null
            duration_seconds = $null
            exit_code = $null
            outcome = 'planned'
            log = $null
            metrics = $null
            artifacts = @()
        }
    }
}

function Get-ScenarioDuration {
    param([string]$Name)
    $match = $script:Scenarios | Where-Object { $_.name -eq $Name } | Select-Object -First 1
    if ($null -eq $match) {
        return $null
    }
    return $match.duration_seconds
}

$osCaption = $null
$osVersion = $null
$osBuild = $null
$physicalMemory = $null
if ($null -ne $operatingSystem) {
    $osCaption = $operatingSystem.Caption
    $osVersion = $operatingSystem.Version
    $osBuild = $operatingSystem.BuildNumber
    $physicalMemory = [int64]$operatingSystem.TotalVisibleMemorySize * 1024
}
$cpuName = $null
if ($null -ne $processor) {
    $cpuName = $processor.Name
}

$manifest = [ordered]@{
    schema = 'mediadeka.build-measurement.v1'
    run_id = $runName
    generated_at_utc = [DateTime]::UtcNow.ToString('o')
    mode = 'measure'
    repository = $script:RepositoryRoot
    app_root = $script:AppRoot
    caller_directory = $script:CallerDirectory
    output_dir = $script:RunDirectory
    git = [ordered]@{
        branch = $gitBranch
        commit = $gitCommit
        subject = $gitSubject
        dirty = $dirty
        status_porcelain = $gitStatus
    }
    environment = [ordered]@{
        os = $osCaption
        os_version = $osVersion
        os_build = $osBuild
        architecture = $env:PROCESSOR_ARCHITECTURE
        cpu = $cpuName
        logical_processors = [Environment]::ProcessorCount
        physical_memory_bytes = $physicalMemory
        video_controllers = $videoControllers
        rustc = $rustcVersion
        rustc_verbose = $rustcVerbose
        cargo = $cargoVersion
        rustup_active_toolchain = $rustupToolchain
        sccache_installed = ($null -ne $sccacheCommand)
        sccache_version = $sccacheVersion
        rustc_wrapper = [Environment]::GetEnvironmentVariable('RUSTC_WRAPPER', 'Process')
    }
    configuration = [ordered]@{
        profile = $Profile
        release = $release
        jobs = $Jobs
        cargo_incremental = $CargoIncremental
        target_dir = $targetRoot
        cold_target_dir = $coldRoot
        ambient_cargo_target_dir = $ambientTarget
        ambient_cargo_target_dir_ignored = $true
        build_features = $BuildFeatures
        test_features = $TestFeatures
        touch_file = $touchPath
        docs_comments_gate_command = Format-Command -File 'cargo' -Arguments $docsCommentsArguments
        fast_gate_enabled = $IncludeFastGate.IsPresent
        integration_gate_enabled = $IncludeIntegration.IsPresent
        full_gate_enabled = $IncludeFullGate.IsPresent
        e2e_enabled = $IncludeE2E.IsPresent
    }
    scenarios = $script:Scenarios
    summary = [ordered]@{
        scenario_count = $script:Scenarios.Count
        failed = $script:Failed
        cold_build_seconds = Get-ScenarioDuration -Name 'cold-build'
        noop_incremental_build_seconds = Get-ScenarioDuration -Name 'noop-incremental-build'
        touched_file_incremental_build_seconds = Get-ScenarioDuration -Name 'touched-file-incremental-build'
        test_binary_compile_seconds = Get-ScenarioDuration -Name 'test-binary-compile'
        library_tests_seconds = Get-ScenarioDuration -Name 'library-tests'
        docs_comments_gate_seconds = Get-ScenarioDuration -Name 'docs-comments-gate'
        fast_gate_seconds = Get-ScenarioDuration -Name 'fast-quality-gate'
        integration_gate_seconds = Get-ScenarioDuration -Name 'integration-quality-gate'
        full_gate_seconds = Get-ScenarioDuration -Name 'full-quality-gate'
        e2e_seconds = Get-ScenarioDuration -Name 'compact-native-e2e'
    }
    policy = [ordered]@{
        deletes_target_directory = $false
        refuses_while_cargo_or_rustc_active = $true
        cold_requires_explicit_empty_target = $true
        ambient_cargo_target_dir_ignored = $true
        actual_display_presentation_measured = $false
        physical_d3d11_device_loss_measured = $false
    }
    artifacts = [ordered]@{
        log = $script:LogFile
        manifest = $null
    }
    notes = @(
        'This script measures build, test and Quality Gate wall time only.',
        'It does not measure GPU timestamps, present cadence or actual display presentation.',
        'Physical D3D11 device loss and TDR recovery are NOT VERIFIED by this script.',
        'Cold builds require an explicit empty or absent target directory and never delete it.',
        'Run v2-docs/quality/performance-baseline.md scenarios for runtime evidence.'
    )
}

if (-not $script:NoWrites) {
    $manifestPath = Join-Path $script:RunDirectory 'build-measurement.json'
    $manifest.artifacts.manifest = $manifestPath
    $manifest | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $manifestPath -Encoding UTF8
    Write-Log ("Manifest: {0}" -f $manifestPath)
    Write-Log 'Summary:'
    Write-Log ("  cold build seconds: {0}" -f $manifest.summary.cold_build_seconds)
    Write-Log ("  no-op incremental seconds: {0}" -f $manifest.summary.noop_incremental_build_seconds)
    Write-Log ("  touched-file incremental seconds: {0}" -f $manifest.summary.touched_file_incremental_build_seconds)
    Write-Log ("  test binary compile seconds: {0}" -f $manifest.summary.test_binary_compile_seconds)
    Write-Log ("  library tests seconds: {0}" -f $manifest.summary.library_tests_seconds)
    Write-Log ("  docs/comments gate seconds: {0}" -f $manifest.summary.docs_comments_gate_seconds)
    Write-Log ("  fast gate seconds: {0}" -f $manifest.summary.fast_gate_seconds)
    Write-Log ("  integration gate seconds: {0}" -f $manifest.summary.integration_gate_seconds)
    Write-Log ("  full gate seconds: {0}" -f $manifest.summary.full_gate_seconds)
    Write-Log ("  compact E2E seconds: {0}" -f $manifest.summary.e2e_seconds)
}

if ($script:PlanOnly) {
    exit 0
}
if ($script:Failed) {
    exit 1
}
exit 0
