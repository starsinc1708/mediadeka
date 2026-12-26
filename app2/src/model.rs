mod content_version;
mod home;
mod library_identity;
mod link;
mod lyrics;
mod page;
mod playlist;
mod provider;
pub(crate) mod reference;
mod search;
pub(crate) mod video_file;

pub(crate) use content_version::ContentVersion;
pub use home::{
    Home, HomeItem, HomeSection, HomeSectionPage, HomeSectionStyle, HomeTab, SoundCloudShelf,
};
pub(crate) use library_identity::TrackId;
pub(crate) use link::{
    AddressError, PublicLink, from_https_url, musicbrainz_artist_from_url, parse_https,
    public_link, valid_mbid,
};
pub(crate) use lyrics::{
    Line, Lookup, LyricTranslation, Lyrics, LyricsVersions, MAX_LINE_BYTES, MAX_TEXT_BYTES,
    Recording, Source, Timing, Word,
};
pub(crate) use page::{
    ArtistDetails, ArtistReleaseMetadata, ArtistReleaseProgress, MusicPage, ReleaseDetails,
    ReleaseKind, SpotifyDiscographyProgress, SpotifyEditionProgress,
};
pub(crate) use playlist::PlaylistKey;
pub use playlist::{ArtistCredit, Media, Playlist, PlaylistOwner, PlaylistTrack};
pub use provider::ProviderId;
pub(crate) use provider::provider_index;
pub use reference::{ObjectKind, ObjectRef};
pub(crate) use reference::{SearchInput, parse_scoped_key, playlist_id, scoped_key, search_url};
pub(crate) use search::{
    MbidProblem, SearchQuery, index_text, musicbrainz_query, normalized_search,
};

pub(crate) fn normalized(value: &str) -> String {
    value
        .to_lowercase()
        .replace('ё', "е")
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn qualified_track_title(title: &str, version: Option<&str>) -> String {
    if let Some(version) = version.map(str::trim).filter(|version| !version.is_empty()) {
        let qualified = normalized(version);
        if !qualified.is_empty()
            && !normalized(title)
                .strip_suffix(&qualified)
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(' '))
        {
            return format!("{title} ({version})");
        }
    }
    title.to_owned()
}

pub(crate) fn region() -> String {
    std::env::var("MEDIADEKA_MUSIC_REGION")
        .ok()
        .map(|country| country.trim().to_ascii_uppercase())
        .filter(|country| country.len() == 2 && country.bytes().all(|c| c.is_ascii_uppercase()))
        .or_else(system_region)
        .unwrap_or_else(|| "ZZ".into())
}

#[cfg(windows)]
fn system_region() -> Option<String> {
    let mut name = [0u16; 3];
    let length =
        unsafe { windows_sys::Win32::Globalization::GetUserDefaultGeoName(name.as_mut_ptr(), 3) };
    (length == 3 && name[..2].iter().all(|&unit| (65..=90).contains(&unit)))
        .then(|| String::from_utf16_lossy(&name[..2]))
}

#[cfg(not(windows))]
fn system_region() -> Option<String> {
    None
}
