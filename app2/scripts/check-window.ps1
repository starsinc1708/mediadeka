param(
    [string]$Executable,
    [string]$Evidence = "$PSScriptRoot/../target/acceptance/stage-1",
    [string]$ExpectedSha256 = $env:MEDIADEKA_SMOKE_SHA256,
    [string]$Features = '',
    [switch]$ReuseProfile,
    [switch]$EnterGuest,
    [string]$ExpectedElementId,
    [ValidateRange(1, 60)][int]$StartupTimeoutSeconds = 10,
    [switch]$Interactive,
    [switch]$RequireAppLocalVCRuntime
)

$ErrorActionPreference = 'Stop'
$explicitExe = $PSBoundParameters.ContainsKey('Executable')
$verify = $PSBoundParameters.ContainsKey('ExpectedSha256') -or $null -ne $env:MEDIADEKA_SMOKE_SHA256
$profile = $env:MEDIADEKA_PROFILE_DIR
if ($ReuseProfile -and !$profile) { throw 'Profile reuse requires an explicit profile directory.' }
if ($profile) {
    if ($profile -notmatch '^(?:[A-Za-z]:[\\/]|\\\\[^\\]+\\[^\\]+\\)') { throw 'Smoke profile path must be absolute.' }
    if (Test-Path -LiteralPath $profile) {
        $item = Get-Item -LiteralPath $profile -Force
        if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Smoke requires a regular profile directory.'
        }
        if (!$ReuseProfile -and (Get-ChildItem -LiteralPath $profile -Force | Select-Object -First 1)) {
            throw 'Clean smoke requires an empty profile directory.'
        }
    } elseif ($ReuseProfile) {
        throw 'Requested smoke profile does not exist.'
    }
}
if (!$explicitExe -or $verify) {
    $app = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
    Push-Location $app
    try {
        $metadata = & cargo metadata --locked --format-version 1 --no-deps
        if ($LASTEXITCODE -ne 0) { throw 'Could not resolve the Cargo target directory.' }
        $target = ($metadata -join "`n" | ConvertFrom-Json).target_directory
        if (!$target) { throw 'Cargo metadata did not contain a target directory.' }
        if (!$explicitExe) { $Executable = Join-Path $target 'debug/mediadeka.exe' }
    } finally {
        Pop-Location
    }
}
if ($verify) {
    $provenance = Join-Path $PSScriptRoot '../../scripts/Get-BinaryProvenance.ps1'
    if (!$explicitExe -and !$Features) { $Features = 'default' }
    $null = & $provenance -Binary $Executable -TargetDir $target -Features $Features -ExpectedSha256 $ExpectedSha256 -VerifyArtifact -OutputFile (Join-Path $Evidence 'window-binary.json')
}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
if (!('MediadekaWindowProbe' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class MediadekaWindowProbe
{
    private delegate bool WindowVisitor(IntPtr handle, IntPtr parameter);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(WindowVisitor visit, IntPtr parameter);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr handle, out uint processId);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowText(IntPtr handle, StringBuilder title, int capacity);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool PostMessage(IntPtr handle, uint message, IntPtr wParam, IntPtr lParam);

    public static IntPtr Find(uint processId, string title)
    {
        var found = IntPtr.Zero;
        EnumWindows((handle, parameter) => {
            uint owner;
            GetWindowThreadProcessId(handle, out owner);
            if (owner != processId) return true;
            var text = new StringBuilder(title.Length + 1);
            if (GetWindowText(handle, text, text.Capacity) != title.Length || text.ToString() != title)
                return true;
            found = handle;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr handle);

    public static bool Close(IntPtr handle)
    {
        const uint closeMessage = 0x0010;
        return PostMessage(handle, closeMessage, IntPtr.Zero, IntPtr.Zero);
    }
}
'@
}

$exe = (Resolve-Path -LiteralPath $Executable).ProviderPath
$directory = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
if (!$profile) {
    $profile = (New-Item -ItemType Directory -Path (Join-Path $directory ('profile-' + [guid]::NewGuid().ToString('N')))).FullName
}
function Start-MediadekaSmokeProcess([System.Diagnostics.ProcessStartInfo]$StartInfo) {
    [System.Diagnostics.Process]::Start($StartInfo)
}

function Wait-WindowElement($Root, [string]$Id, [Diagnostics.Process]$Application) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id
    )
    $deadline = [DateTime]::UtcNow.AddSeconds(45)
    do {
        if ($Application.HasExited) { throw "Mediadeka exited before showing '$Id' ($($Application.ExitCode))." }
        try {
            if ($Interactive) {
                $Root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            }
            $element = $Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
            if ($element -and (!$Interactive -or !$element.Current.IsOffscreen)) { return $element }
        } catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 100
    } until ([DateTime]::UtcNow -ge $deadline)
    throw "Mediadeka did not expose UI Automation element '$Id'."
}

$startInfo = [System.Diagnostics.ProcessStartInfo]::new()
$startInfo.FileName = $exe
$startInfo.WorkingDirectory = $directory
$startInfo.UseShellExecute = $false
$startInfo.CreateNoWindow = $true
$startInfo.WindowStyle = if ($Interactive) {
    [Diagnostics.ProcessWindowStyle]::Normal
} else {
    [Diagnostics.ProcessWindowStyle]::Hidden
}
$startInfo.RedirectStandardError = $true
$startInfo.EnvironmentVariables['MEDIADEKA_PROFILE_DIR'] = $profile
$application = Start-MediadekaSmokeProcess $startInfo
$stderr = $application.StandardError.ReadToEndAsync()
try {
    $deadline = [DateTime]::UtcNow.AddSeconds($StartupTimeoutSeconds)
    do {
        Start-Sleep -Milliseconds 100
        if ($application.HasExited) { throw "Mediadeka exited during startup ($($application.ExitCode))." }
        $window = [MediadekaWindowProbe]::Find($application.Id, 'Mediadeka')
        $exists = $window -ne [IntPtr]::Zero
        $visible = $exists -and [MediadekaWindowProbe]::IsWindowVisible($window)
    } until (($exists -and (!$Interactive -or $visible)) -or [DateTime]::UtcNow -ge $deadline)
    if (!$exists) { throw 'The Mediadeka Win32 window did not open.' }
    if ($Interactive -and !$visible) { throw 'The Mediadeka window was not visible.' }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $title = $root.Current.Name
    $role = $root.Current.ControlType.ProgrammaticName
    if ($title -ne 'Mediadeka' -or $role -ne 'ControlType.Window') {
        throw "Unexpected window semantics: $title ($role)."
    }

    if ($EnterGuest) {
        $guest = Wait-WindowElement $root 'guest' $application
        $action = $guest.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
        $action.Invoke()
        if (!$ExpectedElementId) { $ExpectedElementId = 'home-space-header' }
    }
    if ($ExpectedElementId) {
        $null = Wait-WindowElement $root $ExpectedElementId $application
    }

    if ($RequireAppLocalVCRuntime) {
        $runtimeModules = [ordered]@{}
        foreach ($name in @('vcruntime140.dll', 'vcruntime140_1.dll')) {
            $expected = Join-Path (Split-Path -LiteralPath $exe) $name
            $paths = @($application.Modules | Where-Object ModuleName -eq $name | ForEach-Object FileName)
            if ($paths.Count -ne 1 -or $paths[0] -ne $expected) {
                throw "Expected $name next to the executable at '$expected'. Loaded: $($paths -join ', ')."
            }
            $runtimeModules[$name] = $paths[0]
        }
    }

    if (![MediadekaWindowProbe]::Close($window) -or !$application.WaitForExit(5000)) {
        throw 'The application did not exit after the Windows close message.'
    }
    if ($application.ExitCode -ne 0) { throw "Unexpected exit code $($application.ExitCode)." }

    $report = [ordered]@{
        title = $title; role = $role; closedByWindows = $true; exitCode = $application.ExitCode; profile = $profile
        enteredGuest = [bool]$EnterGuest; observedElement = $ExpectedElementId; reusedProfile = [bool]$ReuseProfile
    }
    if ($Interactive) { $report['windowVisible'] = $visible }
    if ($RequireAppLocalVCRuntime) { $report['appLocalVCRuntime'] = $runtimeModules }
    $json = $report | ConvertTo-Json
    Set-Content -LiteralPath (Join-Path $directory 'window-uia.json') -Encoding utf8 -Value $json
    $json
} finally {
    if (!$application.HasExited) { Stop-Process -Id $application.Id -ErrorAction SilentlyContinue }
    if ($application.WaitForExit(5000)) {
        Set-Content -LiteralPath (Join-Path $directory 'application-stderr.log') -Encoding utf8 -Value $stderr.GetAwaiter().GetResult()
    }
}
