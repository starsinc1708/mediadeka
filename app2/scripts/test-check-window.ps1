$ErrorActionPreference = 'Stop'
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('mediadeka-smoke-test-' + [guid]::NewGuid().ToString('N'))
$previousProfile = $env:MEDIADEKA_PROFILE_DIR
$global:smokeProfiles = [Collections.Generic.List[string]]::new()

function Confirm-MediadekaSmokeProcess([System.Diagnostics.ProcessStartInfo]$StartInfo) {
    if ($StartInfo.UseShellExecute -or !$StartInfo.CreateNoWindow) {
        throw 'Smoke must configure a per-process environment without a new console.'
    }
    $global:smokeProfiles.Add($StartInfo.EnvironmentVariables['MEDIADEKA_PROFILE_DIR'])
    throw 'Intercepted smoke process'
}
Set-Alias -Name Start-MediadekaSmokeProcess -Value Confirm-MediadekaSmokeProcess

try {
    $null = New-Item -ItemType Directory -Path $testRoot
    $exe = Join-Path $testRoot 'fixture.exe'
    $null = New-Item -ItemType File -Path $exe
    $evidence = Join-Path $testRoot 'evidence'
    Remove-Item Env:MEDIADEKA_PROFILE_DIR -ErrorAction SilentlyContinue
    for ($i = 0; $i -lt 2; $i++) {
        try {
            & (Join-Path $PSScriptRoot 'check-window.ps1') -Executable $exe -Evidence $evidence
            throw 'The smoke process was not intercepted.'
        } catch {
            if ($_.Exception.Message -ne 'Intercepted smoke process') { throw }
        }
    }
    if ($global:smokeProfiles.Count -ne 2 -or $global:smokeProfiles[0] -eq $global:smokeProfiles[1]) {
        throw 'Default smoke profiles must be distinct.'
    }
    foreach ($profile in $global:smokeProfiles) {
        if (!(Test-Path -LiteralPath $profile -PathType Container) -or
            (Split-Path -Parent $profile) -ne $evidence) {
            throw 'Default smoke profile was not created inside the evidence directory.'
        }
    }
    if ($env:MEDIADEKA_PROFILE_DIR) { throw 'Smoke modified the parent environment.' }
    $explicitProfile = Join-Path $testRoot 'explicit-profile'
    $env:MEDIADEKA_PROFILE_DIR = $explicitProfile
    try {
        & (Join-Path $PSScriptRoot 'check-window.ps1') -Executable $exe -Evidence $evidence
        throw 'The smoke process was not intercepted.'
    } catch {
        if ($_.Exception.Message -ne 'Intercepted smoke process') { throw }
    }
    if ($global:smokeProfiles[2] -ne $explicitProfile -or $env:MEDIADEKA_PROFILE_DIR -ne $explicitProfile) {
        throw 'Explicit smoke profile was not preserved.'
    }
    Write-Output 'Smoke profile isolation checks passed.'
} finally {
    $env:MEDIADEKA_PROFILE_DIR = $previousProfile
    $resolvedRoot = [IO.Path]::GetFullPath($testRoot)
    if ([IO.Path]::GetDirectoryName($resolvedRoot) -eq [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') -and
        [IO.Path]::GetFileName($resolvedRoot).StartsWith('mediadeka-smoke-test-')) {
        Remove-Item -LiteralPath $resolvedRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    Remove-Variable smokeProfiles -Scope Global -ErrorAction SilentlyContinue
}
