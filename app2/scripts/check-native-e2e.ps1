param(
    [ValidateNotNullOrEmpty()]
    [ValidateSet('Navigation', 'Playback', 'Video', 'TorrServerVideo', 'Prefetch', 'AudioPrefetch', 'Lifecycle', 'Executors')]
    [string[]]$Scenario = @('Navigation', 'Playback', 'Prefetch', 'Lifecycle'),
    [string]$Mpv,
    [string]$Output
)

$ErrorActionPreference = 'Stop'
$app = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (!$Output) {
    $Output = Join-Path $app ('target/acceptance/native-e2e/' + [guid]::NewGuid().ToString('N'))
}
$evidence = [IO.Directory]::CreateDirectory([IO.Path]::GetFullPath($Output)).FullName
$manifest = Join-Path $app 'Cargo.toml'
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $app 'target' }
if (!$Mpv) {
    $Mpv = Join-Path $target 'debug/libmpv-2.dll'
}

$cases = @()
if ($Scenario -contains 'Navigation') {
    $cases += @{
        Name = 'navigation'
        Test = 'ui::workspace::content_timing::tests::native_route_timing_waits_for_visible_catalog_data'
        Environment = @{ MEDIADEKA_CONTENT_TIMING_EVIDENCE = (Join-Path $evidence 'navigation') }
    }
    $cases += @{
        Name = 'large-objects'
        Test = 'ui::music::detail::related_acceptance::large_objects::large_object_scrolls_into_virtual_rows'
        Environment = @{ MEDIADEKA_NATIVE_RELATED_EVIDENCE = $evidence }
    }
    $cases += @{
        Name = 'history-tab'
        Test = 'ui::history::focus_tests::native_history_tab_crosses_both_viewport_edges'
        Environment = @{}
    }
}
if ($Scenario -contains 'Playback') {
    $cases += @{
        Name = 'audio'
        Audio = $true
        Test = 'playback::tests::windows::windows_playlist_audio_and_queue'
        Environment = @{ MEDIADEKA_AUDIO_FIXTURE = (Join-Path $evidence 'tone.wav') }
    }
    $cases += @{
        Name = 'queue-resume'
        Audio = $true
        Test = 'ui::workspace::startup::tests::queue_resume::native_restores_queue_without_playing_until_requested'
        Environment = @{
            MEDIADEKA_QUEUE_RESUME_AUDIO = (Join-Path $evidence 'tone.wav')
            MEDIADEKA_QUEUE_RESUME_EVIDENCE = (Join-Path $evidence 'queue-resume')
        }
    }
}
if ($Scenario -contains 'Video') {
    $null = Get-Command ffmpeg -ErrorAction Stop
    $cases += @{
        Name = 'local-video'
        Audio = $true
        Test = 'ui::video::tests::native_local_video_restores_after_close'
        Environment = @{ MEDIADEKA_LOCAL_VIDEO_EVIDENCE = (Join-Path $evidence 'local-video') }
    }
    $cases += @{
        Name = 'local-video-app-quit'
        Audio = $true
        Test = 'ui::video::tests::native_local_video_restores_after_app_quit'
        Environment = @{}
    }
    $cases += @{
        Name = 'local-video-sparse-seek'
        Audio = $true
        Test = 'playback::video::tests::sparse_video_keeps_old_checkpoint_until_mpv_confirms_seek'
        Environment = @{}
    }
}
if ($Scenario -contains 'TorrServerVideo') {
    $null = Get-Command ffmpeg -ErrorAction Stop
    $cases += @{
        Name = 'torrserver-video'
        Audio = $true
        Test = 'ui::video::tests::torrserver::native_torrserver_stream_restores_and_stops_offline'
        Environment = @{ MEDIADEKA_TORRSERVER_VIDEO_EVIDENCE = (Join-Path $evidence 'torrserver-video') }
    }
}
if ($Scenario -contains 'Prefetch') {
    $cases += @{
        Name = 'playlist-prefetch'
        Test = 'ui::music::prefetch::viewport::native_playlist::native_playlist_prefetch_uses_the_rendered_rows'
        Environment = @{ MEDIADEKA_PLAYLIST_VIEWPORT_EVIDENCE = (Join-Path $evidence 'playlist-prefetch') }
    }
}
if ($Scenario -contains 'AudioPrefetch') {
    $cases += @{
        Name = 'audio-prefetch'
        Audio = $true
        Test = 'playback::worker::driver::resolve::prefetch::tests::native::windows_audio_prefetch_follows_queue_edits_and_reuses_the_ready_stream'
        Environment = @{
            MEDIADEKA_AUDIO_FIXTURE = (Join-Path $evidence 'tone.wav')
            MEDIADEKA_PREFETCH_STREAM_FIXTURE = (Join-Path $evidence 'stream.flac')
            MEDIADEKA_AUDIO_PREFETCH_EVIDENCE = (Join-Path $evidence 'audio-prefetch')
        }
    }
}
if ($Scenario -contains 'Lifecycle') {
    $cases += @{
        Name = 'shutdown-auth'
        Test = 'ui::workspace::startup::tests::native_shutdown_closes_when_remote_login_is_still_pending'
        Environment = @{}
    }
    $cases += @{
        Name = 'shutdown-write'
        Test = 'ui::workspace::startup::tests::native_shutdown_defers_when_a_local_write_outlasts_the_grace'
        Environment = @{}
    }
}

if ($Scenario -contains 'Executors') {
    $cases += @{
        Name = 'connection-routes'
        Test = 'ui::login::tests::native_transitions::startup_refresh_and_reconnect_use_the_native_routes'
        Environment = @{}
    }
    $cases += @{
        Name = 'lyrics-executors'
        Test = 'ui::lyrics::acceptance::contention::native_lyrics_publish_after_writer_contention_without_occupying_network'
        Environment = @{}
    }
}

function New-Tone([string]$Path) {
    $rate = 44100
    $size = $rate * 32 * 2
    $encoding = [Text.Encoding]::ASCII
    $tone = [byte[]]::new($size)
    for ($i = 0; $i -lt 441; $i++) {
        $sample = [int16](8191 * [Math]::Sin(2 * [Math]::PI * 440 * $i / $rate))
        [BitConverter]::GetBytes($sample).CopyTo($tone, 2 * $i)
    }
    for ($start = 882; $start -lt $size; $start += 882) {
        [Array]::Copy($tone, 0, $tone, $start, 882)
    }
    $writer = [IO.BinaryWriter]::new([IO.File]::Create($Path))
    try {
        $writer.Write($encoding.GetBytes('RIFF'))
        $writer.Write([int]($size + 36))
        $writer.Write($encoding.GetBytes('WAVEfmt '))
        $writer.Write([int]16)
        $writer.Write([int16]1)
        $writer.Write([int16]1)
        $writer.Write([int]$rate)
        $writer.Write([int]($rate * 2))
        $writer.Write([int16]2)
        $writer.Write([int16]16)
        $writer.Write($encoding.GetBytes('data'))
        $writer.Write([int]$size)
        $writer.Write($tone)
    } finally {
        $writer.Dispose()
    }
}

$cargo = Get-Command cargo -ErrorAction Stop
$records = & $cargo.Source test --locked --features capture --lib --no-run --manifest-path $manifest --message-format=json
$buildCode = $LASTEXITCODE
$records = $records | ForEach-Object { ConvertFrom-Json -InputObject $_ }
if ($buildCode) {
    $records | Where-Object { $_.reason -eq 'compiler-message' } |
        ForEach-Object { Write-Host $_.message.rendered }
    throw 'Could not build the native acceptance executable.'
}
$artifact = $records |
    Where-Object { $_.executable -and $_.target.name -eq 'mediadeka' -and $_.profile.test } |
    Select-Object -Last 1
if (!$artifact) { throw 'Cargo did not return the native acceptance executable.' }

$exe = Join-Path $evidence 'native-e2e.exe'
Copy-Item -LiteralPath $artifact.executable -Destination $exe
$haveMpv = Test-Path -LiteralPath $Mpv -PathType Leaf
if ($cases.Where({ $_.Audio }).Count) {
    if ($haveMpv) {
        Copy-Item -LiteralPath $Mpv -Destination (Join-Path $evidence 'libmpv-2.dll')
        New-Tone (Join-Path $evidence 'tone.wav')
    } else {
        Write-Warning "Playback requires libmpv-2.dll at '$Mpv'. Pass -Mpv to select the bundled DLL."
    }
}
if ($haveMpv -and $Scenario -contains 'AudioPrefetch') {
    $ffmpeg = Get-Command ffmpeg -ErrorAction Stop
    & $ffmpeg.Source -hide_banner -loglevel error -y -i (Join-Path $evidence 'tone.wav') -c:a flac (Join-Path $evidence 'stream.flac')
    if ($LASTEXITCODE) { throw 'Could not generate the synthetic FLAC stream.' }
}

$failures = @()
foreach ($case in $cases) {
    if ($case.Audio -and !$haveMpv) {
        $failures += "$($case.Name) (missing libmpv)"
        continue
    }
    $discovered = & $exe --list --exact --ignored $case.Test
    if ($LASTEXITCODE -or $discovered -notcontains "$($case.Test): test") {
        $failures += "$($case.Name) (scenario missing from test binary)"
        continue
    }
    $previous = @{}
    $case.Environment['MEDIADEKA_PROFILE_DIR'] = Join-Path $evidence "$($case.Name)-profile"
    $case.Environment['MEDIADEKA_NATIVE_E2E'] = '1'
    $case.Environment['MEDIADEKA_STRICT_EXECUTORS'] = '1'
    foreach ($name in $case.Environment.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $case.Environment[$name], 'Process')
    }
    $stdout = Join-Path $evidence "$($case.Name).log"
    $stderr = Join-Path $evidence "$($case.Name).stderr.log"
    try {
        Write-Host "native-e2e $($case.Name)"
        $launch = @{
            FilePath = $exe
            ArgumentList = @('--exact', '--ignored', '--nocapture', $case.Test)
            RedirectStandardOutput = $stdout
            RedirectStandardError = $stderr
            WindowStyle = 'Hidden'
            PassThru = $true
        }
        $process = Start-Process @launch
        try {
            if (!$process.WaitForExit(90000)) {
                if ($PSVersionTable.PSVersion.Major -ge 7) { $process.Kill($true) } else { $process.Kill() }
                $failures += "$($case.Name) (timeout)"
            } elseif ($process.ExitCode -ne 0) {
                $failures += "$($case.Name) (exit $($process.ExitCode))"
            }
        } finally {
            $process.Dispose()
        }
        Get-Content -LiteralPath $stdout, $stderr
    } finally {
        foreach ($name in $previous.Keys) {
            [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
        }
    }
}
Write-Host "Native E2E evidence $evidence"
if ($failures.Count) { throw ("Native E2E failures " + ($failures -join ', ')) }
