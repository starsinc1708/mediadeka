[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Binary,
    [string]$TargetDir = '',
    [string]$Features = '',
    [string]$CargoProfile = '',
    [string]$ExpectedSha256 = '',
    [string]$OutputFile = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$binaryPath = [System.IO.Path]::GetFullPath($Binary)
if ([string]::IsNullOrWhiteSpace($TargetDir)) {
    $TargetDir = $env:CARGO_TARGET_DIR
}
if ([string]::IsNullOrWhiteSpace($TargetDir)) {
    throw 'Specify -TargetDir or CARGO_TARGET_DIR for this worktree.'
}
$targetPath = [System.IO.Path]::GetFullPath($TargetDir)
$targetExists = Test-Path -LiteralPath $targetPath -PathType Container
$binaryExists = Test-Path -LiteralPath $binaryPath -PathType Leaf
$binaryInsideTarget = $binaryPath.StartsWith($targetPath.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)
$targetInsideWorktree = $targetPath.StartsWith($repositoryRoot.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)
$gitRevision = (& git -C $repositoryRoot rev-parse HEAD).Trim()
$gitBranch = (& git -C $repositoryRoot rev-parse --abbrev-ref HEAD).Trim()
$gitStatus = @(& git -C $repositoryRoot status --porcelain=v1)
$commitTimeUtc = [DateTimeOffset]::Parse((& git -C $repositoryRoot show -s --format=%cI HEAD).Trim()).UtcDateTime
$binaryLength = $null
$binaryLastWriteUtc = $null
$sha256 = $null
if ($binaryExists) {
    $item = Get-Item -LiteralPath $binaryPath
    $binaryLength = $item.Length
    $binaryLastWriteUtc = $item.LastWriteTimeUtc
    $sha256 = (Get-FileHash -LiteralPath $binaryPath -Algorithm SHA256).Hash
}
$sha256Matches = $null
if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256) -and $null -ne $sha256) {
    $sha256Matches = [string]::Equals($sha256, $ExpectedSha256, [System.StringComparison]::OrdinalIgnoreCase)
}
$binaryNotOlderThanCommit = $null
if ($null -ne $binaryLastWriteUtc) {
    $binaryNotOlderThanCommit = $binaryLastWriteUtc -ge $commitTimeUtc
}
$record = [ordered]@{
    recordedAtUtc = [DateTime]::UtcNow.ToString('o')
    worktree = $repositoryRoot
    targetDir = $targetPath
    git = [ordered]@{
        revision = $gitRevision
        branch = $gitBranch
        commitTimeUtc = $commitTimeUtc.ToString('o')
        dirtyCount = $gitStatus.Count
        dirtyEntries = $gitStatus
    }
    build = [ordered]@{
        features = $Features
        cargoProfile = $CargoProfile
    }
    binary = [ordered]@{
        path = $binaryPath
        exists = $binaryExists
        length = $binaryLength
        lastWriteTimeUtc = if ($null -ne $binaryLastWriteUtc) { $binaryLastWriteUtc.ToString('o') } else { $null }
        sha256 = $sha256
        expectedSha256 = if ([string]::IsNullOrWhiteSpace($ExpectedSha256)) { $null } else { $ExpectedSha256 }
    }
    checks = [ordered]@{
        targetExists = $targetExists
        binaryInsideTarget = $binaryInsideTarget
        targetInsideWorktree = $targetInsideWorktree
        sha256MatchesRecorded = $sha256Matches
        binaryNotOlderThanCommit = $binaryNotOlderThanCommit
        cleanTree = $gitStatus.Count -eq 0
    }
}
$json = $record | ConvertTo-Json -Depth 8
if ([string]::IsNullOrWhiteSpace($OutputFile)) {
    $json
} else {
    $outputPath = [System.IO.Path]::GetFullPath($OutputFile)
    $parent = Split-Path -Parent $outputPath
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }
    [System.IO.File]::WriteAllText($outputPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    $json
}
