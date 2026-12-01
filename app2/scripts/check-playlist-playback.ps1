[CmdletBinding()]
param(
    [string]$Mpv = (Join-Path $PSScriptRoot '../target/debug/libmpv-2.dll'),
    [string]$Output = (Join-Path $PSScriptRoot '../target/acceptance/playlist-page/audio'),
    [Parameter(Mandatory)]
    [ValidateSet('soundcloud', 'yandex-music', 'jellyfin')]
    [string]$Provider,
    [Parameter(Mandatory)]
    [string]$Playlist,
    [string]$Track,
    [Parameter(Mandatory)]
    [string]$IsolatedProfile
)

$ErrorActionPreference = 'Stop'
$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (!$cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
$mpvFile = (Resolve-Path -LiteralPath $Mpv).Path
$report = [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetFullPath($Output)).FullName
$manifest = Join-Path $PSScriptRoot '../Cargo.toml'

$records = & $cargo test --locked --lib --no-run --manifest-path $manifest --message-format=json
if ($LASTEXITCODE) { throw 'Не удалось собрать тест воспроизведения.' }
$executable = $records | ForEach-Object { ConvertFrom-Json -InputObject $_ } |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable } |
    Select-Object -Last 1 -ExpandProperty executable
if (!$executable) { throw 'Cargo не вернул путь к тестовому EXE.' }

$test = Join-Path $report 'playlist-audio-test.exe'
Copy-Item -LiteralPath $executable -Destination $test -Force
Copy-Item -LiteralPath $mpvFile -Destination (Join-Path $report 'libmpv-2.dll') -Force
$previous = @{}
$testVariables = @{
    MEDIADEKA_PROFILE_DIR = (Resolve-Path -LiteralPath $IsolatedProfile).Path
    MEDIADEKA_TEST_AUDIO_PROVIDER = $Provider
    MEDIADEKA_TEST_AUDIO_PLAYLIST = $Playlist
    MEDIADEKA_TEST_AUDIO_TRACK = $Track
}
try {
    foreach ($variable in $testVariables.Keys) {
        $previous[$variable] = [System.Environment]::GetEnvironmentVariable($variable)
        [System.Environment]::SetEnvironmentVariable($variable, $testVariables[$variable])
    }
    & $test 'playback::tests::windows::windows_provider_playlist_audio' --ignored --nocapture 2>&1 |
        Tee-Object -FilePath (Join-Path $report "wasapi-$Provider.log")
    if ($LASTEXITCODE) { throw 'Проверка libmpv и WASAPI завершилась ошибкой.' }
} finally {
    foreach ($variable in $previous.Keys) {
        [System.Environment]::SetEnvironmentVariable($variable, $previous[$variable])
    }
}
