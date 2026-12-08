param(
    [string]$Capture = "$PSScriptRoot/../target/debug/examples/capture-window.exe",
    [string]$Evidence = "$PSScriptRoot/../target/acceptance/backup"
)

$ErrorActionPreference = 'Stop'
if ([System.Environment]::OSVersion.Platform -ne 'Win32NT') {
    throw 'The backup acceptance harness runs on Windows only.'
}

function Need([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Read-Json([string]$Path) {
    Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
}

$exe = (Resolve-Path -LiteralPath $Capture).ProviderPath
$evidence = (New-Item -ItemType Directory -Path $Evidence -Force).FullName
$log = Join-Path $evidence 'capture.log'

$output = & $exe --backup-settings $evidence 2>&1
$code = $LASTEXITCODE
$output | Set-Content -LiteralPath $log -Encoding utf8
if ($code -ne 0) {
    throw "The backup capture harness failed with exit code $code. See $log."
}

$summary = [ordered]@{
    capture = $exe
    capture_exit = $code
    log = $log
    scenes = [ordered]@{}
    passed = $false
}

foreach ($name in @('1440x900', '800x400')) {
    $directory = Join-Path $evidence $name
    $report = Read-Json (Join-Path $directory 'backup.json')
    $archivePath = Join-Path $directory 'Mediadeka.mediadeka-backup'

    Need ($report.busy.busy -eq $true) "${name}: the second export was not blocked while the first was busy."
    Need (![string]::IsNullOrWhiteSpace($report.busy.progress)) "${name}: the export did not announce its busy state."

    Need (Test-Path -LiteralPath $archivePath -PathType Leaf) "${name}: the export did not create an archive."
    Need (!(Test-Path -LiteralPath "$archivePath.part")) "${name}: the export left a partial file."
    Need (!(Test-Path -LiteralPath (Join-Path $directory 'ignored.mediadeka-backup'))) `
        "${name}: the ignored second export still wrote an archive."

    Need ($report.archive.format -eq 'mediadeka-profile-backup') "${name}: the archive format is wrong."
    Need ($report.archive.format_version -eq 2) "${name}: the archive format version is wrong."
    Need ($report.archive.bytes -gt 0) "${name}: the archive is empty."
    Need ($report.archive.digest -match '^[0-9a-f]{64}$') "${name}: the archive digest is malformed."
    Need (@($report.archive.sections).Count -ge 6) "${name}: the archive does not list its sections."
    Need ($report.archive.credential_markers -eq $false) "${name}: the archive contains credential markers."

    $written = Read-Json $archivePath
    Need ($written.integrity.algorithm -eq 'sha256') "${name}: the written archive has no sha256 integrity."
    Need ($written.integrity.digest -eq $report.archive.digest) "${name}: the written digest differs from the report."
    Need (($written | ConvertTo-Json -Depth 24).ToLowerInvariant() -notmatch 'credential_ref|refresh_token|access_token|cookie|vault|secret') `
        "${name}: the written archive exposes secret material."

    $warnings = @($report.merge.state.operation.preview.warnings | ForEach-Object { $_.warning })
    Need ($warnings -contains 'missing-local-files') "${name}: the merge preview hid the missing local files."
    Need (@($report.merge.state.operation.preview.sections).Count -gt 0) "${name}: the merge preview lists no sections."
    Need ($report.merged.state.operation.outcome -match 'Перезапустите') "${name}: the merge import did not report completion."

    Need ($report.confirm.state.operation.confirm -eq $true) "${name}: replace did not ask for confirmation."
    Need ($report.cancel.state.operation.confirm -eq $false) "${name}: cancel did not leave the confirmation."
    Need ($null -eq $report.cancel.state.operation.outcome) "${name}: cancel still imported the archive."
    Need ($null -ne $report.cancel.state.operation.preview) "${name}: cancel discarded the loaded archive."
    Need ($report.imported.state.operation.outcome -match 'Перезапустите') "${name}: the confirmed replace did not report completion."

    Need (![string]::IsNullOrWhiteSpace($report.broken.state.operation.error)) "${name}: a damaged archive showed no error."
    Need ($null -eq $report.broken.state.operation.preview) "${name}: a damaged archive left a stale preview for import."
    Need ($report.broken.state.operation.archive -eq $false) "${name}: a damaged archive kept the previous archive loaded."
    Need ($report.broken.import -eq $false) "${name}: a damaged archive still offers the import action."
    Need (![string]::IsNullOrWhiteSpace($report.broken.error)) "${name}: the damaged archive frame exposes no error text."

    foreach ($frame in @(
            'backup-empty', 'backup-exported', 'backup-report', 'backup-warning',
            'backup-merged', 'backup-confirm', 'backup-cancel', 'backup-outcome',
            'backup-error', 'settings-bottom')) {
        $path = Join-Path $directory "$frame.png"
        Need (Test-Path -LiteralPath $path -PathType Leaf) "${name}: missing frame $frame.png."
        Need ((Get-Item -LiteralPath $path).Length -gt 0) "${name}: empty frame $frame.png."
    }

    $tree = Get-Content -LiteralPath (Join-Path $directory 'backup-warning.json') -Raw
    Need ($tree.Contains('settings-backup-import')) "${name}: the report is missing the import action."
    Need ($tree.Contains('settings-backup-replace')) "${name}: the report is missing the replace policy."
    $confirmTree = Get-Content -LiteralPath (Join-Path $directory 'backup-confirm.json') -Raw
    foreach ($id in @('settings-backup-cancel', 'settings-backup-confirm')) {
        Need ($confirmTree.Contains($id)) "${name}: the confirmation tree is missing $id."
    }

    $summary.scenes[$name] = [ordered]@{
        archive_bytes = $report.archive.bytes
        digest = $report.archive.digest
        sections = @($report.archive.sections)
        busy_progress = $report.busy.progress
        merge_warnings = $warnings
        merge_outcome = $report.merged.state.operation.outcome
        replace_confirmation = $true
        replace_cancelled = $true
        replace_imported = $true
        damaged_archive_rejected = $true
        frames = 10
    }
}

$summary.passed = $true
$result = $summary | ConvertTo-Json -Depth 6
$result | Set-Content -LiteralPath (Join-Path $evidence 'result.json') -Encoding utf8
$result
