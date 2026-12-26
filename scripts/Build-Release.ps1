#requires -Version 7.2
[CmdletBinding()]
param(
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../dist'),
    [switch]$RequireClean,
    [switch]$BuildTorrentWorkerCandidate,
    [switch]$WithTorrentWorker,
    [string]$TorrentWorkerDependencyToolchain,
    [string]$BetaInstallerCompiler,
    [string]$LocalLibmpvDll
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'The Windows x64 package must be built on Windows.' }

$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$target = 'x86_64-pc-windows-msvc'
$features = @('embedded-dxbc')
$revision = & git -C $repository rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0) { throw 'A source commit is required to identify the package.' }
$changes = & git -C $repository status --porcelain --untracked-files=normal
if ($LASTEXITCODE -ne 0) { throw 'Could not inspect the source tree.' }
$dirty = @($changes).Count -gt 0
if (($RequireClean -or $BetaInstallerCompiler) -and $dirty) { throw 'Commit the source changes before packaging.' }
if ($BetaInstallerCompiler -and !$WithTorrentWorker) {
    throw 'The Beta installer requires -WithTorrentWorker.'
}
if ($BetaInstallerCompiler) {
    $BetaInstallerCompiler = (Get-Item -LiteralPath $BetaInstallerCompiler).FullName
}

if ($WithTorrentWorker -and $BuildTorrentWorkerCandidate) {
    throw 'Choose the standalone candidate or the paired Windows validation package.'
}
if (($WithTorrentWorker -or $BuildTorrentWorkerCandidate) -and !$TorrentWorkerDependencyToolchain) {
    throw 'Supply -TorrentWorkerDependencyToolchain for the requested native build.'
}
if (!$WithTorrentWorker -and !$BuildTorrentWorkerCandidate -and $TorrentWorkerDependencyToolchain) {
    throw '-TorrentWorkerDependencyToolchain is only for a native worker build.'
}
$worker = $null
$workerHash = $null
$workerEvidence = $null
$previewRuntime = [ordered]@{}
if ($BuildTorrentWorkerCandidate) {
    $candidate = Join-Path $output ("Mediadeka-torrent-worker-windows-x64-candidate-" + $revision.Substring(0, 12))
    & (Join-Path $PSScriptRoot 'Build-TorrentWorkerCandidate.ps1') -OutputDirectory $candidate -DependencyToolchain $TorrentWorkerDependencyToolchain
    return
}
if ($WithTorrentWorker) {
    $candidate = Join-Path ([IO.Path]::GetTempPath()) ("Mediadeka-native-pair-" + [Guid]::NewGuid())
    $worker = & (Join-Path $PSScriptRoot 'Build-TorrentWorkerCandidate.ps1') -OutputDirectory $candidate -DependencyToolchain $TorrentWorkerDependencyToolchain
    if (@($worker).Count -ne 1 -or !(Test-Path -LiteralPath $worker -PathType Leaf)) {
        throw 'Missing unique verified native worker.'
    }
    $workerEvidence = Join-Path $candidate 'candidate/build-info.json'
    $workerInfo = Get-Content -Raw -LiteralPath $workerEvidence | ConvertFrom-Json
    $workerHash = (Get-FileHash -LiteralPath $worker -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($workerHash -ne $workerInfo.worker_sha256 -or $workerInfo.git_commit -ne $revision) {
        throw 'The verified worker provenance did not match the paired package.'
    }
    $workerSmokeArguments = if ($BetaInstallerCompiler) { @('--startup-timeout', '45') } else { @() }
    & python (Join-Path $repository 'native/torrent-worker/verify_worker.py') $worker @workerSmokeArguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'The Windows worker failed the owned FLAC fixture.' }
    $redist = @(Get-ChildItem -LiteralPath (Join-Path $env:VCToolsRedistDir 'x64') -Directory -Filter 'Microsoft.VC*.CRT')
    if ($redist.Count -ne 1) { throw 'Expected one x64 Visual C++ redistributable directory.' }
    foreach ($dll in @('vcruntime140.dll', 'vcruntime140_1.dll')) {
        $previewRuntime.Add($dll, (Join-Path $redist[0].FullName $dll))
    }
    $vcpkgRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $TorrentWorkerDependencyToolchain))
    $vulkan = Join-Path $candidate 'vulkan-runtime'
    & (Join-Path $vcpkgRoot 'vcpkg.exe') install vulkan-loader:x64-windows --classic "--x-install-root=$vulkan" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'The pinned Vulkan loader build failed.' }
    $previewRuntime.Add('vulkan-1.dll', (Join-Path $vulkan 'x64-windows/bin/vulkan-1.dll'))
    $features += 'windows-torrent-worker'
}

$priorWorkerHash = $env:MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256
Push-Location (Join-Path $repository 'app2')
try {
    $metadataJson = & cargo metadata --locked --format-version 1 --no-deps
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo metadata.' }
    $metadata = ($metadataJson -join "`n") | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'mediadeka').version
    if (!$version) { throw 'Mediadeka version missing from Cargo metadata.' }
    $compiler = & rustc --version
    if ($LASTEXITCODE -ne 0) { throw 'Could not identify rustc.' }
    $env:MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256 = $workerHash
    & cargo build --release --locked --target $target --features ($features -join ',')
    if ($LASTEXITCODE -ne 0) { throw 'Mediadeka build failed.' }
} finally {
    $env:MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256 = $priorWorkerHash
    Pop-Location
}

$sourceExecutable = Join-Path $metadata.target_directory "$target/release/mediadeka.exe"
if (!(Test-Path -LiteralPath $sourceExecutable -PathType Leaf)) { throw 'Build did not produce mediadeka.exe.' }

$name = if ($BetaInstallerCompiler) {
    "Mediadeka-$version-beta-windows-x64"
} elseif ($WithTorrentWorker) {
    "Mediadeka-$version-preview-windows-x64-paired-validation"
} else {
    "Mediadeka-$version-preview-windows-x64"
}
$packagePath = Join-Path $output $name
if ($BetaInstallerCompiler -and (Test-Path -LiteralPath $packagePath)) {
    throw 'Use a fresh output directory for the Beta installer.'
}
$package = (New-Item -ItemType Directory -Force -Path $packagePath).FullName
$libmpv = & (Join-Path $PSScriptRoot 'Get-Libmpv.ps1') -OutputDirectory $package -LocalDll $LocalLibmpvDll
$mediaSourcesName = "$name-media-sources"
New-Item -ItemType Directory -Force -Path (Join-Path $package 'licenses') | Out-Null
$files = [ordered]@{
    'mediadeka.exe' = $sourceExecutable
    'README.md' = Join-Path $repository 'README.md'
    'licenses/GPUI-LICENSE.txt' = Join-Path $repository 'licenses/GPUI-LICENSE.txt'
    'licenses/GPUI-NOTICE.txt' = Join-Path $repository 'licenses/GPUI-NOTICE.txt'
    'licenses/GPUI-Apache-2.0.txt' = Join-Path $repository 'licenses/GPUI-Apache-2.0.txt'
    'licenses/Librespot-MIT.txt' = Join-Path $repository 'licenses/Librespot-MIT.txt'
    'licenses/GolosText-OFL.txt' = Join-Path $repository 'app2/assets/fonts/OFL.txt'
}
$rootLicense = Join-Path $repository 'LICENSE'
if (Test-Path -LiteralPath $rootLicense -PathType Leaf) { $files.Add('LICENSE', $rootLicense) }
if ($WithTorrentWorker) {
    $files.Add('mediadeka-torrent-worker.exe', $worker)
    $files.Add('torrent-worker-build-info.json', $workerEvidence)
    $noticePath = Join-Path $candidate 'candidate/licenses'
    foreach ($notice in Get-ChildItem -LiteralPath $noticePath -File) {
        $files.Add(('licenses/' + $notice.Name), $notice.FullName)
    }
    $files.Add('licenses/Vulkan-Loader.txt', (Join-Path $vulkan 'x64-windows/share/vulkan-loader/copyright'))
    foreach ($entry in $previewRuntime.GetEnumerator()) { $files.Add($entry.Key, $entry.Value) }
}
if ($BetaInstallerCompiler) {
    $mediaNotices = Join-Path $candidate 'media-notices'
    $mediaSources = @(& (Join-Path $PSScriptRoot 'Get-Windows-MediaSources.ps1') `
        -OutputDirectory (Join-Path $output $mediaSourcesName) -NoticeDirectory $mediaNotices -LibmpvSha256 $libmpv.Sha256)
    foreach ($notice in Get-ChildItem -LiteralPath $mediaNotices -File) {
        $files.Add(('licenses/' + $notice.Name), $notice.FullName)
    }
}
foreach ($entry in $files.GetEnumerator()) {
    Copy-Item -LiteralPath $entry.Value -Destination (Join-Path $package $entry.Key) -Force
}

if ($WithTorrentWorker) {
    $packagedWorkerHash = (Get-FileHash -LiteralPath (Join-Path $package 'mediadeka-torrent-worker.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($packagedWorkerHash -ne $workerHash) { throw 'Worker changed after pairing.' }
}

$exeHash = (Get-FileHash -LiteralPath (Join-Path $package 'mediadeka.exe')).Hash.ToLowerInvariant()
$buildInfo = Join-Path $package 'build-info.json'
$provenance = [ordered]@{
    version = $version
    target = $target
    profile = 'release'
    features = $features
    git_commit = $revision
    working_tree_dirty = $dirty
    rustc = $compiler
    cargo_lock_sha256 = (Get-FileHash -LiteralPath (Join-Path $repository 'app2/Cargo.lock')).Hash.ToLowerInvariant()
    executable_sha256 = $exeHash
    includes_libmpv = $true
    libmpv_sha256 = $libmpv.Sha256
    libmpv_source_url = $libmpv.SourceUrl
}
if ($WithTorrentWorker) {
    $provenance['torrent_worker_sha256'] = $workerHash
    $provenance['torrent_worker_status'] = 'paired-validation'
    $runtimeHashes = [ordered]@{}
    foreach ($dll in $previewRuntime.Keys) {
        $runtimeHashes.Add($dll, (Get-FileHash -LiteralPath (Join-Path $package $dll)).Hash.ToLowerInvariant())
    }
    $provenance['bundled_runtime_sha256'] = $runtimeHashes
}
if ($BetaInstallerCompiler) {
    $provenance['channel'] = 'beta'
    $provenance['torrent_worker_status'] = 'bundled-beta'
    $provenance['cargo_target_dir'] = $metadata.target_directory
    $provenance['executable_built_at_utc'] = (Get-Item -LiteralPath $sourceExecutable).LastWriteTimeUtc.ToString('o')
    $provenance['installer_compiler_sha256'] = (Get-FileHash -LiteralPath $BetaInstallerCompiler).Hash.ToLowerInvariant()
    $provenance['media_sources'] = $mediaSources
    $provenance['ffmpeg_upstream_build'] = [ordered]@{
        version = 'N-129133-g1328c5613'
        build_log = 'https://github.com/zhongfly/mpv-winbuild/actions/runs/44539108590/job/135612458698'
        companion_url = 'https://github.com/zhongfly/mpv-winbuild/releases/download/2026-11-19-b7339522cd/ffmpeg-lgpl-x86_64-git-1328c5613.7z'
        companion_sha256 = '2f5ad24eade22e212815246345f455aba30db1db7d6ee5c8d07a9c11c2893dfe'
        companion_configure_version3 = $true
        companion_configure_gpl = $false
        companion_configure_nonfree = $false
    }
}
$provenance | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $buildInfo -Encoding utf8

$zipPath = Join-Path $output "$name.zip"
$temporary = "$zipPath.$([Guid]::NewGuid()).tmp"
try {
    $archive = [IO.Compression.ZipFile]::Open($temporary, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($entry in @($files.Keys) + @('libmpv-2.dll', 'build-info.json')) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $package $entry), $entry, [IO.Compression.CompressionLevel]::Optimal
            )
        }
    } finally {
        $archive.Dispose()
    }
    Move-Item -LiteralPath $temporary -Destination $zipPath -Force
} finally {
    if (Test-Path -LiteralPath $temporary -PathType Leaf) { Remove-Item -LiteralPath $temporary }
}

$archiveHash = (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
$checksums = @("$archiveHash *$name.zip", "$exeHash *$name/mediadeka.exe")
$checksumName = 'SHA256SUMS.txt'
if ($WithTorrentWorker) {
    $checksums += "$workerHash *$name/mediadeka-torrent-worker.exe"
    $checksumName = 'SHA256SUMS-windows-x64-paired-validation.txt'
}
if ($BetaInstallerCompiler) {
    $setupName = "$name-setup"
    & $BetaInstallerCompiler "/DPayloadDir=$package" "/DProductVersion=$version" "/O$output" "/F$setupName" (Join-Path $PSScriptRoot 'Windows-Beta-Setup.iss') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Beta installer compilation failed.' }
    $setup = Join-Path $output "$setupName.exe"
    $setupHash = (Get-FileHash -LiteralPath $setup).Hash.ToLowerInvariant()
    $checksums += "$setupHash *$setupName.exe"
    foreach ($source in $mediaSources) {
        $checksums += "$($source.source_sha256) *$mediaSourcesName/$($source.source_archive)"
    }
    $checksumName = 'SHA256SUMS-windows-x64-beta.txt'
}
$checksums | Set-Content -LiteralPath (Join-Path $output $checksumName) -Encoding ascii
Write-Output $zipPath
if ($BetaInstallerCompiler) { Write-Output $setup }
