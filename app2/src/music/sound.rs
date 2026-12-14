use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

mod album;
mod versions;
pub(crate) use super::service::{
    aligned_recording as matching_album_track, verified_album_order as validated_album_peer,
};
pub(crate) use album::album_streams;
pub(crate) use versions::{
    compatible_version_row, confirmed_version_streams, content_page, tagged_content_version,
};

use crate::{
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{ProviderId, catalog},
    storage::{Account, Store},
};

use super::{
    MusicPage, ObjectKind, ObjectRef, artist_names, isrc, likes::LikeIdentity, links, normalized,
    page_cache::PageQuery, recording_title, region, service::cached_links,
};

const STREAM_PROVIDERS: [ProviderId; 4] = [
    ProviderId::YandexMusic,
    ProviderId::Jellyfin,
    ProviderId::SoundCloud,
    ProviderId::Spotify,
];
const MAX_METADATA_CHECKS: usize = 4;
pub(crate) const DURATION_TOLERANCE_SECS: u32 = 2;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AlternateStream {
    pub provider: ProviderId,
    pub profile: String,
    pub id: String,
    pub evidence: &'static str,
}

pub(crate) fn recording(playlist: &PlaylistKey, track: &PlaylistTrack) -> Option<ObjectRef> {
    let (provider, id) = match &track.media {
        Some(Media::Provider { provider, id }) => (*provider, id.as_str()),
        None if !track.artist.trim().is_empty() || track.duration.is_some() => {
            (playlist.provider()?, track.id.as_str())
        }
        _ => return None,
    };
    let reference = ObjectRef {
        provider,
        kind: ObjectKind::Track,
        id: id.to_owned(),
    };
    reference.is_valid().then_some(reference)
}

pub(crate) fn recording_isrc(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
    cancelled: &AtomicBool,
) -> Result<Option<String>, String> {
    check_cancelled(cancelled)?;
    let Some(source) = recording(playlist, track) else {
        return Ok(None);
    };
    let profile = playlist
        .connected_source()
        .filter(|(provider, _)| *provider == source.provider)
        .and_then(|(_, profile)| profile);
    let query = PageQuery::resolve(store, &source, profile, &region())
        .map_err(|error| error.to_string())?;
    if let Some(cached) = query
        .cached()
        .map_err(|error| error.to_string())?
        .and_then(|page| isrc(page.data.isrc.as_deref()))
    {
        return Ok(Some(cached));
    }
    // YouTube Music track pages currently have no ISRC. Confirmed links are
    // checked separately, so querying the same metadata here cannot help.
    if source.provider == ProviderId::YouTubeMusic {
        return Ok(None);
    }
    let page = query
        .refresh(cancelled)
        .map_err(|error| error.to_string())?;
    check_cancelled(cancelled)?;
    Ok(isrc(page.isrc.as_deref()))
}

pub(crate) fn confirmed_local_files(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
) -> Result<Vec<PathBuf>, String> {
    local_files(store, playlist, track, false)
}

pub(crate) fn reviewed_local_files(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
) -> Result<Vec<PathBuf>, String> {
    local_files(store, playlist, track, true)
}

fn local_files(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
    reviewed: bool,
) -> Result<Vec<PathBuf>, String> {
    let Some(source) = LikeIdentity::from_track(playlist, track).filter(|identity| {
        identity.reference().is_some_and(|recording| {
            !recording.provider.is_profile_scoped()
                || identity
                    .profile
                    .as_ref()
                    .is_some_and(|profile| !profile.is_empty())
        })
    }) else {
        return Ok(Vec::new());
    };
    let mut paths = Vec::new();
    let pairs = if reviewed {
        store.reviewed_track_pairs_for(&source)
    } else {
        store.confirmed_track_pairs_for(&source)
    }
    .map_err(|error| error.to_string())?;
    for (left, right) in pairs {
        let target = if same_recording_identity(&source, &left) {
            right
        } else if same_recording_identity(&source, &right) {
            left
        } else {
            continue;
        };
        if target.provider.is_some() {
            continue;
        }
        let Some((_, local)) = store
            .local_library_track(&target.id)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        if matching_album_track(track, &local)
            && same_known_album(track.album.as_deref(), local.album.as_deref())
            && let Some(Media::File(path)) = local.media
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn same_recording_identity(left: &LikeIdentity, right: &LikeIdentity) -> bool {
    left.provider == right.provider
        && left.id == right.id
        && left
            .provider
            .is_none_or(|provider| !provider.is_profile_scoped() || left.profile == right.profile)
}

pub(crate) fn confirmed_streams(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
) -> Result<Vec<AlternateStream>, String> {
    let Some(source) = recording(playlist, track) else {
        return Ok(Vec::new());
    };
    let region = region();
    let known = cached_links(store, &region, &source).map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    if let Some(identity) = LikeIdentity::from_track(playlist, track) {
        for (left, right) in store
            .confirmed_track_pairs_for(&identity)
            .map_err(|e| e.to_string())?
        {
            let other = if same_recording_identity(&identity, &left) {
                right
            } else if same_recording_identity(&identity, &right) {
                left
            } else {
                continue;
            };
            let Some(reference) = other.reference().filter(|r| {
                r.provider != source.provider && STREAM_PROVIDERS.contains(&r.provider)
            }) else {
                continue;
            };
            let Some(account) = store
                .preferred_account(reference.provider)
                .map_err(|e| e.to_string())?
            else {
                continue;
            };
            if other
                .profile
                .as_ref()
                .is_some_and(|id| id != &account.profile.id)
            {
                continue;
            }
            candidates.push(AlternateStream {
                provider: reference.provider,
                profile: account.profile.id,
                id: reference.id,
                evidence: "Подтверждённое соответствие записи",
            });
        }
    }
    for link in known {
        let Some(reference) = ObjectRef::from_url(&link.url)
            .filter(|item| item.kind == ObjectKind::Track && item.provider != source.provider)
        else {
            continue;
        };
        if !STREAM_PROVIDERS.contains(&reference.provider) {
            continue;
        }
        let Some(account) = store
            .preferred_account(reference.provider)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        let native = if let Some(public) = links::public_link(&link.url) {
            store
                .native_music_alias(&region, &public)
                .map_err(|error| error.to_string())?
                .filter(|item| {
                    item.provider == reference.provider && item.kind == ObjectKind::Track
                })
        } else {
            None
        };
        candidates.push(AlternateStream {
            provider: reference.provider,
            profile: account.profile.id,
            id: native.unwrap_or(reference).id,
            evidence: "Подтверждённая музыкальная ссылка",
        });
    }
    candidates.retain(|candidate| {
        let reference = ObjectRef {
            provider: candidate.provider,
            kind: ObjectKind::Track,
            id: candidate.id.clone(),
        };
        let Ok(query) = PageQuery::resolve(store, &reference, Some(&candidate.profile), &region)
        else {
            return false;
        };
        match query.cached() {
            Ok(Some(page)) => {
                recording_title(&page.data) == normalized(&track.title)
                    && same_known_album(track.album.as_deref(), page.data.album.as_deref())
                    && track
                        .duration
                        .zip(page.data.duration)
                        .is_none_or(|(a, b)| a.abs_diff(b / 1000) <= DURATION_TOLERANCE_SECS)
            }
            Ok(None) => true,
            Err(_) => false,
        }
    });
    Ok(candidates)
}

pub(crate) fn alternate_streams(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
    wanted: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Vec<AlternateStream>, String> {
    check_cancelled(cancelled)?;
    let (Some(source), Some(wanted)) = (recording(playlist, track), isrc(wanted)) else {
        return Ok(Vec::new());
    };
    if source.provider == ProviderId::OpenSubsonic {
        return Ok(Vec::new());
    }
    let accounts = STREAM_PROVIDERS
        .into_iter()
        .filter(|provider| *provider != source.provider)
        .map(|provider| store.preferred_account(provider))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    let mut last_error = None;
    for account in accounts.into_iter().flatten() {
        check_cancelled(cancelled)?;
        match find_isrc(store, account, track, &wanted, cancelled) {
            Ok(Some(candidate)) => candidates.push(candidate),
            Ok(None) => {}
            Err(error) => last_error = Some(error),
        }
    }
    check_cancelled(cancelled)?;
    if candidates.is_empty()
        && let Some(error) = last_error
    {
        return Err(error);
    }
    Ok(candidates)
}

pub(crate) fn find_isrc(
    store: &Store,
    account: Account,
    track: &PlaylistTrack,
    wanted: &str,
    cancelled: &AtomicBool,
) -> Result<Option<AlternateStream>, String> {
    let provider = account.provider;
    let Some(credentials) = store
        .credentials(&account)
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    if !store
        .account_binding_is_current(&account)
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }
    // The text query finds candidate rows even at providers whose search API
    // has no ISRC filter. Only confirmed ISRC equality admits a candidate.
    let query = format!("{} {}", track.title.trim(), track.artist.trim());
    let rows = catalog::search(
        provider,
        &credentials,
        &account.profile,
        ObjectKind::Track,
        query.trim(),
        cancelled,
    )
    .map_err(|error| error.to_string())?;
    let found = rows
        .iter()
        .find(|page| isrc_matches(track, wanted, page))
        .map(|page| page.reference.id.clone());
    if let Some(id) = found {
        return Ok(Some(isrc_candidate(account, id)));
    }
    let title = normalized(&track.title);
    let region = region();
    for row in rows
        .into_iter()
        .filter(|page| {
            isrc(page.isrc.as_deref()).is_none()
                && (normalized(&page.title) == title || recording_title(page) == title)
        })
        .take(MAX_METADATA_CHECKS)
    {
        check_cancelled(cancelled)?;
        if let Ok(page) =
            PageQuery::for_account(store, &row.reference, Some(account.clone()), &region)
                .refresh(cancelled)
            && isrc_matches(track, wanted, &page)
        {
            return Ok(Some(isrc_candidate(account, page.reference.id.clone())));
        }
    }
    Ok(None)
}

fn isrc_matches(track: &PlaylistTrack, wanted: &str, page: &MusicPage) -> bool {
    let title = normalized(&track.title);
    let artists = artist_names(&page.artists);
    let same_artists = if track.artists.is_empty() {
        normalized(&track.artist) == normalized(&page.artists.join(", "))
    } else {
        artist_names(&track.artists) == artists
    };
    !title.is_empty()
        && title == recording_title(page)
        && !artists.is_empty()
        && same_artists
        && same_known_album(track.album.as_deref(), page.album.as_deref())
        && isrc(page.isrc.as_deref()).as_deref() == Some(wanted)
        && track
            .duration
            .zip(page.duration)
            .is_none_or(|(seconds, ms)| seconds.abs_diff(ms / 1000) <= DURATION_TOLERANCE_SECS)
}

pub(crate) fn same_managed_edition(track: &PlaylistTrack, local: &PlaylistTrack) -> bool {
    use super::identity::{VersionMarker, version_markers};
    let markers = version_markers(&track.title);
    matching_album_track(track, local)
        && markers == version_markers(&local.title)
        && (markers.contains(&VersionMarker::Clean) ^ markers.contains(&VersionMarker::Explicit))
        && track
            .album
            .as_deref()
            .zip(local.album.as_deref())
            .is_some_and(|(left, right)| {
                !normalized(left).is_empty() && normalized(left) == normalized(right)
            })
}

fn same_known_album(left: Option<&str>, right: Option<&str>) -> bool {
    left.filter(|name| !name.trim().is_empty())
        .zip(right.filter(|name| !name.trim().is_empty()))
        .is_none_or(|(left, right)| normalized(left) == normalized(right))
}

fn isrc_candidate(account: Account, id: String) -> AlternateStream {
    AlternateStream {
        provider: account.provider,
        profile: account.profile.id,
        id,
        evidence: "Совпадение ISRC",
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        Err("Поиск источника звука отменён.".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_recordings_can_fall_back_and_removed_occurrences_cannot() {
        let playlist = PlaylistKey::Source {
            provider: ProviderId::YouTubeMusic,
            profile: None,
            id: "PLExample".into(),
        };
        let mut track = PlaylistTrack {
            id: "dQw4w9WgXcQ".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(180),
            media: None,
        };
        let reference = recording(&playlist, &track).unwrap();
        assert_eq!(reference.provider, ProviderId::YouTubeMusic);
        assert_eq!(reference.id, track.id);
        assert!(recording(&PlaylistKey::Local(1), &track).is_none());
        let mut page = MusicPage::new(reference, "Song".into());
        page.artists = vec!["Artist".into()];
        page.duration = Some(180_600);
        assert!(!isrc_matches(&track, "USABC2400123", &page));
        page.isrc = Some("us-abc-24-00123".into());
        assert!(isrc_matches(&track, "USABC2400123", &page));
        for version in ["Live", "Remix", "Clean", "Explicit"] {
            page.version = Some(version.into());
            assert!(!isrc_matches(&track, "USABC2400123", &page));
        }
        page.version = None;
        page.title = "Song (Remastered)".into();
        assert!(!isrc_matches(&track, "USABC2400123", &page));
        page.title = "Song".into();
        track.album = Some("Original Album".into());
        page.album = Some("Original Album (Remaster)".into());
        assert!(!isrc_matches(&track, "USABC2400123", &page));
        page.album = track.album.clone();
        assert!(isrc_matches(&track, "USABC2400123", &page));
        page.duration = Some(200_000);
        assert!(!isrc_matches(&track, "USABC2400123", &page));
        assert!(!same_managed_edition(&track, &track));
        track.title = "Song (Explicit)".into();
        assert!(same_managed_edition(&track, &track));
        let mut clean = track.clone();
        clean.title = "Song (Clean)".into();
        assert!(!same_managed_edition(&track, &clean));
        track.title = "Трек недоступен".into();
        track.artist.clear();
        track.duration = None;
        assert!(recording(&playlist, &track).is_none());
    }
}
