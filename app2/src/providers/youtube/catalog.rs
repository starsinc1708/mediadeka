mod discography;

use std::{collections::HashSet, sync::atomic::AtomicBool};

use serde_json::{Value, json};
use ureq::Agent;

use crate::{
    model::{
        ArtistDetails, ArtistReleaseMetadata, MusicPage, ObjectKind, ObjectRef, PlaylistTrack,
        ReleaseDetails, ReleaseKind, musicbrainz_artist_from_url,
    },
    providers::{Credentials, ErrorKind, HomeItem, Profile, ProviderError, catalog, transport::*},
};

use super::{
    ApiEndpoint, Auth, PROVIDER, account, album_ref, album_run, artist_credits, artist_endpoint,
    artist_names, browse_id, columns, complete_artist_names, feed, named, playlist,
    request_with_agent, runs, text,
};

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let id = reference.id.as_str();
    if !feed::safe_id(id) {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let client = Client::new(credentials);
    match reference.kind {
        ObjectKind::Track if id.len() == 11 => read_track(&client, reference, cancelled),
        ObjectKind::Album if id.starts_with("MPRE") => read_album(&client, reference, cancelled),
        ObjectKind::Album if id.starts_with("OLAK5uy_") => {
            let data = client.request(
                "browse",
                json!({"browseId": format!("VL{id}")}),
                None,
                cancelled,
            )?;
            let id = album_reference(&data).ok_or_else(|| invalid_response(PROVIDER))?;
            read_album(
                &client,
                &ObjectRef {
                    id,
                    ..reference.clone()
                },
                cancelled,
            )
        }
        ObjectKind::Artist if id.starts_with("UC") => read_artist(&client, reference, cancelled),
        _ => Err(catalog::invalid_id(PROVIDER)),
    }
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    profile: &Profile,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    search_bound(
        credentials,
        profile,
        cancelled,
        |stored, profile, cancelled| {
            account::restore(stored, profile, cancelled).map(|session| session.credentials)
        },
        |verified| search_with(&Client::new(Some(verified)), kind, query, cancelled),
    )
}

fn search_bound<T>(
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
    verify: impl FnOnce(&mut Credentials, &Profile, &AtomicBool) -> Result<Credentials, ProviderError>,
    read: impl FnOnce(&Credentials) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    check_cancelled(cancelled)?;
    let verified = verify(&mut credentials.clone(), profile, cancelled)?;
    check_cancelled(cancelled)?;
    read(&verified)
}

fn search_with(
    client: &Client<'_>,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    // The WEB_REMIX filters select song, album, artist and playlist shelves.
    let params = match kind {
        ObjectKind::Track => "EgWKAQIIAQ%3D%3D",
        ObjectKind::Album => "EgWKAQIYAQ%3D%3D",
        ObjectKind::Artist => "EgWKAQIgAQ%3D%3D",
        ObjectKind::Playlist => "EgWKAQIoAQ%3D%3D",
        ObjectKind::Collection | ObjectKind::Station => return Err(catalog::invalid_id(PROVIDER)),
    };
    let data = client.request(
        "search",
        json!({"query": query, "params": params}),
        None,
        cancelled,
    )?;
    let mut shelves = Vec::new();
    named(&data, "musicShelfRenderer", &mut shelves);
    let mut seen = HashSet::new();
    Ok(shelves
        .into_iter()
        .flat_map(|shelf| shelf["contents"].as_array().into_iter().flatten())
        .filter_map(|row| search_entry(row, kind))
        .filter(|page| seen.insert(page.reference.id.clone()))
        .take(catalog::SEARCH_LIMIT)
        .collect())
}

pub(super) struct Client<'a> {
    agent: Agent,
    auth: Option<Auth<'a>>,
}

impl<'a> Client<'a> {
    pub(super) fn new(credentials: Option<&'a Credentials>) -> Self {
        Self {
            agent: agent(),
            auth: credentials.map(Auth::from_credentials),
        }
    }

    pub(super) fn request<'b>(
        &self,
        endpoint: impl Into<ApiEndpoint<'b>>,
        mut body: Value,
        visitor: Option<&str>,
        cancelled: &AtomicBool,
    ) -> Result<Value, ProviderError> {
        check_cancelled(cancelled)?;
        let region = crate::model::region();
        if region != "ZZ" {
            body["context"]["client"]["gl"] = region.into();
        }
        let value = request_with_agent(
            &self.agent,
            false,
            endpoint,
            body,
            self.auth,
            visitor,
            None,
            Some(cancelled),
        )?;
        check_cancelled(cancelled)?;
        playlist::check_access(self.auth, &value)?;
        Ok(value)
    }
}

fn read_album(
    client: &Client<'_>,
    reference: &ObjectRef,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let data = client.request("browse", json!({"browseId": reference.id}), None, cancelled)?;
    let (header, title) = header(
        &data,
        &["musicResponsiveHeaderRenderer", "musicDetailHeaderRenderer"],
    )
    .ok_or_else(|| invalid_response(PROVIDER))?;
    let mut page = MusicPage::new(reference.clone(), title);
    page.artist_credits = artist_credits(&header["straplineTextOne"]).collect();
    if page.artist_credits.is_empty() {
        page.artist_credits = artist_credits(&header["subtitle"]).collect();
    }
    page.artists = artist_names(&page.artist_credits);
    let artists = complete_artist_names(&page.artist_credits).unwrap_or_default();
    page.artwork = playlist::artwork(header);
    let mut details = release_subtitle(&header["subtitle"]);
    page.year = details.date.as_deref().and_then(|year| year.parse().ok());
    page.single = details.kind == Some(ReleaseKind::Single);
    let visitor = field(&data["responseContext"], "visitorData");
    page.tracks = playlist::load_tracks(data, cancelled, |token| {
        client.request(
            "browse",
            json!({"continuation": token}),
            visitor.as_deref(),
            cancelled,
        )
    })?;
    // Album browse omits artists on tracks credited to the release artist.
    let credit = page.artists.join(", ");
    for track in &mut page.tracks {
        if track.artist.is_empty() {
            track.artist.clone_from(&credit);
            track.artists.clone_from(&artists);
            track.artist_credits.clone_from(&page.artist_credits);
        }
        track.album = Some(page.title.clone());
        track.album_ref = Some(page.reference.clone());
    }
    details.track_count = (!page.tracks.is_empty()).then_some(page.tracks.len());
    page.release_details = Some(details);
    Ok(page)
}

fn read_artist(
    client: &Client<'_>,
    reference: &ObjectRef,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let data = client.request("browse", json!({"browseId": reference.id}), None, cancelled)?;
    let (header, title) = header(
        &data,
        &[
            "musicImmersiveHeaderRenderer",
            "musicVisualHeaderRenderer",
            "musicResponsiveHeaderRenderer",
        ],
    )
    .ok_or_else(|| invalid_response(PROVIDER))?;
    let mut page = MusicPage::new(reference.clone(), title);
    page.artwork = playlist::artwork(header);
    let mut shelves = Vec::new();
    named(&data, "musicCarouselShelfRenderer", &mut shelves);
    let mut details = artist_details(header, &shelves, reference);
    let visitor = field(&data["responseContext"], "visitorData");
    let releases = discography::read(&shelves, &reference.id, cancelled, |endpoint, body| {
        client.request(endpoint, body, visitor.as_deref(), cancelled)
    })?;
    for (card, metadata) in releases {
        if let Some(kind) = metadata.kind {
            details
                .release_is_single
                .insert(card.id.clone(), kind == ReleaseKind::Single);
        }
        details.release_metadata.insert(card.id.clone(), metadata);
        page.releases.push(card);
    }
    page.artist_details = Some(details);
    let mut songs = Vec::new();
    named(&data, "musicShelfRenderer", &mut songs);
    if let Some(shelf) = songs.first() {
        page.tracks = shelf["contents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row.get("musicResponsiveListItemRenderer"))
            .enumerate()
            .map(|(position, row)| playlist::track(row, position))
            .filter(|row| !row.id.starts_with("missing:"))
            .collect();
    }
    Ok(page)
}

fn artist_details(header: &Value, shelves: &[&Value], reference: &ObjectRef) -> ArtistDetails {
    let related = shelves
        .iter()
        .filter(|shelf| {
            let title = text(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]);
            matches!(
                title.as_deref(),
                Some("Похожие исполнители" | "Fans might also like")
            )
        })
        .flat_map(|shelf| shelf["contents"].as_array().into_iter().flatten())
        .filter_map(|row| {
            let renderer = row
                .get("musicTwoRowItemRenderer")
                .or_else(|| row.get("musicResponsiveListItemRenderer"))?;
            artist_endpoint(&renderer["navigationEndpoint"]["browseEndpoint"])?;
            feed::home_item(row, "Исполнитель")
        });
    let mut endpoints = Vec::new();
    named(&header["links"], "urlEndpoint", &mut endpoints);
    named(&header["externalLinks"], "urlEndpoint", &mut endpoints);
    let urls = endpoints.into_iter().filter_map(|row| row["url"].as_str());
    ArtistDetails {
        biography: text(&header["description"]),
        monthly_listeners_caption: text(&header["monthlyListenerCount"]),
        identity_ids: urls
            .clone()
            .filter_map(musicbrainz_artist_from_url)
            .collect(),
        profile_links: urls
            .filter_map(ObjectRef::from_url)
            .filter(|reference| {
                reference.kind == ObjectKind::Artist && reference.provider != PROVIDER
            })
            .collect(),
        related: ArtistDetails::related_preview(reference, related),
        ..Default::default()
    }
}

fn release_label(label: &str) -> Option<ReleaseKind> {
    match label.trim().to_lowercase().as_str() {
        "album" | "albums" | "альбом" | "альбомы" => Some(ReleaseKind::Album),
        "single" | "singles" | "сингл" | "синглы" => Some(ReleaseKind::Single),
        "ep" | "eps" | "мини-альбом" | "мини-альбомы" => Some(ReleaseKind::Ep),
        _ => None,
    }
}

fn release_metadata(subtitle: &str, shelf_kind: Option<ReleaseKind>) -> ArtistReleaseMetadata {
    let labels = subtitle.split(['·', '•', '‧']).map(str::trim);
    ArtistReleaseMetadata {
        kind: labels.clone().find_map(release_label).or(shelf_kind),
        date: labels
            .filter_map(|label| label.parse::<u32>().ok())
            .find(|year| (1800..=2100).contains(year))
            .map(|year| year.to_string()),
        ..Default::default()
    }
}

fn release_subtitle(value: &Value) -> ReleaseDetails {
    let label = if value["runs"].is_array() {
        runs(value)
            .filter(|run| run["navigationEndpoint"].is_null())
            .filter_map(|run| run["text"].as_str())
            .collect()
    } else {
        text(value).unwrap_or_default()
    };
    let metadata = release_metadata(&label, None);
    ReleaseDetails {
        kind: metadata.kind,
        date: metadata.date,
        ..Default::default()
    }
}

fn read_track(
    client: &Client<'_>,
    reference: &ObjectRef,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let data = client.request("next", json!({"videoId": reference.id}), None, cancelled)?;
    let mut rows = Vec::new();
    named(&data, "playlistPanelVideoRenderer", &mut rows);
    let row = rows
        .into_iter()
        .find(|row| row["videoId"].as_str() == Some(reference.id.as_str()))
        .ok_or_else(|| {
            ProviderError::new(
                ErrorKind::Unavailable,
                crate::tr!("provider.youtube.catalog-item-unavailable"),
            )
        })?;
    let subtitle = &row["longBylineText"];
    let mut page = MusicPage::new(
        reference.clone(),
        text(&row["title"]).ok_or_else(|| invalid_response(PROVIDER))?,
    );
    page.artist_credits = artist_credits(subtitle).collect();
    page.artists = artist_names(&page.artist_credits);
    let album = album_run(subtitle);
    page.album = album.and_then(|run| field(run, "text"));
    page.album_ref = album.and_then(album_ref);
    page.year = year(subtitle);
    page.artwork = artwork_from_images(PROVIDER, &row["thumbnail"]["thumbnails"]);
    page.duration = text(&row["lengthText"])
        .as_deref()
        .and_then(playlist::duration_seconds)
        .and_then(|seconds| seconds.checked_mul(1000));
    page.tracks.push(PlaylistTrack {
        id: reference.id.clone(),
        title: page.title.clone(),
        artist: page.artists.join(", "),
        artists: complete_artist_names(&page.artist_credits).unwrap_or_default(),
        artist_credits: page.artist_credits.clone(),
        album_ref: page.album_ref.clone(),
        album: page.album.clone(),
        artwork: page.artwork.clone(),
        added: None,
        duration: page.duration.map(|ms| ms / 1000),
        media: None,
    });
    Ok(page)
}

fn album_reference(data: &Value) -> Option<String> {
    let mut shelves = Vec::new();
    named(data, "musicPlaylistShelfRenderer", &mut shelves);
    let mut albums = shelves
        .iter()
        .flat_map(|shelf| shelf["contents"].as_array().into_iter().flatten())
        .filter_map(|row| row.get("musicResponsiveListItemRenderer"))
        .flat_map(|row| columns(row).filter_map(album_run))
        .filter_map(browse_id);
    let first = albums.next()?;
    albums.all(|id| id == first).then(|| first.to_owned())
}

fn header<'a>(root: &'a Value, kinds: &[&str]) -> Option<(&'a Value, String)> {
    let mut headers = Vec::new();
    for kind in kinds {
        named(root, kind, &mut headers);
    }
    headers
        .into_iter()
        .find_map(|node| Some((node, text(&node["title"])?)))
}

fn search_entry(entry: &Value, kind: ObjectKind) -> Option<MusicPage> {
    let HomeItem {
        id, title, artwork, ..
    } = feed::home_item(entry, "")?;
    let matched = match kind {
        ObjectKind::Artist => id.strip_prefix("browse:").filter(|id| id.starts_with("UC")),
        ObjectKind::Album => id
            .strip_prefix("browse:")
            .filter(|id| id.starts_with("MPRE")),
        ObjectKind::Track => id.strip_prefix("video:"),
        ObjectKind::Playlist => id.strip_prefix("browse:VL"),
        ObjectKind::Collection | ObjectKind::Station => None,
    }?;
    let mut page = MusicPage::new(
        ObjectRef {
            provider: PROVIDER,
            kind,
            id: matched.to_owned(),
        },
        title,
    );
    page.artwork = artwork;
    let row = &entry["musicResponsiveListItemRenderer"];
    if !row.is_null() {
        let fields = columns(row);
        page.artist_credits = fields.clone().flat_map(artist_credits).collect();
        page.artists = artist_names(&page.artist_credits);
        page.year = fields.clone().find_map(year);
        page.single = fields.clone().any(has_single_label);
        if kind == ObjectKind::Album {
            let mut metadata = ReleaseDetails::default();
            for field in fields.clone() {
                let subtitle = release_subtitle(field);
                metadata.kind = metadata.kind.or(subtitle.kind);
                metadata.date = metadata.date.or(subtitle.date);
            }
            page.single = metadata.kind == Some(ReleaseKind::Single);
            page.year = metadata.date.as_deref().and_then(|year| year.parse().ok());
            page.release_details = Some(metadata);
        }
        let album = fields.clone().find_map(album_run);
        page.album = album.and_then(|run| field(run, "text"));
        page.album_ref = album.and_then(album_ref);
        if kind == ObjectKind::Track {
            let mut track = playlist::track(row, 0);
            track.id = matched.to_owned();
            track.album.clone_from(&page.album);
            track.album_ref.clone_from(&page.album_ref);
            if !page.artists.is_empty() {
                track.artist = page.artists.join(", ");
                track.artists = complete_artist_names(&page.artist_credits).unwrap_or_default();
                track.artist_credits.clone_from(&page.artist_credits);
            }
            track.duration = track.duration.or_else(|| {
                fields
                    .flat_map(runs)
                    .filter_map(|run| run["text"].as_str())
                    .find_map(playlist::duration_seconds)
            });
            page.duration = track.duration.and_then(|seconds| seconds.checked_mul(1000));
            page.tracks.push(track);
        }
    }
    Some(page)
}

fn year(value: &Value) -> Option<u32> {
    runs(value)
        .filter_map(|run| run["text"].as_str()?.parse::<u32>().ok())
        .find(|year| (1800..=2100).contains(year))
}

fn has_single_label(value: &Value) -> bool {
    runs(value).any(|run| {
        run["text"]
            .as_str()
            .is_some_and(|label| matches!(label, "Single" | "Сингл" | "сингл"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_dispatches_only_with_the_requested_channels_verified_selector() {
        use std::{cell::Cell, sync::atomic::Ordering};

        let profile = Profile {
            id: "channel-a".into(),
            name: "Fixture".into(),
        };
        let saved = Credentials::YouTubeMusic {
            cookies: "fixture".into(),
            index: 0,
            page_id: None,
        };
        let verified = Credentials::YouTubeMusic {
            cookies: "fixture".into(),
            index: 1,
            page_id: Some("fixture-brand".into()),
        };
        let cancelled = AtomicBool::new(false);
        let calls = Cell::new(0);
        let dispatch = |credentials: &Credentials| {
            calls.set(calls.get() + 1);
            assert!(credentials == &verified);
            Ok("results for channel-a")
        };

        assert_eq!(
            search_bound(
                &saved,
                &profile,
                &cancelled,
                |stored, target, _| {
                    assert!(stored == &saved);
                    assert_eq!(target.id, "channel-a");
                    Ok(verified.clone())
                },
                dispatch
            )
            .unwrap(),
            "results for channel-a"
        );
        let missing = search_bound(
            &saved,
            &profile,
            &cancelled,
            |_, _, _| {
                Err(ProviderError::new(
                    ErrorKind::Expired,
                    "fixture channel moved",
                ))
            },
            dispatch,
        );
        assert!(matches!(missing, Err(error) if error.kind == ErrorKind::Expired));
        let aborted = search_bound(
            &saved,
            &profile,
            &cancelled,
            |_, _, flag| {
                flag.store(true, Ordering::Relaxed);
                Ok(verified.clone())
            },
            dispatch,
        );
        assert!(matches!(aborted, Err(error) if error.kind == ErrorKind::Cancelled));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn artist_release_type_and_year_follow_catalog_labels() {
        let metadata = release_metadata("EP • 2025", Some(ReleaseKind::Single));
        assert_eq!(metadata.kind, Some(ReleaseKind::Ep));
        assert_eq!(metadata.date.as_deref(), Some("2025"));
        let unknown = release_metadata("An artist • 2024", release_label("Singles & EPs"));
        assert_eq!(unknown.kind, None);
        assert_eq!(unknown.date.as_deref(), Some("2024"));
    }

    #[test]
    fn release_subtitle_uses_type_and_year_and_ignores_linked_artist_text() {
        let details = release_subtitle(&json!({"runs": [
            {"text":"EP"}, {"text":" • "},
            {"text":"1989", "navigationEndpoint":{"browseEndpoint":{"browseId":"UCArtist"}}},
            {"text":" • "}, {"text":"2026"}
        ]}));
        assert_eq!(details.kind, Some(ReleaseKind::Ep));
        assert_eq!(details.date.as_deref(), Some("2026"));
        assert_eq!(
            release_subtitle(&json!({"simpleText":"Сингл • 2025"})).kind,
            Some(ReleaseKind::Single)
        );
    }

    #[test]
    fn reads_only_typed_artists_in_the_explicit_similar_shelf() {
        let card = |id: &str, kind: &str| {
            json!({"musicTwoRowItemRenderer": {
                "title":{"runs":[{"text":"Related artist"}]},
                "navigationEndpoint":{"browseEndpoint":{
                    "browseId":id,
                    "browseEndpointContextSupportedConfigs":{
                        "browseEndpointContextMusicConfig":{"pageType":kind}
                    }
                }}
            }})
        };
        let make_shelf = |title: &str, contents: Vec<Value>| {
            json!({
                "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"simpleText":title}}},
                "contents":contents
            })
        };
        let typed = "MUSIC_PAGE_TYPE_ARTIST";
        let origin = ObjectRef::native(PROVIDER, ObjectKind::Artist, "UCOrigin".into()).unwrap();
        let unrelated = make_shelf("Где встречается", vec![card("UCWrongShelf", typed)]);
        let similar = make_shelf(
            "Похожие исполнители",
            vec![
                card("UCOrigin", typed),
                card("UCAuthor", "MUSIC_PAGE_TYPE_USER_CHANNEL"),
                card("UCOther", typed),
                card("UCOther", typed),
            ],
        );
        let caption = "55,9\u{a0}млн слушателей в месяц";
        let header = json!({"description":{"simpleText":"Biography"}, "monthlyListenerCount":{"simpleText":caption}});
        let details = artist_details(&header, &[&unrelated, &similar], &origin);
        assert_eq!(
            details
                .related
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["browse:UCOther"]
        );
        assert_eq!(details.biography.as_deref(), Some("Biography"));
        assert_eq!(details.monthly_listeners_caption.as_deref(), Some(caption));
        assert!(details.monthly_listeners.is_none());
    }

    #[test]
    #[ignore = "public YouTube Music catalog"]
    fn youtube_searches_and_reads_a_catalog_album() {
        let cancelled = AtomicBool::new(false);
        let client = Client {
            agent: agent(),
            auth: None,
        };
        let hits = search_with(
            &client,
            ObjectKind::Album,
            "Daft Punk Random Access Memories",
            &cancelled,
        )
        .unwrap();
        let first = hits
            .iter()
            .find(|page| page.title == "Random Access Memories")
            .unwrap();
        let page = read(&first.reference, None, &cancelled).unwrap();
        assert_eq!(page.title, "Random Access Memories");
        let details = page.release_details.as_ref().unwrap();
        assert_eq!(details.kind, Some(ReleaseKind::Album));
        assert_eq!(details.date.as_deref(), Some("2013"));
        assert_eq!(details.track_count, Some(page.tracks.len()));
        println!(
            "YouTube Music: {}, {} tracks, date {:?}",
            page.title,
            page.tracks.len(),
            details.date
        );
        assert!(
            page.tracks
                .iter()
                .any(|track| track.title.contains("Get Lucky"))
        );
        let alias = ObjectRef {
            id: "OLAK5uy_kNhM2yaBTOVwrcZJepB1C9P3-n5_Sfy5c".into(),
            ..first.reference.clone()
        };
        let via_alias = read(&alias, None, &cancelled).unwrap();
        assert_eq!(via_alias.reference, page.reference);
        assert_eq!(via_alias.tracks.len(), page.tracks.len());
    }

    #[test]
    #[ignore = "public YouTube Music catalog"]
    fn youtube_reads_a_catalog_recording_with_artist_credits() {
        let cancelled = AtomicBool::new(false);
        let reference = ObjectRef {
            provider: PROVIDER,
            kind: ObjectKind::Track,
            id: "4D7u5KF7SP8".into(),
        };
        let track = read(&reference, None, &cancelled).unwrap();
        assert!(track.title.contains("Get Lucky"));
        assert_eq!(
            track.artists,
            ["Daft Punk", "Pharrell Williams", "Nile Rodgers"]
        );
        assert_eq!(track.tracks[0].artists, track.artists);
        assert_eq!(track.album.as_deref(), Some("Random Access Memories"));
        assert_eq!(track.duration, Some(370_000));
        let credit = &track.artist_credits[0];
        let artist = read(credit.reference.as_ref().unwrap(), None, &cancelled).unwrap();
        assert_eq!(artist.title, credit.name);
        let album = read(track.album_ref.as_ref().unwrap(), None, &cancelled).unwrap();
        assert_eq!(track.album.as_deref(), Some(album.title.as_str()));
    }

    #[test]
    #[ignore = "public YouTube Music catalog"]
    fn youtube_artist_search_opens_discography() {
        let cancelled = AtomicBool::new(false);
        let client = Client {
            agent: agent(),
            auth: None,
        };
        let hits = search_with(&client, ObjectKind::Artist, "Daft Punk", &cancelled).unwrap();
        let hit = hits.iter().find(|page| page.title == "Daft Punk").unwrap();
        let artist = read(&hit.reference, None, &cancelled).unwrap();
        assert_eq!(artist.title, hit.title);
        assert!(!artist.releases.is_empty());
        assert!(!artist.tracks.is_empty());
    }
}
