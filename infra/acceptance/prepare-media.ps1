param(
    [Parameter(Mandatory)][string]$Media
)

$ErrorActionPreference = 'Stop'
$ffmpeg = (Get-Command ffmpeg -CommandType Application).Source

function Invoke-Ffmpeg([string[]]$Arguments) {
    & $ffmpeg -nostdin -hide_banner -loglevel error @Arguments
    if ($LASTEXITCODE -ne 0) { throw 'FFmpeg could not generate the acceptance media.' }
}

$album = Join-Path $Media 'music/Mediadeka/Mediadeka Acceptance Collection'
$movie = Join-Path $Media 'films/Mediadeka Fixture (2026)'
$show = Join-Path $Media 'series/Mediadeka Fixture Series'
$seed = Join-Path $Media 'seed'
foreach ($directory in $album, $movie, "$show/Season 01", "$show/Season 02", "$seed/media") {
    $null = New-Item -ItemType Directory -Path $directory -Force
}

$tags = @('-metadata', 'artist=Mediadeka', '-metadata', 'album_artist=Mediadeka',
    '-metadata', 'album=Mediadeka Acceptance Collection')
Invoke-Ffmpeg (@('-f', 'lavfi', '-i', 'sine=frequency=330:sample_rate=44100:duration=38',
    '-af', 'volume=0.15', '-c:a', 'flac', '-metadata', 'track=1', '-metadata',
    'title=Mediadeka Jellyfin Acceptance') + $tags + @("$album/01-fixture.flac"))
Invoke-Ffmpeg (@('-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=44100:duration=40',
    '-af', 'volume=0.15', '-c:a', 'libmp3lame', '-b:a', '128k', '-metadata',
    'track=2', '-metadata', 'title=Mediadeka Jellyfin Second Track') + $tags + @("$album/02-fixture.mp3"))
Invoke-Ffmpeg @('-f', 'lavfi', '-i', 'testsrc2=size=480x480', '-frames:v', '1', "$album/cover.jpg")
Invoke-Ffmpeg @('-f', 'lavfi', '-i', 'testsrc2=size=320x480', '-frames:v', '1', "$movie/poster.jpg")
Copy-Item -LiteralPath "$movie/poster.jpg" -Destination "$show/poster.jpg"

$subtitles = "$seed/fixture.srt"
@'
1
00:00:02,000 --> 00:00:07,000
Mediadeka acceptance fixture

2
00:00:14,000 --> 00:00:20,000
Second subtitle after the seek point
'@ | Set-Content -LiteralPath $subtitles -Encoding utf8NoBOM

$chapters = "$seed/chapters.txt"
@'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=12000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=12000
END=28000
title=After seek
'@ | Set-Content -LiteralPath $chapters -Encoding utf8NoBOM

$fixture = "$seed/media/acceptance.mkv"
Invoke-Ffmpeg @('-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=28',
    '-f', 'lavfi', '-i', 'sine=frequency=220:sample_rate=48000:duration=28',
    '-f', 'lavfi', '-i', 'sine=frequency=262:sample_rate=48000:duration=28',
    '-i', $subtitles, '-f', 'ffmetadata', '-i', $chapters, '-map', '0:v:0',
    '-map', '1:a:0', '-map', '2:a:0', '-map', '3:s:0', '-map_chapters', '4',
    '-map_metadata', '-1', '-c:v', 'libx264', '-threads', '2', '-pix_fmt', 'yuv420p',
    '-preset', 'fast', '-crf', '28', '-g', '24', '-c:a', 'aac', '-filter:a', 'volume=0.15',
    '-metadata:s:a:0', 'language=eng', '-metadata:s:a:1', 'language=rus',
    '-metadata:s:s:0', 'language=eng', '-c:s', 'srt', $fixture)
Remove-Item -LiteralPath $subtitles, $chapters

Copy-Item -LiteralPath $fixture -Destination "$movie/Mediadeka Fixture (2026).mkv"
'<movie><title>Mediadeka Fixture</title><year>2026</year></movie>' |
    Set-Content -LiteralPath "$movie/Mediadeka Fixture (2026).nfo" -Encoding utf8NoBOM
'<tvshow><title>Mediadeka Fixture Series</title></tvshow>' |
    Set-Content -LiteralPath "$show/tvshow.nfo" -Encoding utf8NoBOM
foreach ($season in 1, 2) {
    $seasonNumber = '{0:D2}' -f $season
    foreach ($episode in 1, 2) {
        $episodeNumber = '{0:D2}' -f $episode
        $name = "$show/Season $seasonNumber/Mediadeka Fixture Series - S$($seasonNumber)E$episodeNumber"
        Copy-Item -LiteralPath $fixture -Destination "$name.mkv"
        "<episodedetails><title>Fixture S$($seasonNumber)E$episodeNumber</title><season>$season</season><episode>$episode</episode></episodedetails>" |
            Set-Content -LiteralPath "$name.nfo" -Encoding utf8NoBOM
    }
}
'Mediadeka generated media. The only seed is the local Compose service.' |
    Set-Content -LiteralPath "$seed/media/fixture.txt" -Encoding utf8NoBOM

function Write-Bencode([IO.Stream]$Stream, $Value) {
    $ascii = [Text.Encoding]::ASCII
    if ($Value -is [string]) {
        Write-Bencode $Stream ($ascii.GetBytes($Value))
    } elseif ($Value -is [byte[]]) {
        $prefix = $ascii.GetBytes("$($Value.Length):")
        $Stream.Write($prefix, 0, $prefix.Length)
        $Stream.Write($Value, 0, $Value.Length)
    } elseif ($Value -is [ValueType]) {
        $number = $ascii.GetBytes("i$($Value.ToString([Globalization.CultureInfo]::InvariantCulture))e")
        $Stream.Write($number, 0, $number.Length)
    } elseif ($Value -is [Collections.IDictionary]) {
        $Stream.WriteByte(100)
        $keys = [string[]]@($Value.Keys)
        [Array]::Sort($keys, [StringComparer]::Ordinal)
        foreach ($key in $keys) {
            Write-Bencode $Stream $key
            Write-Bencode $Stream $Value[$key]
        }
        $Stream.WriteByte(101)
    } else {
        $Stream.WriteByte(108)
        foreach ($item in $Value) {
            Write-Bencode $Stream $item
        }
        $Stream.WriteByte(101)
    }
}

$files = @(Get-ChildItem -LiteralPath "$seed/media" -File | Sort-Object Name)
$contents = [IO.MemoryStream]::new()
$pieces = [IO.MemoryStream]::new()
$bencoded = [IO.MemoryStream]::new()
$sha = [Security.Cryptography.SHA1]::Create()
try {
    foreach ($file in $files) {
        $bytes = [IO.File]::ReadAllBytes($file.FullName)
        $contents.Write($bytes, 0, $bytes.Length)
    }
    $contents.Position = 0
    $pieceSize = 16384
    $piece = [byte[]]::new($pieceSize)
    while (($count = $contents.Read($piece, 0, $piece.Length)) -gt 0) {
        $digest = $sha.ComputeHash($piece, 0, $count)
        $pieces.Write($digest, 0, $digest.Length)
    }
    $torrent = @{
        info = @{
            files = @($files | ForEach-Object { @{ length = $_.Length; path = @($_.Name) } })
            name = 'media'
            'piece length' = $pieceSize
            pieces = $pieces.ToArray()
            private = 1
        }
        announce = 'http://seeder:6969/announce'
    }
    Write-Bencode $bencoded $torrent.info
    [IO.File]::WriteAllBytes("$seed/fixture.infohash", $sha.ComputeHash($bencoded.ToArray()))
    $bencoded.SetLength(0)
    Write-Bencode $bencoded $torrent
    [IO.File]::WriteAllBytes("$seed/fixture.torrent", $bencoded.ToArray())
} finally {
    $sha.Dispose()
    $bencoded.Dispose()
    $pieces.Dispose()
    $contents.Dispose()
}
