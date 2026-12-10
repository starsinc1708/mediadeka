#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$DependencyToolchain
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Build the worker candidate on Windows x64.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Use a new candidate output directory.' }
$toolchain = (Resolve-Path -LiteralPath $DependencyToolchain).Path
if (!(Test-Path -LiteralPath $toolchain -PathType Leaf)) { throw 'Supply a pinned static dependency toolchain.' }
$manifest = Join-Path $root 'native/torrent-worker/vcpkg.json'
$baseline = (Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json).'builtin-baseline'
$toolchainRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $toolchain))
$expectedToolchain = Join-Path $toolchainRoot 'scripts/buildsystems/vcpkg.cmake'
if ($toolchain -ne $expectedToolchain) { throw 'Supply the checked-out upstream vcpkg.cmake.' }
$actualBaseline = & git -C $toolchainRoot rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0 -or $actualBaseline -ne $baseline) {
    throw "Check out the pinned Microsoft vcpkg revision $baseline."
}
$modifiedToolchain = & git -C $toolchainRoot status --porcelain --untracked-files=no
if ($LASTEXITCODE -ne 0 -or @($modifiedToolchain).Count -gt 0) {
    throw 'The vcpkg source checkout must be clean.'
}
if ($env:VSCMD_ARG_TGT_ARCH -ne 'x64') {
    throw 'Start the x64 Visual Studio developer shell before building the worker.'
}

function Resolve-Application([string]$Name, [string]$Preferred) {
    if ($Preferred -and (Test-Path -LiteralPath $Preferred -PathType Leaf)) {
        return (Get-Item -LiteralPath $Preferred).FullName
    }
    $application = Get-Command -Name $Name -CommandType Application -All -ErrorAction Stop | Select-Object -First 1
    return (Get-Item -LiteralPath $application.Source -ErrorAction Stop).FullName
}

$vcBin = Join-Path $env:VCToolsInstallDir 'bin/Hostx64/x64'
$vsCmake = Join-Path $env:VSINSTALLDIR 'Common7/IDE/CommonExtensions/Microsoft/CMake'
$dumpbin = Resolve-Application 'dumpbin.exe' (Join-Path $vcBin 'dumpbin.exe')
$compiler = Resolve-Application 'cl.exe' (Join-Path $vcBin 'cl.exe')
$ninja = Resolve-Application 'ninja.exe' (Join-Path $vsCmake 'Ninja/ninja.exe')
$cmake = Resolve-Application 'cmake.exe' (Join-Path $vsCmake 'CMake/bin/cmake.exe')
Write-Host "Worker toolchain: CMake=$cmake; Ninja=$ninja; CXX=$compiler; PE inspection=$dumpbin"
& $ninja --version | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'Selected Ninja did not start.' }

& $cmake -S (Join-Path $root 'native/torrent-worker') -B (Join-Path $output 'build') -G 'Ninja' '-DCMAKE_BUILD_TYPE=Release' "-DCMAKE_MAKE_PROGRAM=$ninja" "-DCMAKE_CXX_COMPILER=$compiler" "-DCMAKE_TOOLCHAIN_FILE=$toolchain" '-DVCPKG_TARGET_TRIPLET=x64-windows-static' '-DVCPKG_MANIFEST_MODE=ON' '-DMEDIADEKA_TORRENT_STATIC_WINDOWS_CANDIDATE=ON' | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'Native x64 worker configuration failed.' }
& $cmake --build (Join-Path $output 'build') --config Release --parallel | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'Native x64 worker compilation failed.' }
& $cmake --install (Join-Path $output 'build') --config Release --prefix (Join-Path $output 'candidate') | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'Native x64 worker staging failed.' }

$worker = Join-Path $output 'candidate/bin/mediadeka-torrent-worker.exe'
$headers = & $dumpbin /nologo /headers $worker
if ($LASTEXITCODE -ne 0 -or !($headers -match '(?i)^\s*8664 machine \(x64\)\s*$')) {
    throw 'The worker candidate is not a Windows x64 PE.'
}
$imports = & $dumpbin /nologo /imports $worker
if ($LASTEXITCODE -ne 0 -or ($imports -match '(?i)delay load imports')) {
    throw 'The worker candidate import table could not be verified or contains delay-load libraries.'
}
$approved = @(
    'KERNEL32.dll', 'ADVAPI32.dll', 'BCRYPT.dll', 'CRYPT32.dll', 'IPHLPAPI.dll',
    'MSWSOCK.dll', 'NORMALIZ.dll', 'NTDLL.dll', 'OLE32.dll', 'SHELL32.dll', 'USER32.dll', 'WS2_32.dll'
)
$actual = @($imports | ForEach-Object {
    if ($_ -match '(?i)^\s*([A-Za-z0-9._-]+\.dll)\s*$') { $Matches[1] }
} | Sort-Object -Unique)
if ($actual.Count -eq 0 -or 'KERNEL32.dll' -notin $actual -or @($actual | Where-Object { $_ -notin $approved }).Count) {
    throw "Worker candidate imports a DLL outside the OS allowlist: $($actual -join ', ')."
}

$notice = New-Item -ItemType Directory -Path (Join-Path $output 'candidate/licenses')
$dependencyShare = Join-Path $output 'build/vcpkg_installed/x64-windows-static/share'
foreach ($port in Get-ChildItem -LiteralPath $dependencyShare -Directory) {
    $license = Join-Path $port.FullName 'copyright'
    if (Test-Path -LiteralPath $license -PathType Leaf) {
        Copy-Item -LiteralPath $license -Destination (Join-Path $notice.FullName ("torrent-worker-" + $port.Name + ".txt"))
    }
}
foreach ($license in @('libtorrent', 'openssl')) {
    if (!(Test-Path -LiteralPath (Join-Path $notice.FullName "torrent-worker-$license.txt") -PathType Leaf)) {
        throw "The worker candidate is missing the $license notice."
    }
}
$revision = & git -C $root rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0) { throw 'Could not identify source revision.' }
$changes = & git -C $root status --porcelain --untracked-files=normal
if ($LASTEXITCODE -ne 0) { throw 'Could not inspect the source tree.' }
[ordered]@{
    status = 'candidate-only-not-in-windows-release'
    git_commit = $revision
    working_tree_dirty = @($changes).Count -gt 0
    target = 'x86_64-pc-windows-msvc'
    libtorrent = '2.0.11'
    vcpkg_baseline = $baseline
    vcpkg_manifest_sha256 = (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash.ToLowerInvariant()
    worker_sha256 = (Get-FileHash -LiteralPath $worker -Algorithm SHA256).Hash.ToLowerInvariant()
    toolchain_sha256 = (Get-FileHash -LiteralPath $toolchain -Algorithm SHA256).Hash.ToLowerInvariant()
    imported_system_dlls = $actual
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'candidate/build-info.json') -Encoding utf8
Write-Output $worker
