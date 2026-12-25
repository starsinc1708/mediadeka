use std::sync::atomic::AtomicBool;

use super::{CatalogDetail, CatalogError, CatalogHit, CatalogResult};
use crate::model::{ObjectKind, PublicLink, parse_https, public_link, valid_mbid};
use crate::music::links::{
    deezer_catalog, discogs_catalog, itunes_catalog, musicbrainz::catalog as mb,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CatalogSource {
    MusicBrainz,
    ITunes,
    Deezer,
    Discogs,
    Lidarr,
}

impl CatalogSource {
    pub(super) const PUBLIC: [Self; 4] =
        [Self::MusicBrainz, Self::ITunes, Self::Deezer, Self::Discogs];

    pub(super) fn active(lidarr_configured: bool) -> Vec<Self> {
        Self::PUBLIC
            .into_iter()
            .chain(lidarr_configured.then_some(Self::Lidarr))
            .collect()
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Lidarr => "Lidarr",
            Self::MusicBrainz => "MusicBrainz",
            Self::ITunes => "iTunes",
            Self::Deezer => "Deezer",
            Self::Discogs => "Discogs",
        }
    }

    pub(crate) fn from_link(link: &PublicLink) -> Option<Self> {
        if link.url.len() > 2048 || link.id.len() > 128 || link.url.chars().any(char::is_control) {
            return None;
        }
        let url = parse_https(&link.url, None)?;
        if url.fragment().is_some() {
            return None;
        }
        match (link.platform.as_str(), url.host_str()?) {
            ("musicbrainz", "musicbrainz.org") => {
                let (namespace, id) = url.path().strip_prefix('/')?.split_once('/')?;
                let kind = match namespace {
                    "artist" => ObjectKind::Artist,
                    "release" | "release-group" => ObjectKind::Album,
                    "recording" => ObjectKind::Track,
                    _ => return None,
                };
                (link.kind == kind && id == link.id && valid_mbid(id) && url.query().is_none())
                    .then_some(Self::MusicBrainz)
            }
            ("discogs", "www.discogs.com") => {
                let (namespace, id) = url.path().strip_prefix('/')?.split_once('/')?;
                let kind = match namespace {
                    "artist" => ObjectKind::Artist,
                    "release" | "master" => ObjectKind::Album,
                    _ => return None,
                };
                (kind == link.kind
                    && id.parse::<u64>().ok().filter(|v| *v != 0)?.to_string() == id
                    && link.id == format!("{namespace}:{id}")
                    && url.query().is_none())
                .then_some(Self::Discogs)
            }
            ("apple-music", "music.apple.com" | "itunes.apple.com")
            | ("deezer", "www.deezer.com" | "deezer.com") => {
                let parsed = public_link(&link.url)?;
                if !parsed.same_address(link) || parsed.url != link.url {
                    return None;
                }
                if link.platform == "deezer" {
                    Some(Self::Deezer)
                } else {
                    Some(Self::ITunes)
                }
            }
            _ => None,
        }
    }

    pub(crate) fn allowed(self) -> CatalogResult<()> {
        if self == Self::Deezer
            && std::env::var("MEDIADEKA_DEEZER_CATALOG_APPROVED").as_deref() != Ok("1")
        {
            Err(CatalogError::CredentialRequired)
        } else {
            Ok(())
        }
    }

    pub(super) fn search(
        self,
        kind: ObjectKind,
        query: &str,
        region: &str,
        stop: &AtomicBool,
    ) -> CatalogResult<Vec<CatalogHit>> {
        match self {
            Self::Lidarr => Err(CatalogError::Missing),
            Self::MusicBrainz => mb::search(kind, query, region, stop),
            Self::ITunes => itunes_catalog::search(kind, query, region, stop),
            Self::Deezer => deezer_catalog::search(kind, query, region, stop),
            Self::Discogs => discogs_catalog::search(kind, query, region, stop),
        }
    }

    pub(super) fn detail(
        self,
        link: &PublicLink,
        region: &str,
        stop: &AtomicBool,
    ) -> CatalogResult<CatalogDetail> {
        match self {
            Self::Lidarr => Err(CatalogError::Missing),
            Self::MusicBrainz => mb::detail(link, region, stop),
            Self::ITunes => itunes_catalog::detail(link, region, stop),
            Self::Deezer => deezer_catalog::detail(link, region, stop),
            Self::Discogs => discogs_catalog::detail(link, region, stop),
        }
    }
}
