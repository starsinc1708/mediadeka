use serde::{Deserialize, Serialize};
use url::Url;

use super::HomeItem;
use super::ProviderId;

const YANDEX_SITE: &str = "https://music.yandex.ru";
const SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX: &str = "soundcloud:system-playlists:";
const SOUNDCLOUD_ARTIST_STATION_PREFIX: &str = "artist-stations:";
const YANDEX_MAX_SEED_LENGTH: usize = 192;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum ObjectKind {
    Artist,
    Album,
    Track,
    Playlist,
    Collection,
    Station,
}

impl ObjectKind {
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Track => "track",
            Self::Playlist => "playlist",
            Self::Collection => "genre",
            Self::Station => "station",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Artist => "Артист",
            Self::Album => "Альбом",
            Self::Track => "Трек",
            Self::Playlist => "Плейлист",
            Self::Collection => "Подборка",
            Self::Station => "Станция",
        }
    }

    fn from_path(path: &str) -> Option<Self> {
        match path {
            "artist" => Some(Self::Artist),
            "album" => Some(Self::Album),
            "track" => Some(Self::Track),
            "playlist" => Some(Self::Playlist),
            "page" | "genre" => Some(Self::Collection),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct ObjectRef {
    pub provider: ProviderId,
    pub kind: ObjectKind,
    pub id: String,
}

impl ObjectRef {
    pub(crate) fn native(provider: ProviderId, kind: ObjectKind, id: String) -> Option<Self> {
        valid_id(provider, kind, &id).then_some(Self { provider, kind, id })
    }

    pub(crate) fn from_item(provider: ProviderId, item: &HomeItem) -> Option<Self> {
        use ObjectKind as K;
        use ProviderId as P;
        let card_id = item.id.as_str();
        let station = match provider {
            P::YandexMusic => card_id.strip_prefix("wave:"),
            P::SoundCloud => card_id
                .strip_prefix("station:")
                .or_else(|| soundcloud_artist_station_id(card_id).then_some(card_id)),
            _ => None,
        };
        if let Some(id) = station
            && valid_id(provider, K::Station, id)
        {
            return Some(Self {
                provider,
                kind: K::Station,
                id: id.to_owned(),
            });
        }
        if provider == P::YandexMusic
            && let Some(link) = item.url.as_deref().and_then(Self::from_url)
            && link.provider == provider
            && link.kind == K::Collection
        {
            return Some(link);
        }
        let (kind, id) = match provider {
            P::Spotify => card_id
                .strip_prefix("spotify:")?
                .split_once(':')
                .and_then(|(kind, id)| Some((K::from_path(kind)?, id.to_owned()))),
            P::YouTubeMusic => {
                if let Some(id) = card_id.strip_prefix("browse:") {
                    if id.starts_with("MPRE") {
                        Some((K::Album, id.to_owned()))
                    } else if id.starts_with("UC") {
                        Some((K::Artist, id.to_owned()))
                    } else {
                        playlist_id(provider, item).map(|id| (K::Playlist, id))
                    }
                } else {
                    card_id
                        .strip_prefix("video:")
                        .map(|id| (K::Track, id.to_owned()))
                }
            }
            _ => playlist_id(provider, item)
                .map(|id| (K::Playlist, id))
                .or_else(|| {
                    card_id
                        .split_once(':')
                        .and_then(|(kind, id)| Some((K::from_path(kind)?, id.to_owned())))
                        .or_else(|| {
                            ((provider == P::SoundCloud && digits(card_id))
                                || (provider == P::Jellyfin
                                    && card_id.len() == 32
                                    && card_id.bytes().all(|byte| byte.is_ascii_hexdigit())))
                            .then(|| (K::Track, card_id.to_owned()))
                        })
                }),
        }?;
        valid_id(provider, kind, &id).then_some(Self { provider, kind, id })
    }

    pub(crate) fn from_url(value: &str) -> Option<Self> {
        let link = super::link::public_link(value)?;
        let provider = ProviderId::ALL
            .into_iter()
            .find(|provider| provider.as_str() == link.platform)?;
        Some(Self {
            provider,
            kind: link.kind,
            id: link.id,
        })
    }

    pub(crate) fn url(&self) -> Option<String> {
        use ObjectKind as K;
        use ProviderId as P;
        let id = self.id.as_str();
        if !valid_id(self.provider, self.kind, id) {
            return None;
        }
        let url = match (self.provider, self.kind) {
            (P::Spotify, kind) => format!("https://open.spotify.com/{}/{id}", kind.path()),
            (P::YouTubeMusic, K::Track) => format!("https://music.youtube.com/watch?v={id}"),
            (P::YouTubeMusic, K::Playlist) => {
                format!("https://music.youtube.com/playlist?list={id}")
            }
            (P::YouTubeMusic, K::Album) if id.starts_with("OLAK5uy_") => {
                format!("https://music.youtube.com/playlist?list={id}")
            }
            (P::YouTubeMusic, _) => format!("https://music.youtube.com/browse/{id}"),
            (P::YandexMusic, K::Track) => {
                let (track, album) = id.split_once(':')?;
                format!("{YANDEX_SITE}/album/{album}/track/{track}")
            }
            (P::YandexMusic, K::Playlist) => return yandex_playlist_url(id),
            (P::YandexMusic, K::Collection) => return yandex_tag_url(id),
            (P::YandexMusic, K::Station) => return None,
            (P::YandexMusic, kind) => format!("{YANDEX_SITE}/{}/{id}", kind.path()),
            (P::SoundCloud, K::Station) => return soundcloud_artist_station_url(id),
            (P::SoundCloud, _) if id.contains('/') || (self.kind == K::Artist && !digits(id)) => {
                format!("https://soundcloud.com/{id}")
            }
            _ => return None,
        };
        Some(url)
    }

    pub(crate) fn is_valid(&self) -> bool {
        valid_id(self.provider, self.kind, &self.id)
    }
}

fn digits(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|character| character.is_ascii_digit())
}

fn digits_limited(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())
}

fn simple_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'-' | b'_'))
}

fn spotify_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn jellyfin_item_id(id: &str) -> bool {
    match id.as_bytes() {
        bytes if bytes.len() == 32 => bytes.iter().all(u8::is_ascii_hexdigit),
        bytes if bytes.len() == 36 => bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        }),
        _ => false,
    }
}

pub(crate) fn valid_uuid(id: &str) -> bool {
    let id = id.strip_prefix("ar.").unwrap_or(id);
    id.len() == 36
        && id.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn scoped_key(kind: ObjectKind, id: &str) -> String {
    format!("{}:{id}", kind.path())
}

pub(crate) fn parse_scoped_key(value: &str) -> Option<(ObjectKind, &str)> {
    let (path, id) = value.split_once(':')?;
    let kind = match path {
        "artist" => ObjectKind::Artist,
        "album" => ObjectKind::Album,
        "track" => ObjectKind::Track,
        "playlist" => ObjectKind::Playlist,
        "genre" => ObjectKind::Collection,
        "station" => ObjectKind::Station,
        _ => return None,
    };
    Some((kind, id))
}

pub(crate) fn valid_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 128
        && login.bytes().any(|byte| byte.is_ascii_alphanumeric())
        && login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(crate) fn yandex_valid_track_id(id: &str) -> bool {
    id.split_once(':').map_or_else(
        || digits_limited(id),
        |(track, album)| digits_limited(track) && digits_limited(album),
    )
}

pub(crate) fn yandex_track_id(id: &str) -> &str {
    id.split_once(':').map_or(id, |(track, _album)| track)
}

pub(crate) fn yandex_user_playlist_parts(id: &str) -> Option<(&str, &str)> {
    let (owner, kind) = id.split_once(':')?;
    (valid_login(owner) && digits_limited(kind)).then_some((owner, kind))
}

pub(crate) fn yandex_valid_playlist_id(id: &str) -> bool {
    valid_uuid(id) || yandex_user_playlist_parts(id).is_some()
}

pub(crate) fn yandex_playlist_url(id: &str) -> Option<String> {
    if valid_uuid(id) {
        return Some(format!("{YANDEX_SITE}/playlists/{id}"));
    }
    let (owner, kind) = yandex_user_playlist_parts(id)?;
    Some(format!("{YANDEX_SITE}/users/{owner}/playlists/{kind}"))
}

pub(crate) fn yandex_tag_slug(id: &str) -> Option<&str> {
    let slug = id.strip_prefix("tag:")?;
    (!slug.is_empty()
        && slug.len() <= 128
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    .then_some(slug)
}

pub(crate) fn yandex_tag_url(id: &str) -> Option<String> {
    Some(format!("{YANDEX_SITE}/tag/{}", yandex_tag_slug(id)?))
}

pub(crate) fn yandex_valid_seed(seed: &str) -> bool {
    if seed.len() > YANDEX_MAX_SEED_LENGTH {
        return false;
    }
    let Some((kind, id)) = seed.split_once(':') else {
        return false;
    };
    match kind {
        "track" => yandex_valid_track_id(id),
        "artist" => !id.contains(':') && yandex_valid_track_id(id),
        _ => seed_part(kind) && seed_part(id),
    }
}

fn seed_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn soundcloud_valid_track_id(value: &str) -> bool {
    value.parse::<u64>().is_ok_and(|id| id != 0) && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn soundcloud_system_playlist_id(id: &str) -> bool {
    id.strip_prefix(SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX)
        .is_some_and(|rest| {
            !rest.is_empty()
                && rest.len() <= 256
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b":-_".contains(&byte))
        })
}

pub(crate) fn soundcloud_personal_playlist_id(id: &str) -> bool {
    soundcloud_system_playlist_id(id)
        && id
            .strip_prefix(SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX)
            .is_some_and(|name| {
                matches!(
                    name.split(':').next(),
                    Some("personalized-tracks" | "your-moods" | "new-for-you" | "weekly")
                )
            })
}

pub(crate) fn soundcloud_artist_station_id(id: &str) -> bool {
    let Some(artist) = id
        .strip_prefix(SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX)
        .and_then(|id| id.strip_prefix(SOUNDCLOUD_ARTIST_STATION_PREFIX))
    else {
        return false;
    };
    match artist.split_once(':') {
        Some((artist, context)) => {
            soundcloud_valid_track_id(artist) && soundcloud_valid_track_id(context)
        }
        None => soundcloud_valid_track_id(artist),
    }
}

pub(crate) fn soundcloud_artist_station_from_slug(slug: &str) -> Option<String> {
    let id = format!("{SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX}{slug}");
    soundcloud_artist_station_id(&id).then_some(id)
}

pub(crate) fn soundcloud_artist_station_url(id: &str) -> Option<String> {
    if !soundcloud_artist_station_id(id) {
        return None;
    }
    let slug = id.strip_prefix(SOUNDCLOUD_SYSTEM_PLAYLIST_PREFIX)?;
    Some(format!("https://soundcloud.com/discover/sets/{slug}"))
}

fn soundcloud_permalink_parts(id: &str, kind: ObjectKind) -> bool {
    let parts = id.split('/').collect::<Vec<_>>();
    let shape = match kind {
        ObjectKind::Artist => matches!(parts.as_slice(), [_]),
        ObjectKind::Track => matches!(parts.as_slice(), [_, _]),
        ObjectKind::Album | ObjectKind::Playlist => matches!(parts.as_slice(), [_, "sets", _]),
        ObjectKind::Collection | ObjectKind::Station => false,
    };
    shape
        && id.len() <= 300
        && !parts.iter().any(|part| {
            part.is_empty()
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
}

pub(crate) fn soundcloud_valid_playlist_id(id: &str) -> bool {
    soundcloud_valid_track_id(id)
        || soundcloud_system_playlist_id(id)
        || soundcloud_permalink_parts(id, ObjectKind::Playlist)
}

pub(crate) fn valid_playlist_id(provider: ProviderId, id: &str) -> bool {
    match provider {
        ProviderId::Spotify => spotify_id(id),
        ProviderId::YouTubeMusic => simple_id(id),
        ProviderId::YandexMusic => yandex_valid_playlist_id(id),
        ProviderId::SoundCloud => soundcloud_valid_playlist_id(id),
        ProviderId::Jellyfin => jellyfin_item_id(id),
        ProviderId::OpenSubsonic => simple_id(id),
    }
}

pub(crate) fn valid_id(provider: ProviderId, kind: ObjectKind, id: &str) -> bool {
    use ObjectKind as K;
    use ProviderId as P;
    match (provider, kind) {
        (_, K::Playlist) => valid_playlist_id(provider, id),
        (P::YandexMusic, K::Station) => yandex_valid_seed(id),
        (P::SoundCloud, K::Station) => soundcloud_system_playlist_id(id),
        (_, K::Station) => false,
        (P::Spotify, _) => spotify_id(id),
        (P::YouTubeMusic, K::Track) => id.len() == 11 && simple_id(id),
        (P::YouTubeMusic, _) => simple_id(id),
        (P::YandexMusic, K::Collection) => yandex_tag_slug(id).is_some(),
        (P::YandexMusic, K::Track) => yandex_valid_track_id(id),
        (P::YandexMusic, _) => digits(id),
        (P::SoundCloud, _) => id.split('/').all(simple_id),
        (P::Jellyfin | P::OpenSubsonic, _) => simple_id(id),
    }
}

pub(crate) fn playlist_id(provider: ProviderId, item: &HomeItem) -> Option<String> {
    let id = match provider {
        ProviderId::Spotify => item.id.strip_prefix("spotify:playlist:")?,
        ProviderId::YouTubeMusic => item.id.strip_prefix("browse:VL")?,
        ProviderId::SoundCloud if soundcloud_system_playlist_id(&item.id) => &item.id,
        _ => item.id.strip_prefix("playlist:")?,
    };
    valid_playlist_id(provider, id).then(|| id.to_owned())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SearchInput {
    Url(String),
    Text { kind: ObjectKind, query: String },
}

impl SearchInput {
    pub(crate) fn new(kind: ObjectKind, query: &str) -> Option<Self> {
        let query = query.trim();
        if query.is_empty() || query.len() > 2048 {
            return None;
        }
        let is_link = Url::parse(query)
            .is_ok_and(|url| url.has_host() || super::link::public_link(query).is_some());
        Some(if is_link {
            Self::Url(query.to_owned())
        } else {
            Self::Text {
                kind,
                query: query.to_owned(),
            }
        })
    }
}

pub(crate) fn search_url(provider: ProviderId, query: &str) -> Option<Url> {
    let (endpoint, parameter) = match provider {
        ProviderId::Spotify => ("https://open.spotify.com/search/", None),
        ProviderId::YouTubeMusic => ("https://music.youtube.com/search", Some("q")),
        ProviderId::YandexMusic => ("https://music.yandex.ru/search", Some("text")),
        ProviderId::SoundCloud => ("https://soundcloud.com/search", Some("q")),
        ProviderId::Jellyfin | ProviderId::OpenSubsonic => return None,
    };
    let mut url = Url::parse(endpoint).ok()?;
    if let Some(parameter) = parameter {
        url.query_pairs_mut().append_pair(parameter, query);
    } else {
        url.path_segments_mut().ok()?.pop_if_empty().push(query);
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_ids_use_one_playlist_validator() {
        for (provider, id) in [
            (ProviderId::Spotify, "37i9dQZF1DXcBWIGoYBM5M"),
            (
                ProviderId::YouTubeMusic,
                "PLx0sYbCqOb8TBPRdmBHs5Iftvv9TPboYG",
            ),
            (ProviderId::YandexMusic, "1111:2222"),
            (ProviderId::SoundCloud, "marshmello/sets/friends"),
            (ProviderId::Jellyfin, "d1f2a3b4c5d6e7f8091a2b3c4d5e6f70"),
        ] {
            assert!(
                valid_id(provider, ObjectKind::Playlist, id),
                "{provider:?}: {id}"
            );
            assert!(
                ObjectRef::native(provider, ObjectKind::Playlist, id.to_owned()).is_some(),
                "{provider:?}: {id}"
            );
        }
    }

    #[test]
    fn scoped_keys_keep_the_stored_spelling_and_round_trip() {
        for kind in [
            ObjectKind::Artist,
            ObjectKind::Album,
            ObjectKind::Track,
            ObjectKind::Playlist,
            ObjectKind::Collection,
            ObjectKind::Station,
        ] {
            let key = scoped_key(kind, "42");
            assert_eq!(key, format!("{}:42", kind.path()));
            assert_eq!(parse_scoped_key(&key), Some((kind, "42")));
        }
        assert_eq!(
            scoped_key(ObjectKind::Playlist, "library"),
            "playlist:library"
        );
        assert_eq!(parse_scoped_key("unknown:42"), None);
    }

    #[test]
    fn every_object_kind_round_trips_to_a_public_url_when_supported() {
        for (provider, kind, id) in [
            (
                ProviderId::Spotify,
                ObjectKind::Track,
                "4cOdK2wGLETKBW3PvgPWqT",
            ),
            (
                ProviderId::YouTubeMusic,
                ObjectKind::Playlist,
                "PLx0sYbCqOb8TBPRdmBHs5Iftvv9TPboYG",
            ),
            (ProviderId::YandexMusic, ObjectKind::Track, "12345:6789"),
            (ProviderId::YandexMusic, ObjectKind::Playlist, "user:123"),
            (
                ProviderId::SoundCloud,
                ObjectKind::Track,
                "marshmello/Alone",
            ),
        ] {
            let reference = ObjectRef::native(provider, kind, id.to_owned())
                .unwrap_or_else(|| panic!("{provider:?} {kind:?} {id}"));
            let url = reference
                .url()
                .unwrap_or_else(|| panic!("no url for {provider:?} {kind:?} {id}"));
            assert_eq!(ObjectRef::from_url(&url), Some(reference));
        }
    }
}
