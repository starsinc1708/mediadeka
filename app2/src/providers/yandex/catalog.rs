use std::{
    collections::{BTreeSet, HashSet},
    sync::atomic::AtomicBool,
};

use chrono::DateTime;
use serde_json::Value;
use url::form_urlencoded::Serializer;

use crate::{
    model::{
        ArtistCredit, ArtistDetails, ArtistReleaseMetadata, ArtistReleaseProgress, Media,
        MusicPage, ObjectKind, ObjectRef, PlaylistTrack, ReleaseDetails, ReleaseKind,
        musicbrainz_artist_from_url,
    },
    providers::{Credentials, HomeItem, ProviderError, catalog, transport::*},
};

use super::{
    API, PROVIDER, get,
    landing::{cover, valid_uuid},
    numeric_id, playlists,
};

mod tag;

const ARTIST_RELEASE_PAGE_SIZE: usize = 100;
const ARTIST_RELEASE_MAX_PAGES: usize = 3;

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let id = &reference.id;
    if reference.kind == ObjectKind::Collection {
        return tag::read(reference, credentials, cancelled);
    }
    let path = match reference.kind {
        ObjectKind::Track if playlists::valid_track_id(id) => format!("/tracks/{id}"),
        ObjectKind::Album if digits(id) => format!("/albums/{id}/with-tracks"),
        ObjectKind::Artist if digits(id) => format!("/artists/{id}/brief-info"),
        _ => return Err(catalog::invalid_id(PROVIDER)),
    };
    let response = request(&agent(), &path, credentials, Some(cancelled))?;
    check_cancelled(cancelled)?;
    let result = &response["result"];
    let mut page = match reference.kind {
        ObjectKind::Track => track(&result[0], Some(id)),
        ObjectKind::Album => album(result),
        ObjectKind::Artist => artist(&result["artist"]),
        ObjectKind::Playlist | ObjectKind::Collection | ObjectKind::Station => None,
    }
    .filter(|page| same_id(reference, &page.reference))
    .ok_or_else(|| invalid_response(PROVIDER))?;
    if reference.kind == ObjectKind::Artist {
        let artist_row = &result["artist"];
        let profile_urls = artist_row["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| link["href"].as_str().or_else(|| link["url"].as_str()));
        let details = ArtistDetails {
            monthly_listeners: result["stats"]["lastMonthListeners"].as_u64(),
            biography: field(&artist_row["description"], "text"),
            genres: artist_row["genres"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row.as_str().map(str::to_owned))
                .collect(),
            identity_ids: profile_urls
                .clone()
                .filter_map(musicbrainz_artist_from_url)
                .collect(),
            profile_links: profile_urls
                .filter_map(ObjectRef::from_url)
                .filter(|reference| {
                    reference.kind == ObjectKind::Artist && reference.provider != PROVIDER
                })
                .collect(),
            related: ArtistDetails::related_preview(
                reference,
                result["similarArtists"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(artist)
                    .map(|artist| HomeItem {
                        id: format!("artist:{}", artist.reference.id),
                        title: artist.title,
                        subtitle: String::new(),
                        url: artist.url,
                        artwork: artist.artwork,
                    }),
            ),
            ..Default::default()
        };
        page.artist_details = Some(details);
        add_artist_releases(&mut page, result["albums"].as_array().into_iter().flatten());
        page.tracks = tracks(result["popularTracks"].as_array().into_iter().flatten());
    }
    Ok(page)
}

pub(in crate::providers) fn extend_artist_releases(
    page: &mut MusicPage,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if page.reference.kind != ObjectKind::Artist
        || page.reference.provider != PROVIDER
        || !digits(&page.reference.id)
    {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let id = page.reference.id.clone();
    let client = agent();
    read_artist_release_pages(page, cancelled, |number| {
        let path = format!(
            "/artists/{id}/direct-albums?page={number}&page-size={ARTIST_RELEASE_PAGE_SIZE}"
        );
        request(&client, &path, credentials, Some(cancelled))
    })
}

fn read_artist_release_pages(
    page: &mut MusicPage,
    cancelled: &AtomicBool,
    mut load: impl FnMut(usize) -> Result<Value, ProviderError>,
) -> Result<(), ProviderError> {
    let start = page
        .artist_details
        .as_ref()
        .and_then(|details| details.release_progress.as_ref())
        .map_or(0, |progress| progress.next_page);
    for number in start..start.saturating_add(ARTIST_RELEASE_MAX_PAGES) {
        check_cancelled(cancelled)?;
        let response = load(number)?;
        check_cancelled(cancelled)?;
        let result = &response["result"];
        let releases = result["albums"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        let pager = &result["pager"];
        if (!pager.is_object() && !pager.is_null())
            || pager_integer(&pager["page"])?.is_some_and(|actual| actual != number)
        {
            return Err(invalid_response(PROVIDER));
        }
        let progress = page
            .artist_details
            .as_ref()
            .and_then(|details| details.release_progress.as_ref());
        let saved_total = progress.and_then(|progress| progress.total);
        let reported_size = pager_integer(&pager["perPage"])?;
        let saved_size = progress.and_then(|progress| progress.page_size);
        let page_size = reported_size
            .or(saved_size)
            .unwrap_or(ARTIST_RELEASE_PAGE_SIZE);
        if page_size == 0
            || releases.len() > page_size
            || reported_size
                .zip(saved_size)
                .is_some_and(|(new, saved)| new != saved)
        {
            return Err(invalid_response(PROVIDER));
        }
        let total = pager_integer(&pager["total"])?;
        if total
            .zip(saved_total)
            .is_some_and(|(new, saved)| new != saved)
        {
            return Err(invalid_response(PROVIDER));
        }
        let mut ids = BTreeSet::new();
        for release in releases {
            let id = numeric_id(&release["id"])
                .and_then(|id| id.parse::<u64>().ok())
                .ok_or_else(|| invalid_response(PROVIDER))?;
            if field(release, "title").is_none()
                || progress.is_some_and(|progress| progress.seen.contains(&id))
                || !ids.insert(id)
            {
                return Err(invalid_response(PROVIDER));
            }
        }
        let total = total.or(saved_total);
        let received = progress.map_or(0, |progress| progress.seen.len()) + ids.len();
        let end = total.map_or(ids.len() < page_size, |total| received == total);
        if total.is_some_and(|total| received > total) || (ids.is_empty() && !end) {
            return Err(invalid_response(PROVIDER));
        }
        add_artist_releases(page, releases.iter());
        let details = page
            .artist_details
            .get_or_insert_with(ArtistDetails::default);
        let progress = details
            .release_progress
            .get_or_insert_with(ArtistReleaseProgress::default);
        progress.next_page = number + 1;
        progress.total = total;
        progress.page_size = reported_size.or(saved_size);
        details.releases_extended = end;
        if end {
            progress.seen.clear();
            break;
        }
        progress.seen.append(&mut ids);
    }
    Ok(())
}

fn pager_integer(value: &Value) -> Result<Option<usize>, ProviderError> {
    if value.is_null() {
        return Ok(None);
    }
    numeric_id(value)
        .and_then(|value| value.parse().ok())
        .map(Some)
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(in crate::providers) fn can_continue_artist_releases(
    previous: &MusicPage,
    latest: &MusicPage,
) -> bool {
    let start = previous
        .artist_details
        .as_ref()
        .and_then(|details| details.release_progress.as_ref())
        .map_or(0, |progress| progress.next_page);
    latest.artist_details.as_ref().is_some_and(|details| {
        !details.releases_extended
            && details.release_progress.as_ref().is_some_and(|progress| {
                progress.next_page >= start.saturating_add(ARTIST_RELEASE_MAX_PAGES)
            })
    })
}

fn add_artist_releases<'a>(page: &mut MusicPage, values: impl Iterator<Item = &'a Value>) {
    let details = page
        .artist_details
        .get_or_insert_with(ArtistDetails::default);
    let mut seen = page
        .releases
        .iter()
        .map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    page.releases.extend(values.filter_map(|row| {
        let mut release = album(row)?;
        let release_details = release.release_details.take().unwrap_or_default();
        let kind = release_details.kind;
        let metadata = ArtistReleaseMetadata {
            kind,
            date: release_details.date,
            barcode: release.barcode.clone(),
            version: release.version.clone(),
            ..Default::default()
        };
        let item = release_item(release, kind);
        if let Some(kind) = kind {
            details
                .release_is_single
                .insert(item.id.clone(), kind == ReleaseKind::Single);
        }
        if let Some(earlier) = details.release_metadata.get_mut(&item.id) {
            earlier.kind = metadata.kind.or(earlier.kind);
            earlier.date = earlier
                .date
                .take()
                .into_iter()
                .chain(metadata.date)
                .max_by_key(String::len);
            earlier.barcode = metadata.barcode.or_else(|| earlier.barcode.take());
            earlier.version = metadata.version.or_else(|| earlier.version.take());
        } else {
            details.release_metadata.insert(item.id.clone(), metadata);
        }
        seen.insert(item.id.clone()).then_some(item)
    }));
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    let (entity, collection) = match kind {
        ObjectKind::Track => ("track", "tracks"),
        ObjectKind::Album => ("album", "albums"),
        ObjectKind::Artist => ("artist", "artists"),
        ObjectKind::Playlist => ("playlist", "playlists"),
        ObjectKind::Collection | ObjectKind::Station => return Err(catalog::invalid_id(PROVIDER)),
    };
    let params = Serializer::new(String::new())
        .append_pair("text", query)
        .append_pair("type", entity)
        .append_pair("page", "0")
        .finish();
    let result = request(
        &agent(),
        &format!("/search?{params}"),
        Some(credentials),
        Some(cancelled),
    )?;
    check_cancelled(cancelled)?;
    let group = &result["result"][collection];
    if group.is_null() && result["result"].is_object() {
        return Ok(Vec::new());
    }
    Ok(group["results"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?
        .iter()
        .filter_map(|item| match kind {
            ObjectKind::Track => track(item, None),
            ObjectKind::Album => album(item),
            ObjectKind::Artist => artist(item),
            ObjectKind::Playlist => playlist(item),
            ObjectKind::Collection | ObjectKind::Station => None,
        })
        .take(catalog::SEARCH_LIMIT)
        .collect())
}

fn request(
    agent: &ureq::Agent,
    path: &str,
    credentials: Option<&Credentials>,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, ProviderError> {
    match credentials {
        Some(Credentials::YandexMusic { access_token, .. }) => {
            get(agent, path, access_token, cancelled)
        }
        None => fetch(PROVIDER, cancelled, || {
            agent.get(&format!("{API}{path}")).call()
        }),
        _ => Err(catalog::missing_access(PROVIDER)),
    }
}

fn same_id(requested: &ObjectRef, found: &ObjectRef) -> bool {
    if requested.kind == ObjectKind::Track && !requested.id.contains(':') {
        return found.id.split(':').next() == Some(requested.id.as_str());
    }
    requested == found
}

fn digits(id: &str) -> bool {
    !id.contains(':') && playlists::valid_track_id(id)
}

fn page(id: String, kind: ObjectKind, title: String) -> MusicPage {
    let reference = ObjectRef {
        provider: PROVIDER,
        kind,
        id,
    };
    let url = reference.url();
    let mut page = MusicPage::new(reference, title);
    page.url = url;
    page
}

fn track(value: &Value, requested_id: Option<&str>) -> Option<MusicPage> {
    let track_id = numeric_id(&value["id"])?;
    let album_id = requested_id.and_then(|id| id.split_once(':').map(|(_, album)| album));
    let mut albums = value["albums"].as_array().into_iter().flatten();
    let album = match album_id {
        Some(id) => albums.find(|album| numeric_id(&album["id"]).as_deref() == Some(id)),
        None => albums.next(),
    };
    let id = album
        .and_then(|album| numeric_id(&album["id"]))
        .map_or_else(|| track_id.clone(), |album| format!("{track_id}:{album}"));
    let mut page = page(id, ObjectKind::Track, field(value, "title")?);
    page.artwork = cover(value).or_else(|| album.and_then(cover));
    page.album = album.and_then(|album| field(album, "title"));
    page.album_ref = album
        .and_then(|album| numeric_id(&album["id"]))
        .and_then(|id| ObjectRef::native(PROVIDER, ObjectKind::Album, id));
    page.year = album.and_then(year);
    page.duration = value["durationMs"]
        .as_u64()
        .and_then(|ms| ms.try_into().ok());
    page.version = field(value, "version");
    let label = value["contentWarning"].as_str();
    let explicit = value["explicit"].as_bool().filter(|explicit| {
        *explicit
            || requested_id.is_some()
            || label.is_some_and(|label| label.eq_ignore_ascii_case("explicit"))
    });
    page.content_version = Some(crate::model::ContentVersion::from_declarations(
        explicit, label,
    ));
    page.isrc = field(value, "isrc");
    let mut row = playlists::track(value, 0);
    page.artists.clone_from(&row.artists);
    page.artist_credits.clone_from(&row.artist_credits);
    row.album.clone_from(&page.album);
    row.album_ref.clone_from(&page.album_ref);
    if row.id != page.reference.id {
        row.id.clone_from(&page.reference.id);
        if let Some(Media::Provider { id, .. }) = &mut row.media {
            id.clone_from(&page.reference.id);
        }
    }
    page.tracks.push(row);
    Some(page)
}

pub(super) fn album(value: &Value) -> Option<MusicPage> {
    if value["metaType"]
        .as_str()
        .is_some_and(|kind| kind != "music")
    {
        return None;
    }
    let mut page = page(
        numeric_id(&value["id"])?,
        ObjectKind::Album,
        field(value, "title")?,
    );
    page.artist_credits = artist_credits(value).collect();
    page.artists = page
        .artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    page.artwork = cover(value);
    page.year = year(value);
    page.version = field(value, "version");
    page.barcode = field(value, "upc").or_else(|| field(value, "ean"));
    let volumes = value["volumes"].as_array();
    page.tracks = tracks(
        volumes
            .into_iter()
            .flatten()
            .flat_map(|disc| disc.as_array().into_iter().flatten()),
    );
    let kind = release_kind(value);
    page.single = kind == Some(ReleaseKind::Single);
    let labels = value["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|label| field(label, "name"))
        .collect::<Vec<_>>();
    page.release_details = Some(ReleaseDetails {
        kind,
        date: field(value, "releaseDate")
            .and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
            .map(|date| date.date_naive().to_string())
            .or_else(|| page.year.map(|year| year.to_string())),
        label: (!labels.is_empty()).then(|| labels.join(", ")),
        genres: field(value, "genre").into_iter().collect(),
        disc_lengths: volumes
            .filter(|volumes| volumes.len() > 1)
            .and_then(|volumes| {
                volumes
                    .iter()
                    .map(|disc| disc.as_array().map(Vec::len))
                    .collect::<Option<Vec<_>>>()
            })
            .unwrap_or_default(),
        track_count: value["trackCount"]
            .as_u64()
            .and_then(|count| count.try_into().ok())
            .or_else(|| volumes.map(|_| page.tracks.len())),
        ..Default::default()
    });
    bind_album_tracks(&mut page);
    Some(page)
}

pub(in crate::providers) fn restore_cached_page(page: &mut MusicPage) {
    match page.reference.kind {
        ObjectKind::Album => bind_album_tracks(page),
        ObjectKind::Artist
            if page.releases.len() >= ARTIST_RELEASE_PAGE_SIZE * ARTIST_RELEASE_MAX_PAGES =>
        {
            if let Some(details) = &mut page.artist_details
                && details.release_progress.is_none()
            {
                details.releases_extended = false;
            }
        }
        _ => {}
    }
}

fn bind_album_tracks(page: &mut MusicPage) {
    let album = &page.reference;
    for row in &mut page.tracks {
        row.album_ref = Some(album.clone());
        row.album = Some(page.title.clone());
        if let Some(id) = album_track_id(&row.id, &album.id) {
            row.id = id;
        }
        if let Some(Media::Provider {
            provider: PROVIDER,
            id,
        }) = &mut row.media
            && let Some(bound) = album_track_id(id, &album.id)
        {
            *id = bound;
        }
    }
}

fn album_track_id(id: &str, album: &str) -> Option<String> {
    let track = id.split_once(':').map_or(id, |(track, _)| track);
    digits(track).then(|| format!("{track}:{album}"))
}

pub(super) fn artist(value: &Value) -> Option<MusicPage> {
    let mut page = page(
        numeric_id(&value["id"])?,
        ObjectKind::Artist,
        field(value, "name")?,
    );
    page.artwork = cover(value);
    Some(page)
}

fn playlist(value: &Value) -> Option<MusicPage> {
    let id = field(value, "playlistUuid")
        .filter(|id| valid_uuid(id))
        .or_else(|| user_playlist_id(value))?;
    let mut page = page(id, ObjectKind::Playlist, field(value, "title")?);
    page.artwork = cover(value);
    page.artists = field(&value["owner"], "name").into_iter().collect();
    Some(page)
}

fn user_playlist_id(value: &Value) -> Option<String> {
    let owner = numeric_id(&value["uid"]).or_else(|| numeric_id(&value["owner"]["uid"]))?;
    let kind = numeric_id(&value["kind"])?;
    Some(format!("{owner}:{kind}"))
}

fn year(value: &Value) -> Option<u32> {
    value["year"].as_u64()?.try_into().ok()
}

pub(super) fn artist_credits(value: &Value) -> impl Iterator<Item = ArtistCredit> {
    value["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| {
            let name = field(artist, "name")?;
            Some(ArtistCredit::from_catalog(
                name,
                PROVIDER,
                numeric_id(&artist["id"]),
            ))
        })
}

fn tracks<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<PlaylistTrack> {
    values
        .enumerate()
        .map(|(position, entry)| playlists::track(entry, position))
        .collect()
}

fn release_kind(value: &Value) -> Option<ReleaseKind> {
    [&value["albumType"], &value["type"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find_map(|kind| match kind.to_ascii_lowercase().as_str() {
            "album" | "compilation" | "live" => Some(ReleaseKind::Album),
            "single" => Some(ReleaseKind::Single),
            "ep" => Some(ReleaseKind::Ep),
            _ => None,
        })
}

fn release_item(page: MusicPage, kind: Option<ReleaseKind>) -> HomeItem {
    let format = match kind {
        Some(ReleaseKind::Album) => "Альбом",
        Some(ReleaseKind::Single) => "Сингл",
        Some(ReleaseKind::Ep) => "EP",
        None => "",
    };
    HomeItem {
        id: format!("album:{}", page.reference.id),
        title: page.title,
        subtitle: match (page.year, kind) {
            (Some(year), Some(_)) => format!("{year} · {format}"),
            (Some(year), None) => year.to_string(),
            (None, _) => format.to_owned(),
        },
        artwork: page.artwork,
        url: page.url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_releases_preserve_ep_edition_and_prefer_the_most_precise_date() {
        let mut page = MusicPage::new(
            ObjectRef::native(PROVIDER, ObjectKind::Artist, "15".into()).unwrap(),
            "Artist".into(),
        );
        let preview = serde_json::json!({"id": 70, "title": "Edition", "albumType": "ep",
            "version": "Deluxe", "releaseDate": "2024-02-03T04:00:00+04:00", "year": 2024});
        let direct = serde_json::json!({"id": 70, "title": "Edition", "year": 2024});
        add_artist_releases(&mut page, [&preview, &direct].into_iter());
        assert_eq!(page.releases.len(), 1);
        let metadata = &page.artist_details.unwrap().release_metadata["album:70"];
        assert_eq!(metadata.kind, Some(ReleaseKind::Ep));
        assert_eq!(metadata.version.as_deref(), Some("Deluxe"));
        assert_eq!(metadata.date.as_deref(), Some("2024-02-03"));
    }

    #[test]
    fn artist_discography_resumes_after_300_releases_without_skipping_an_empty_page() {
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, "15".into()).unwrap();
        let cancelled = AtomicBool::new(false);
        let mut page = MusicPage::new(reference, "Artist".into());
        let preview = page.clone();
        let mut requested = Vec::new();
        let mut load = |number, count| {
            requested.push(number);
            let albums = (0..count)
                .map(|index| serde_json::json!({"id": 10 + number * 100 + index, "title": "Edition"}))
                .collect::<Vec<_>>();
            Ok(serde_json::json!({"result": {
                "albums": albums, "pager": {"page": number, "total": 301}
            }}))
        };
        read_artist_release_pages(&mut page, &cancelled, |number| load(number, 100)).unwrap();
        assert_eq!(page.releases.len(), 300);
        assert!(!page.artist_details.as_ref().unwrap().releases_extended);
        assert!(can_continue_artist_releases(&preview, &page));
        assert!(
            read_artist_release_pages(&mut page, &cancelled, |number| load(number, 0)).is_err()
        );
        assert!(!page.artist_details.as_ref().unwrap().releases_extended);
        read_artist_release_pages(&mut page, &cancelled, |number| load(number, 1)).unwrap();
        assert_eq!(requested, [0, 1, 2, 3, 3]);
        assert_eq!(page.releases.len(), 301);
        assert_eq!(page.releases.last().unwrap().id, "album:310");
        assert!(!can_continue_artist_releases(&preview, &page));
        assert!(page.artist_details.unwrap().releases_extended);
    }

    #[test]
    fn artist_discography_checks_string_total_and_rejects_repeated_string_page() {
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, "15".into()).unwrap();
        let cancelled = AtomicBool::new(false);
        let mut page = MusicPage::new(reference, "Artist".into());
        let albums = (1..=50)
            .map(|id| serde_json::json!({"id": id, "title": "Edition"}))
            .collect::<Vec<_>>();
        let response = serde_json::json!({"result": {
            "albums": albums, "pager": {"page": "0", "total": "301"}
        }});
        let mut requested = Vec::new();
        let repeated = read_artist_release_pages(&mut page, &cancelled, |number| {
            requested.push(number);
            Ok(response.clone())
        });
        assert!(repeated.is_err());
        assert_eq!(requested, [0, 1]);
        assert_eq!(page.releases.len(), 50);
        let details = page.artist_details.as_ref().unwrap();
        assert!(!details.releases_extended);
        assert_eq!(details.release_progress.as_ref().unwrap().next_page, 1);
        let mut malformed = response.clone();
        malformed["result"]["pager"] = serde_json::json!({"page": "1", "total": "x"});
        assert!(
            read_artist_release_pages(&mut page, &cancelled, |_| Ok(malformed.clone())).is_err()
        );
        let mut duplicated = response;
        duplicated["result"]["pager"]["page"] = serde_json::json!("1");
        assert!(
            read_artist_release_pages(&mut page, &cancelled, |_| Ok(duplicated.clone())).is_err()
        );
        let malformed_release = serde_json::json!({"result": {
            "albums": [{"id": 51, "title": "New edition"}, {"id": 52}],
            "pager": {"page": 1, "total": 301}
        }});
        assert!(
            read_artist_release_pages(&mut page, &cancelled, |_| Ok(malformed_release.clone()))
                .is_err()
        );
        assert_eq!(page.releases.len(), 50);
        let details = page.artist_details.unwrap();
        assert!(!details.releases_extended);
        assert_eq!(details.release_progress.unwrap().seen.len(), 50);
    }

    #[test]
    fn artist_discography_uses_the_reported_page_size_when_total_is_absent() {
        let cancelled = AtomicBool::new(false);
        for repeat in [false, true] {
            let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, "15".into()).unwrap();
            let mut page = MusicPage::new(reference, "Artist".into());
            let mut requested = Vec::new();
            let result = read_artist_release_pages(&mut page, &cancelled, |number| {
                requested.push(number);
                let ids = if number == 0 || repeat {
                    1..=50
                } else {
                    51..=54
                };
                let albums = ids
                    .map(|id| serde_json::json!({"id": id, "title": "Edition"}))
                    .collect::<Vec<_>>();
                let mut pager = serde_json::json!({"page": number});
                if number == 0 {
                    pager["perPage"] = serde_json::json!("50");
                }
                Ok(serde_json::json!({"result": {"albums": albums, "pager": pager}}))
            });
            assert_eq!(requested, [0, 1]);
            assert_eq!(result.is_err(), repeat);
            assert_eq!(page.releases.len(), if repeat { 50 } else { 54 });
            assert_eq!(page.artist_details.unwrap().releases_extended, !repeat);
        }
    }

    #[test]
    fn yandex_release_details_keep_source_date_labels_genre_and_count() {
        let row = serde_json::json!({
            "id": 70, "title": "Edition", "albumType": "Ep", "version": "Deluxe",
            "releaseDate": "2024-02-03T04:00:00+04:00", "year": 2024,
            "labels": [{"id": 1, "name": "First label"}, {"id": 2, "name": "Second label"}],
            "genre": "jazz", "trackCount": 4
        });
        let page = album(&row).unwrap();
        assert_eq!(page.reference.id, "70");
        assert_eq!(page.version.as_deref(), Some("Deluxe"));
        assert!(!page.single);
        let details = page.release_details.unwrap();
        assert_eq!(details.kind, Some(ReleaseKind::Ep));
        assert_eq!(details.date.as_deref(), Some("2024-02-03"));
        assert_eq!(details.label.as_deref(), Some("First label, Second label"));
        assert_eq!(details.genres, ["jazz"]);
        assert_eq!(details.track_count, Some(4));
    }

    #[test]
    fn yandex_album_tracks_keep_the_opened_edition_and_volume_order() {
        let release = serde_json::json!({
            "id": 73, "title": "Chosen edition", "trackCount": 3,
            "volumes": [
                [
                    {"id": 20, "title": "First", "albums": [{"id": 70, "title": "Other edition"}]},
                    {"id": 10, "title": "Unavailable", "available": false, "albums": [{"id": 70}]}
                ],
                [{"id": 30, "title": "Second disc"}]
            ]
        });
        let page = album(&release).unwrap();
        assert_eq!(page.release_details.as_ref().unwrap().disc_lengths, [2, 1]);
        let ids: Vec<_> = page.tracks.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["20:73", "10:73", "30:73"]);
        assert!(page.tracks.iter().all(|row| {
            row.album_ref.as_ref() == Some(&page.reference)
                && row.album.as_deref() == Some("Chosen edition")
        }));
        assert_eq!(
            page.tracks[0].media,
            Some(Media::Provider {
                provider: PROVIDER,
                id: "20:73".into(),
            })
        );
        assert!(page.tracks[1].media.is_none());
    }

    #[test]
    fn yandex_track_links_preserve_requested_release_and_partial_artist_credits() {
        let recording = serde_json::json!({
            "id": 10,
            "title": "Recording",
            "artists": [
                {"id": 15, "name": "Lead & Band"},
                {"name": "Unlinked guest"},
                {"id": 17, "name": "Second guest"}
            ],
            "albums": [{"id": 70, "title": "First edition"}, {"id": 73, "title": "Chosen edition"}]
        });
        let page = track(&recording, Some("10:73")).unwrap();
        assert_eq!(
            page.content_version,
            Some(crate::model::ContentVersion::Unknown)
        );
        assert_eq!(page.album.as_deref(), Some("Chosen edition"));
        assert_eq!(page.album_ref.as_ref().unwrap().id, "73");
        assert_eq!(page.artist_credits[0].reference.as_ref().unwrap().id, "15");
        assert_eq!(page.artist_credits[1].name, "Unlinked guest");
        assert!(page.artist_credits[1].reference.is_none());
        assert_eq!(page.artist_credits[2].reference.as_ref().unwrap().id, "17");
        assert_eq!(page.artist_credits, page.tracks[0].artist_credits);
        assert_eq!(page.album_ref, page.tracks[0].album_ref);

        let mut rated = recording.clone();
        rated["contentWarning"] = serde_json::json!("explicit");
        let explicit = track(&rated, Some("10:73")).unwrap();
        assert_eq!(
            explicit.content_version,
            Some(crate::model::ContentVersion::Explicit)
        );
        rated["explicit"] = serde_json::json!(false);
        let conflict = track(&rated, Some("10:73")).unwrap();
        assert_eq!(
            conflict.content_version,
            Some(crate::model::ContentVersion::Unknown)
        );

        let playlist_row =
            playlists::track(&serde_json::json!({"track": recording, "albumId": 99}), 0);
        assert_eq!(playlist_row.album_ref.unwrap().id, "99");
        assert!(playlist_row.album.is_none());
    }

    #[test]
    fn yandex_search_keeps_unmarked_versions_unknown() {
        use crate::model::ContentVersion;

        let mut recording = serde_json::json!({"id": 10, "title": "Recording", "explicit": false});
        assert_eq!(
            track(&recording, None).unwrap().content_version(),
            ContentVersion::Unknown
        );

        recording["contentWarning"] = serde_json::json!("clean");
        assert_eq!(
            track(&recording, None).unwrap().content_version(),
            ContentVersion::Clean
        );

        recording["contentWarning"] = serde_json::json!("explicit");
        assert_eq!(
            track(&recording, None).unwrap().content_version(),
            ContentVersion::Unknown
        );

        recording["explicit"] = serde_json::json!(true);
        assert_eq!(
            track(&recording, None).unwrap().content_version(),
            ContentVersion::Explicit
        );
    }

    #[test]
    #[ignore = "public Yandex Music catalog"]
    fn yandex_reads_public_album_and_recording() {
        let cancelled = AtomicBool::new(false);
        let reference = |kind, id: &str| ObjectRef {
            provider: PROVIDER,
            kind,
            id: id.to_owned(),
        };
        let album = read(&reference(ObjectKind::Album, "573515"), None, &cancelled).unwrap();
        assert!(!album.title.is_empty());
        assert!(!album.tracks.is_empty());
        let details = album.release_details.as_ref().unwrap();
        assert!(details.date.is_some());
        assert!(!details.genres.is_empty());
        assert_eq!(details.track_count, Some(album.tracks.len()));
        println!(
            "Yandex Music: {}, {} tracks, date {:?}, label present: {}",
            album.title,
            album.tracks.len(),
            details.date,
            details.label.is_some()
        );
        let recording = read(&reference(ObjectKind::Track, "756442"), None, &cancelled).unwrap();
        assert_eq!(recording.title, "Rocket Man");
        assert!(recording.duration.is_some());
        let credit = recording
            .artist_credits
            .iter()
            .find(|credit| credit.reference.is_some())
            .expect("the public recording supplies at least one artist ID");
        let artist = read(credit.reference.as_ref().unwrap(), None, &cancelled).unwrap();
        assert_eq!(artist.title, credit.name);
        let release = read(recording.album_ref.as_ref().unwrap(), None, &cancelled).unwrap();
        assert_eq!(recording.album.as_deref(), Some(release.title.as_str()));
    }

    #[test]
    #[ignore = "public Yandex Music artist and direct-albums catalog"]
    fn yandex_public_artist_reads_more_than_the_preview_discography() {
        let cancelled = AtomicBool::new(false);
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, "7803".into()).unwrap();
        let mut artist = read(&reference, None, &cancelled).unwrap();
        let preview = artist.releases.len();
        extend_artist_releases(&mut artist, None, &cancelled).unwrap();
        assert!(artist.releases.len() > preview);
        assert_eq!(artist.reference, reference);
        let details = artist.artist_details.unwrap();
        assert!(details.releases_extended);
        assert!(!details.genres.is_empty());
        assert!(details.monthly_listeners.is_some());
        assert_eq!(details.release_metadata.len(), artist.releases.len());
        println!(
            "Yandex Music artist {}: {} preview releases, {} with discography",
            reference.id,
            preview,
            artist.releases.len()
        );
    }
}
