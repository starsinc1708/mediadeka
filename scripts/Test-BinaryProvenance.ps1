[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) ('mediadeka-provenance-' + [guid]::NewGuid().ToString('N')))).FullName
try {
    $repository = [IO.Directory]::CreateDirectory((Join-Path $root 'repository')).FullName
    $scripts = [IO.Directory]::CreateDirectory((Join-Path $repository 'scripts')).FullName
    $target = [IO.Directory]::CreateDirectory((Join-Path $repository 'target')).FullName
    $tool = Join-Path $scripts 'Get-BinaryProvenance.ps1'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Get-BinaryProvenance.ps1') -Destination $tool
    & git init -q $repository
    if ($LASTEXITCODE -ne 0) { throw 'Could not initialize fixture repository.' }
    & git -C $repository -c user.email=fixture@example.invalid -c user.name=fixture -c commit.gpgSign=false commit -q --allow-empty -m fixture
    if ($LASTEXITCODE -ne 0) { throw 'Could not commit fixture repository.' }

    $binary = Join-Path $target 'fixture.bin'
    [IO.File]::WriteAllText($binary, 'Mediadeka fixture')
    $hash = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
    $wrongHash = '0' * 64
    $record = & $tool -Binary $binary -TargetDir $target -VerifyArtifact -ExpectedSha256 $hash | ConvertFrom-Json
    if (!$record.checks.targetInsideWorktree -or !$record.checks.binaryInsideTarget -or !$record.checks.sha256MatchesRecorded) {
        throw 'Verification rejected the correct artifact.'
    }
    function Assert-ProvenanceRejected([string]$Path, [string]$Expected, [string]$Reason) {
        try {
            $null = & $tool -Binary $Path -TargetDir $target -VerifyArtifact -ExpectedSha256 $Expected
        } catch {
            if (!$_.Exception.Message.Contains($Reason)) { throw }
            return
        }
        throw "Expected rejection for $Reason"
    }

    Assert-ProvenanceRejected $binary $wrongHash 'SHA-256 does not match'
    Assert-ProvenanceRejected $binary '' 'requires a recorded'
    $report = & $tool -Binary $binary -TargetDir $target -ExpectedSha256 $wrongHash | ConvertFrom-Json
    if ($report.checks.sha256MatchesRecorded -ne $false) { throw 'Diagnostic mode lost the mismatch.' }
    $sibling = [IO.Directory]::CreateDirectory((Join-Path $repository 'target-other')).FullName
    $other = Join-Path $sibling 'fixture.bin'
    Copy-Item -LiteralPath $binary -Destination $other
    Assert-ProvenanceRejected $other $hash 'under the target directory'
    if (!(Test-Path -LiteralPath (Join-Path $repository 'TARGET'))) {
        $upper = [IO.Directory]::CreateDirectory((Join-Path $repository 'TARGET')).FullName
        $caseNeighbor = Join-Path $upper 'fixture.bin'
        Copy-Item -LiteralPath $binary -Destination $caseNeighbor
        Assert-ProvenanceRejected $caseNeighbor $hash 'under the target directory'
    }
    if ([IO.Path]::DirectorySeparatorChar -eq '/') {
        $link = Join-Path $target 'redirected'
        $null = New-Item -ItemType SymbolicLink -Path $link -Target $sibling
        Assert-ProvenanceRejected (Join-Path $link 'fixture.bin') $hash 'symbolic link or junction'
    }
    Write-Output 'Artifact provenance checks passed.'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
