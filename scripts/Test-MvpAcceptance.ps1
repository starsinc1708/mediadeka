[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $TestExe,
    [ValidateSet('clean', 'upgrade')]
    [string[]] $Profiles = @('clean', 'upgrade')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$binary = Get-Item -LiteralPath $TestExe
$mpv = Get-Item -LiteralPath (Join-Path $binary.DirectoryName 'libmpv-2.dll')
$run = Join-Path $binary.DirectoryName ("q1-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $run | Out-Null
Write-Output "Q1 artifacts $run"
Get-FileHash -LiteralPath $binary.FullName, $mpv.FullName | Format-List Path, Hash
foreach ($mode in $Profiles) {
    $directory = New-Item -ItemType Directory -Path (Join-Path $run $mode)
    $socket = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $socket.Start()
    try {
        $base = "http://$($socket.LocalEndpoint)"
    } finally {
        $socket.Stop()
    }
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $binary.FullName
    $start.Arguments = 'ui::acceptance::search_to_playback --ignored --exact --nocapture --test-threads=1'
    $start.WorkingDirectory = $directory.FullName
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($key in @($start.EnvironmentVariables.Keys)) {
        if ($key -like 'MEDIADEKA_*') {
            $start.EnvironmentVariables.Remove($key)
        }
    }
    $start.EnvironmentVariables['MEDIADEKA_PROFILE_DIR'] = Join-Path $directory.FullName 'profile'
    $start.EnvironmentVariables['MEDIADEKA_NATIVE_E2E'] = '1'
    $start.EnvironmentVariables['MEDIADEKA_LOCALIZATION_CAPTURE'] = '1'
    $start.EnvironmentVariables['MEDIADEKA_Q1_URL'] = $base
    $start.EnvironmentVariables['MEDIADEKA_Q1_PROFILE'] = $mode
    $start.EnvironmentVariables['TEMP'] = $directory.FullName
    $start.EnvironmentVariables['TMP'] = $directory.FullName
    $start.EnvironmentVariables['NO_PROXY'] = '127.0.0.1,localhost'
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $finished = $process.WaitForExit(150000)
        if (!$finished) {
            $process.Kill()
            $process.WaitForExit()
        }
        $log = $stdout.Result + $stderr.Result
        Set-Content -LiteralPath (Join-Path $directory.FullName 'result.log') -Value $log -Encoding utf8
        Write-Output $log
        if (!$finished -or $process.ExitCode -ne 0 -or $log -notmatch 'test result: ok\. 1 passed' -or
            !$log.Contains("Q1 completed $mode")) {
            throw "Q1 failed for $mode, exit $($process.ExitCode), timeout $(!$finished)"
        }
    } finally {
        $process.Dispose()
    }
}
