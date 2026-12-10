param(
    [Parameter(Mandatory)][ValidateSet('Up', 'Verify', 'Recover', 'Down', 'Purge')][string]$Action,
    [Parameter(Mandatory)][string]$FixtureRoot
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($FixtureRoot)
$repo = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
$relative = [IO.Path]::GetRelativePath($repo, $root)
if ($relative -eq '.' -or ($relative -ne '..' -and !$relative.StartsWith('..' + [IO.Path]::DirectorySeparatorChar) -and ![IO.Path]::IsPathRooted($relative))) {
    throw 'Put the fixture directory outside the repository.'
}

$statePath = Join-Path $root 'acceptance-state.json'
$media = Join-Path $root 'media'
$jellyfin = 'http://127.0.0.1:18096'
$navidrome = 'http://127.0.0.1:14533'
$torrserver = 'http://127.0.0.1:18090'
$jellyfinClient = 'MediaBrowser Client="Mediadeka Acceptance", Device="Windows", DeviceId="mediadeka-acceptance", Version="1.0"'

$context = & docker context show
$engine = & docker context inspect $context --format '{{.Endpoints.docker.Host}}'
if ($LASTEXITCODE -ne 0 -or $engine -notmatch '^(npipe|unix)://') {
    throw 'Select a local Docker Engine context for the fixture.'
}
$engineType = & docker info --format '{{.OSType}}'
if ($LASTEXITCODE -ne 0 -or $engineType -ne 'linux') { throw 'A running Linux Docker Engine is required.' }

function Invoke-Compose([string[]]$Arguments) {
    & docker compose --project-name $project --file "$PSScriptRoot/compose.yaml" @Arguments
    if ($LASTEXITCODE -ne 0) { throw "Compose $($Arguments[0]) failed." }
}

function Assert-PortsAvailable {
    foreach ($port in 18096, 14533, 18090) {
        $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port)
        try {
            $listener.ExclusiveAddressUse = $true
            $listener.Start()
        } catch {
            throw "Fixture loopback port $port is already in use or unavailable."
        } finally {
            $listener.Stop()
        }
    }
}

function Invoke-Json($Uri, $Method = 'Get', $Body = $null, $Headers = @{}) {
    $request = @{ Uri = $Uri; Method = $Method; Headers = $Headers; TimeoutSec = 10; NoProxy = $true }
    if ($null -ne $Body) {
        $request.Body = ConvertTo-Json -InputObject $Body -Depth 8 -Compress
        $request.ContentType = 'application/json'
    }
    Invoke-RestMethod @request
}

function Wait-Fixture([scriptblock]$Probe, [string]$Failure, [int]$Seconds = 90) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    do {
        $result = & $Probe
        if ($result) { return $result }
        Start-Sleep -Milliseconds 500
    } until ([DateTime]::UtcNow -ge $deadline)
    throw $Failure
}

function Connect-Jellyfin($User, $Password) {
    $result = Invoke-Json "$jellyfin/Users/AuthenticateByName" Post @{
        Username = $User
        Pw = $Password
    } @{ Authorization = $jellyfinClient }
    if (!$result.AccessToken -or !$result.User.Id) { throw 'Fixture Jellyfin sign-in failed.' }
    $result
}

function Get-JellyfinHeaders($Session) {
    @{ Authorization = ('{0}, Token="{1}"' -f $jellyfinClient, $Session.AccessToken) }
}

function Initialize-Jellyfin {
    $public = Invoke-Json "$jellyfin/System/Info/Public"
    $unauthenticated = @{ Authorization = $jellyfinClient }
    if (!$public.StartupWizardCompleted) {
        $null = Invoke-Json "$jellyfin/Startup/User" Get $null $unauthenticated
        $null = Invoke-Json "$jellyfin/Startup/User" Post @{
            Name = $state.Admin
            Password = $state.JellyfinAdminPassword
        } $unauthenticated
        $null = Invoke-Json "$jellyfin/Startup/RemoteAccess" Post @{
            EnableRemoteAccess = $true
            EnableAutomaticPortMapping = $false
        } $unauthenticated
        $null = Invoke-Json "$jellyfin/Startup/Complete" Post $null $unauthenticated
    }

    $admin = Connect-Jellyfin $state.Admin $state.JellyfinAdminPassword
    $headers = Get-JellyfinHeaders $admin
    $configuration = Invoke-Json "$jellyfin/System/Configuration" Get $null $headers
    if ($configuration.MinResumeDurationSeconds -ne 1) {
        $configuration.MinResumeDurationSeconds = 1
        $null = Invoke-Json "$jellyfin/System/Configuration" Post $configuration $headers
    }
    $users = @(Invoke-Json "$jellyfin/Users" Get $null $headers)
    if ($users.Name -notcontains $state.Listener) {
        $null = Invoke-Json "$jellyfin/Users/New" Post @{
            Name = $state.Listener
            Password = $state.JellyfinPassword
        } $headers
    }

    $libraries = @(Invoke-Json "$jellyfin/Library/VirtualFolders" Get $null $headers)
    foreach ($library in @(
        @{ Name = 'Mediadeka Music'; Type = 'music'; Path = '/fixture/music' },
        @{ Name = 'Mediadeka Films'; Type = 'movies'; Path = '/fixture/films' },
        @{ Name = 'Mediadeka Series'; Type = 'tvshows'; Path = '/fixture/series' }
    )) {
        if ($libraries.Name -notcontains $library.Name) {
            $name = [Uri]::EscapeDataString($library.Name)
            $path = [Uri]::EscapeDataString($library.Path)
            $null = Invoke-Json "$jellyfin/Library/VirtualFolders?name=$name&collectionType=$($library.Type)&paths=$path&refreshLibrary=false" Post $null $headers
        }
    }
    $null = Invoke-Json "$jellyfin/Library/Refresh" Post $null $headers
}

function Invoke-Subsonic([string]$Endpoint, [hashtable]$Arguments = @{}) {
    $salt = [Security.Cryptography.RandomNumberGenerator]::GetHexString(16)
    $md5 = [Security.Cryptography.MD5]::Create()
    try {
        $digest = $md5.ComputeHash([Text.Encoding]::UTF8.GetBytes($state.NavidromePassword + $salt))
    } finally {
        $md5.Dispose()
    }
    $form = @{
        u = $state.Listener; s = $salt
        t = [Convert]::ToHexString($digest).ToLowerInvariant()
        v = '1.16.1'; c = 'MediadekaAcceptance'; f = 'json'
    }
    foreach ($key in $Arguments.Keys) { $form[$key] = $Arguments[$key] }

    $pairs = foreach ($key in $form.Keys) {
        foreach ($value in @($form[$key])) {
            '{0}={1}' -f [Uri]::EscapeDataString($key), [Uri]::EscapeDataString([string]$value)
        }
    }
    $request = @{
        Uri = "$navidrome/rest/$Endpoint.view"; Method = 'Post'; Body = ($pairs -join '&')
        ContentType = 'application/x-www-form-urlencoded'; TimeoutSec = 10; NoProxy = $true
    }
    if ($Endpoint -eq 'stream') { return (Invoke-WebRequest @request) }
    $response = (Invoke-RestMethod @request).'subsonic-response'
    if ($response.status -ne 'ok') { throw "OpenSubsonic $Endpoint returned API error $($response.error.code)." }
    $response
}

function Initialize-Navidrome {
    $credentials = @{ username = $state.Admin; password = $state.NavidromeAdminPassword }
    try {
        $admin = Invoke-Json "$navidrome/auth/login" Post $credentials
    } catch {
        if ([int]$_.Exception.Response.StatusCode -ne 401) { throw }
        $admin = Invoke-Json "$navidrome/auth/createAdmin" Post $credentials
    }
    $headers = @{ 'X-ND-Authorization' = "Bearer $($admin.token)" }
    $users = @(Invoke-Json "$navidrome/api/user" Get $null $headers)
    if ($users.userName -notcontains $state.Listener) {
        $null = Invoke-Json "$navidrome/api/user" Post @{
            userName = $state.Listener
            password = $state.NavidromePassword
            isAdmin = $false
        } $headers
    }

    $tracks = Wait-Fixture {
        $results = (Invoke-Subsonic 'search3' @{ query = 'Mediadeka Jellyfin' }).searchResult3.song
        if ($results.Count -eq 2) { $results | Sort-Object track }
    } 'Navidrome did not index the two fixture tracks.'

    $existing = (Invoke-Subsonic 'getPlaylists').playlists.playlist
    if ($existing.name -notcontains 'Mediadeka Acceptance Playlist') {
        $null = Invoke-Subsonic 'createPlaylist' @{
            name = 'Mediadeka Acceptance Playlist'
            songId = @($tracks.id)
        }
    }
}

function Initialize-TorrServer {
    $settings = Invoke-Json "$torrserver/settings" Post @{ action = 'get' }
    $fixtureSettings = @{
        DisableDHT = $true; DisablePEX = $true; DisableUPNP = $true
        EnableLPD = $false; EnableBonjour = $false; RetrackersMode = 0; PeersListenPort = 6881
    }
    $changes = @($fixtureSettings.Keys | Where-Object { $settings.$_ -ne $fixtureSettings[$_] })
    if ($changes.Count -gt 0) {
        foreach ($key in $changes) { $settings.$key = $fixtureSettings[$key] }
        $null = Invoke-Json "$torrserver/settings" Post @{ action = 'set'; sets = $settings }
    }
}

function Get-TorrentFixture {
    Invoke-Json "$torrserver/torrents" Post @{
        action = 'add'; link = 'http://gateway/fixture.torrent'; save_to_db = $true
    }
}

function Get-TorrentStream($Torrent) {
    $video = $Torrent.file_stats | Where-Object path -eq 'media/acceptance.mkv'
    if (!$video.id -or $Torrent.file_stats.Count -ne 2) { throw 'TorrServer did not list both fixture files.' }
    "$torrserver/stream?link=$($Torrent.hash)&index=$($video.id)&play"
}

function Assert-Range($Response, [string]$File, [int]$Start, [int]$Length, [string]$Provider) {
    $source = [IO.File]::ReadAllBytes($File)
    $last = $Start + $Length - 1
    $expected = "bytes $Start-$last/$($source.Length)"
    if ($Response.StatusCode -ne 206 -or $Response.Headers['Content-Range'][0] -ne $expected) {
        throw "$Provider did not return expected range $expected."
    }
    if ([Convert]::ToHexString($Response.RawContentStream.ToArray()) -ne [Convert]::ToHexString([byte[]]$source[$Start..$last])) {
        throw "$Provider range bytes differ from the original."
    }
}

function Assert-Decodes([string]$Uri, [string]$Provider) {
    $ffmpeg = (Get-Command ffmpeg -CommandType Application).Source
    & $ffmpeg -nostdin -hide_banner -loglevel error -xerror -abort_on empty_output -rw_timeout 12000000 -ss 12 -i $Uri -frames:v 8 -an -f null -
    if ($LASTEXITCODE -ne 0) { throw "$Provider could not decode frames after seek." }
}

function Test-Jellyfin {
    $session = Connect-Jellyfin $state.Listener $state.JellyfinPassword
    $headers = Get-JellyfinHeaders $session
    $identity = Invoke-Json "$jellyfin/Users/Me" Get $null $headers
    if ($identity.Id -ne $session.User.Id -or $identity.Policy.IsAdministrator) {
        throw 'Jellyfin token restore did not return the ordinary test user.'
    }
    $publicHeaders = @{ Authorization = $jellyfinClient }
    $challenge = Invoke-Json "$jellyfin/QuickConnect/Initiate" Post $null $publicHeaders
    $null = Invoke-Json "$jellyfin/QuickConnect/Authorize?code=$($challenge.Code)" Post $null $headers
    $quick = Invoke-Json "$jellyfin/Users/AuthenticateWithQuickConnect" Post @{ Secret = $challenge.Secret } $publicHeaders
    $headers = Get-JellyfinHeaders $quick
    $quickUser = Invoke-Json "$jellyfin/Users/Me" Get $null $headers
    if ($quickUser.Id -ne $identity.Id) { throw 'Jellyfin Quick Connect did not select the same user.' }
    $items = "$jellyfin/Items?UserId=$($identity.Id)&Recursive=true"
    $catalog = Wait-Fixture {
        $result = Invoke-Json "$items&IncludeItemTypes=Audio,Movie,Series,Season,Episode" Get $null $headers
        $episodeCount = @($result.Items | Where-Object Type -eq 'Episode').Count
        if ($episodeCount -eq 4) { $result.Items }
    } 'Jellyfin did not index the fixture series and all four episodes.'

    $movie = $catalog | Where-Object { $_.Type -eq 'Movie' -and $_.Name -eq 'Mediadeka Fixture' }
    $series = $catalog | Where-Object Type -eq 'Series'
    $tracks = @($catalog | Where-Object Type -eq 'Audio')
    $seasons = @($catalog | Where-Object Type -eq 'Season')
    if (!$movie.Id -or !$series.Id -or $tracks.Count -ne 2 -or $seasons.Count -ne 2) { throw 'Jellyfin music, movie or series is missing.' }

    $page = Invoke-Json "$items&IncludeItemTypes=Episode&Limit=1&StartIndex=1&SortBy=SortName" Get $null $headers
    $search = Invoke-Json "$items&IncludeItemTypes=Movie&SearchTerm=Mediadeka%20Fixture" Get $null $headers
    if ($page.TotalRecordCount -ne 4 -or $page.Items.Count -ne 1 -or $search.Items.Id -notcontains $movie.Id) {
        throw 'Jellyfin pagination or search returned unexpected items.'
    }

    $poster = Invoke-WebRequest "$jellyfin/Items/$($movie.Id)/Images/Primary" -NoProxy -Headers $headers -TimeoutSec 10
    if ($poster.Headers['Content-Type'][0] -notlike 'image/*') { throw 'Jellyfin movie poster is missing.' }
    $rangeHeaders = $headers.Clone()
    $rangeHeaders.Range = 'bytes=2048-2175'
    $stream = "$jellyfin/Videos/$($movie.Id)/stream?static=true"
    $response = Invoke-WebRequest $stream -NoProxy -Headers $rangeHeaders -TimeoutSec 15
    Assert-Range $response "$media/seed/media/acceptance.mkv" 2048 128 'Jellyfin'
    $info = Invoke-Json "$jellyfin/Items/$($movie.Id)/PlaybackInfo?UserId=$($identity.Id)" Get $null $headers
    $streams = @($info.MediaSources[0].MediaStreams)
    if (@($streams | Where-Object Type -eq 'Audio').Count -ne 2 -or
        @($streams | Where-Object Type -eq 'Subtitle').Count -ne 1) {
        throw 'Jellyfin did not describe both audio tracks and the subtitle track.'
    }
    $position = 120000000
    $playing = @{
        ItemId = $movie.Id; PositionTicks = $position; CanSeek = $true
        PlayMethod = 'DirectStream'; PlaySessionId = [Guid]::NewGuid().ToString('N')
    }
    foreach ($event in 'Playing', 'Playing/Progress', 'Playing/Stopped') {
        $null = Invoke-Json "$jellyfin/Sessions/$event" Post $playing $headers
    }
    $details = Invoke-Json "$jellyfin/Items/$($movie.Id)?UserId=$($identity.Id)" Get $null $headers
    if ($details.UserData.PlaybackPositionTicks -ne $position) {
        throw 'Jellyfin did not restore the submitted fixture position.'
    }
    [ordered]@{
        version = (Invoke-Json "$jellyfin/System/Info/Public").Version
        ordinaryUserRestored = $true; quickConnect = $true
        tracks = $tracks.Count; films = 1; series = 1; seasons = 2; episodes = 4
        restoredPositionMs = 12000
        pagination = $true; search = $true; poster = $true
        originalRange = $true; audioTracks = 2; subtitleTracks = 1
    }
}

function Test-Navidrome {
    $user = (Invoke-Subsonic 'getUser' @{ username = $state.Listener }).user
    if ($user.username -ne $state.Listener -or $user.adminRole) { throw 'OpenSubsonic ordinary user was not restored.' }
    $albums = (Invoke-Subsonic 'getAlbumList2' @{ type = 'newest' }).albumList2.album
    $album = $albums | Where-Object name -eq 'Mediadeka Acceptance Collection'
    $search = (Invoke-Subsonic 'search3' @{ query = 'Mediadeka' }).searchResult3
    $tracks = (Invoke-Subsonic 'getAlbum' @{ id = $album.id }).album.song | Sort-Object track
    $artist = (Invoke-Subsonic 'getArtist' @{ id = $album.artistId }).artist
    $playlist = (Invoke-Subsonic 'getPlaylists').playlists.playlist |
        Where-Object name -eq 'Mediadeka Acceptance Playlist'
    $entries = (Invoke-Subsonic 'getPlaylist' @{ id = $playlist.id }).playlist.entry
    if ($artist.name -ne 'Mediadeka' -or $search.song.Count -ne 2 -or $tracks.Count -ne 2 -or
        ($entries.id -join ',') -ne ($tracks.id -join ',')) {
        throw 'OpenSubsonic catalog, search or ordered playlist did not match the fixture.'
    }
    $fixtureAudio = @(Get-ChildItem -LiteralPath "$media/music/Mediadeka/Mediadeka Acceptance Collection" -File |
        Where-Object Extension -in '.flac', '.mp3' | Sort-Object Name)
    for ($index = 0; $index -lt $tracks.Count; $index++) {
        $response = Invoke-Subsonic 'stream' @{ id = $tracks[$index].id; format = 'raw' }
        $localHash = (Get-FileHash -LiteralPath $fixtureAudio[$index].FullName).Hash
        $actualHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($response.RawContentStream.ToArray()))
        if ($response.Headers['Content-Type'][0] -notlike 'audio/*' -or $localHash -ne $actualHash) {
            throw 'OpenSubsonic stream did not match the original audio file.'
        }
    }
    [ordered]@{
        version = (Invoke-Subsonic 'ping').serverVersion
        ordinaryUserRestored = $true; tracks = $tracks.Count
        artists = 1; albums = 1; search = $true; playlistOrder = $true
        originalsMatch = $true
    }
}

function Test-TorrServer {
    $torrent = Get-TorrentFixture
    $uri = Get-TorrentStream $torrent
    $status = Invoke-Json "$torrserver/torrents" Post @{ action = 'get'; hash = $torrent.hash }
    if ($status.hash -ne $torrent.hash) { throw 'TorrServer could not read the fixture status.' }
    $headers = @{ Range = 'bytes=2048-2175' }
    $response = Invoke-WebRequest $uri -NoProxy -Headers $headers -TimeoutSec 25
    Assert-Range $response "$media/seed/media/acceptance.mkv" 2048 128 'TorrServer'
    Assert-Decodes $uri 'TorrServer'
    $missing = Invoke-WebRequest "$torrserver/stream?link=$($torrent.hash)&index=99&play" -SkipHttpErrorCheck -NoProxy -TimeoutSec 10
    if ($missing.StatusCode -ne 404) { throw 'TorrServer did not reject a nonexistent file index.' }
    [ordered]@{
        version = (Invoke-WebRequest "$torrserver/echo" -NoProxy -TimeoutSec 10).Content.Trim()
        torrentFiles = $torrent.file_stats.Count; torrentStatus = $true
        originalRange = $true; decodedAfterSeek = $true; missingFileStatus = $missing.StatusCode
        stream = $uri
    }
}

function Test-ServiceRecovery {
    $session = Connect-Jellyfin $state.Listener $state.JellyfinPassword
    $headers = Get-JellyfinHeaders $session
    $results = [ordered]@{}
    $services = [ordered]@{
        jellyfin = "$jellyfin/health"
        navidrome = "$navidrome/ping"
        torrserver = "$torrserver/echo"
    }
    foreach ($service in $services.Keys) {
        $health = $services[$service]
        try {
            Invoke-Compose @('stop', $service)
            $offline = Invoke-WebRequest $health -SkipHttpErrorCheck -NoProxy -TimeoutSec 5
            if ($offline.StatusCode -ne 502) { throw "$service remained available during stop." }
        } finally {
            Invoke-Compose @('start', $service)
        }
        $null = Wait-Fixture {
            try { (Invoke-WebRequest $health -NoProxy -TimeoutSec 5).StatusCode -eq 200 }
            catch { $false }
        } "$service did not recover after starting."
        $results[$service] = [ordered]@{ offlineStatus = 502; recoveredStatus = 200 }
    }

    $identity = Invoke-Json "$jellyfin/Users/Me" Get $null $headers
    if ($identity.Id -ne $session.User.Id) { throw 'Jellyfin lost the saved session across a server restart.' }
    $results.jellyfin.tokenRestored = $true
    $profile = (Invoke-Subsonic 'getUser' @{ username = $state.Listener }).user
    if ($profile.username -ne $state.Listener) { throw 'Navidrome lost the saved test account.' }
    $results.navidrome.accountRestored = $true

    $torrent = Get-TorrentFixture
    $uri = Get-TorrentStream $torrent
    $response = Invoke-WebRequest $uri -NoProxy -Headers @{ Range = 'bytes=2048-2175' } -TimeoutSec 25
    Assert-Range $response "$media/seed/media/acceptance.mkv" 2048 128 'Restarted TorrServer'
    $results.torrserver.originalRangeRestored = $true
    $results | ConvertTo-Json -Depth 4 | Tee-Object -FilePath (Join-Path $root 'server-recovery.json')
}

if ($Action -eq 'Up' -and !(Test-Path -LiteralPath $statePath)) {
    if (Test-Path -LiteralPath $root) { throw 'Use a new fixture directory or one created by this script.' }
    Assert-PortsAvailable
    & "$PSScriptRoot/prepare-media.ps1" -Media $media
    $state = [ordered]@{
        Id = [Guid]::NewGuid().ToString('N')
        Admin = 'md-acceptance-admin'
        Listener = 'md-acceptance-listener'
        JellyfinAdminPassword = [Guid]::NewGuid().ToString('N')
        JellyfinPassword = [Guid]::NewGuid().ToString('N')
        NavidromeAdminPassword = [Guid]::NewGuid().ToString('N')
        NavidromePassword = [Guid]::NewGuid().ToString('N')
    }
    $state | ConvertTo-Json | Set-Content -LiteralPath $statePath -Encoding utf8NoBOM
}

$state = Get-Content -Raw -LiteralPath $statePath | ConvertFrom-Json
if ($state.Id -cnotmatch '^[a-f0-9]{32}$' -or $state.Admin -ne 'md-acceptance-admin' -or
    $state.Listener -ne 'md-acceptance-listener') { throw 'Invalid fixture state.' }
$project = "mediadeka-acceptance-$($state.Id)"

$previousMedia = $env:MEDIADEKA_ACCEPTANCE_MEDIA
$previousEnvFile = $env:COMPOSE_DISABLE_ENV_FILE
$env:MEDIADEKA_ACCEPTANCE_MEDIA = $media
$env:COMPOSE_DISABLE_ENV_FILE = '1'
try {
    switch ($Action) {
        'Up' {
            $started = Invoke-Compose @('ps', '--status', 'running', '-q', 'gateway')
            if (!$started) { Assert-PortsAvailable }
            Invoke-Compose @('up', '-d', '--wait', '--wait-timeout', '150')
            Initialize-Jellyfin
            Initialize-Navidrome
            Initialize-TorrServer
            $torrent = Get-TorrentFixture
            Write-Output "Jellyfin: $jellyfin"
            Write-Output "OpenSubsonic: $navidrome"
            Write-Output "TorrServer: $(Get-TorrentStream $torrent)"
            Write-Output "Local test account details: $statePath"
        }
        'Verify' {
            $results = [ordered]@{
                docker = (& docker version --format '{{.Server.Version}}')
                compose = (& docker compose version --short)
                fixtureProject = $project
                jellyfin = Test-Jellyfin
                opensubsonic = Test-Navidrome
                torrserver = Test-TorrServer
            }
            $results | ConvertTo-Json -Depth 5 |
                Tee-Object -FilePath (Join-Path $root 'server-acceptance.json')
        }
        'Recover' { Test-ServiceRecovery }
        'Down' { Invoke-Compose @('down') }
        'Purge' { Invoke-Compose @('down', '--volumes') }
    }
} finally {
    $env:MEDIADEKA_ACCEPTANCE_MEDIA = $previousMedia
    $env:COMPOSE_DISABLE_ENV_FILE = $previousEnvFile
}
