#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$NoticeDirectory,
    [Parameter(Mandatory)][string]$LibmpvSha256
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($LibmpvSha256 -ne '88c13c8a806195706918fc1c5ecfbcd466e3590a527f567bf479ccd081903dd0') {
    throw 'Refresh the pinned component source inventory for this libmpv binary.'
}

$components = @(
    @{
        Name = 'libmpv'
        Repository = 'mpv-player/mpv'
        Revision = 'b7339522cd979ec3dd75b82e920577bc533fddea'
        Sha256 = '05467f3ccc55c3ea7d38143175fc9d8f28c77740639f0da56f2c0b44e9cc3701'
        Notices = @('LICENSE.LGPL', 'LICENSE.GPL')
    },
    @{
        Name = 'FFmpeg'
        Repository = 'FFmpeg/FFmpeg'
        Revision = '1328c5613e33dafcc9f48e67db08047087d96b15'
        Sha256 = '338c969a697b844399fbc501eafce95f08a591ccb1ccda8eb81d393de6d878cc'
        Notices = @('COPYING.LGPLv2.1', 'COPYING.LGPLv3', 'COPYING.GPLv2', 'COPYING.GPLv3', 'LICENSE.md')
    },
    @{
        Name = 'zhongfly-mpv-winbuild'
        Repository = 'zhongfly/mpv-winbuild'
        Revision = '49520b9987f0e6dc7cf0db83634e45c416bd58b6'
        Sha256 = 'e46364c84c90da8daa2f2beab45141cdf65318d76346df3f9e63636dc42538c7'
        Notices = @()
    },
    @{
        Name = 'shinchiro-mpv-winbuild-cmake'
        Repository = 'shinchiro/mpv-winbuild-cmake'
        Revision = '7e36e1eab5094a642c5a3c1771551f06b5ec3224'
        Sha256 = '11aa622347cf6c2bba668a1064a8992974028497f4919ee77b679ef6bbc16061'
        Notices = @()
    }
)

$output = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
$notices = (New-Item -ItemType Directory -Path $NoticeDirectory).FullName
foreach ($component in $components) {
    $componentName = $component.Name
    $sourceUrl = "https://codeload.github.com/$($component.Repository)/tar.gz/$($component.Revision)"
    $archive = Join-Path $output "$componentName-source.tar.gz"
    Invoke-WebRequest -Uri $sourceUrl -OutFile $archive -MaximumRetryCount 2 -TimeoutSec 120
    if ((Get-FileHash -LiteralPath $archive).Hash -ne $component.Sha256) {
        throw "The $componentName sources did not match their pinned SHA-256."
    }
    if ($component.Notices.Count) {
        $prefix = ($component.Repository -split '/')[-1] + '-' + $component.Revision
        $members = @($component.Notices | ForEach-Object { "$prefix/$_" })
        & tar.exe -xf $archive -C $notices --strip-components 1 @members
        if ($LASTEXITCODE -ne 0) { throw "Could not extract upstream $componentName notices." }
        foreach ($notice in $component.Notices) {
            Rename-Item -LiteralPath (Join-Path $notices $notice) -NewName "$componentName-$notice"
        }
    }
    [pscustomobject]@{
        component = $componentName
        revision = $component.Revision
        source_url = $sourceUrl
        source_sha256 = $component.Sha256
        source_archive = Split-Path -Leaf $archive
    }
}
