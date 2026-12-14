use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::atomic::AtomicBool,
    time::Duration,
};

use librespot_core::{Session, SpotifyId, SpotifyUri};
use librespot_protocol::metadata::{Album, Artist, ExternalId, Track, album};
use protobuf::Message;
use serde_json::Value;
use tokio::time::{Instant, timeout, timeout_at};

use crate::{
    model::{
        ArtistCredit, ArtistDetails, ArtistReleaseMetadata, Media, MusicPage, ObjectKind,
        ObjectRef, PlaylistTrack, ReleaseDetails, ReleaseKind, musicbrainz_artist_from_url,
    },
    providers::{Credentials, ErrorKind, HomeItem, ProviderError, catalog, transport::*},
};

use super::catalog_session::detail;
use super::{PROVIDER, librespot::with_session, pathfinder, playlist};

const METADATA_TIMEOUT: Duration = Duration::from_secs(12);
const METADATA_BATCH: usize = 50;
const ARTIST_RELEASE_TIMEOUT: Duration = Duration::from_secs(5);
const ARTIST_RELEASE_GROUPS: [&str; 3] = ["albums", "singles", "compilations"];
const ALBUM_PLAY_COUNT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_ALBUM_PLAY_COUNT_PAGES: usize = 4;

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    if !valid_id(&reference.id) {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = credentials
    else {
        return Err(catalog::missing_access(PROVIDER));
    };
    with_session(client_id, saved, cancelled, async |session| {
        if reference.kind == ObjectKind::Collection {
            let collection = pathfinder::collection(session, &reference.id).await?;
            let mut page = MusicPage::new(reference.clone(), collection.title);
            page.releases = collection.items;
            return Ok(page);
        }
        let uri = uri(reference);
        let parsed = SpotifyUri::from_uri(&uri).map_err(|_| catalog::invalid_id(PROVIDER))?;
        timeout(METADATA_TIMEOUT, async {
            match reference.kind {
                ObjectKind::Track => read_track(session, reference, &parsed).await,
                ObjectKind::Album => read_album(session, reference, &parsed).await,
                ObjectKind::Artist => read_artist(session, reference, &parsed).await,
                _ => Err(catalog::invalid_id(PROVIDER)),
            }
        })
        .await
        .map_err(|_| {
            ProviderError::new(
                ErrorKind::Network,
                crate::tr!("provider.spotify.catalog-item-timeout"),
            )
        })?
    })
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    kind: ObjectKind,
    term: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = credentials
    else {
        return Err(catalog::missing_access(PROVIDER));
    };
    let key = match kind {
        ObjectKind::Track => "tracksV2",
        ObjectKind::Album => "albumsV2",
        ObjectKind::Artist => "artists",
        ObjectKind::Playlist => "playlists",
        ObjectKind::Collection | ObjectKind::Station => return Err(catalog::invalid_id(PROVIDER)),
    };
    with_session(client_id, saved, cancelled, async |session| {
        let result = pathfinder::search(session, term).await?;
        let list = &result["searchV2"][key]["items"];
        Ok(list
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?
            .iter()
            .filter_map(|entry| search_entry(entry, kind))
            .take(catalog::SEARCH_LIMIT)
            .collect())
    })
}

async fn read_track(
    session: &Session,
    reference: &ObjectRef,
    uri: &SpotifyUri,
) -> Result<MusicPage, ProviderError> {
    let bytes = session
        .spclient()
        .get_track_metadata(uri)
        .await
        .map_err(playlist::service_error)?;
    decode_track_metadata(reference, uri, &bytes)
}

pub(in crate::providers) fn decode_track_metadata(
    reference: &ObjectRef,
    uri: &SpotifyUri,
    bytes: &[u8],
) -> Result<MusicPage, ProviderError> {
    let track = Track::parse_from_bytes(bytes).map_err(|_| invalid_response(PROVIDER))?;
    let row = playlist::metadata_track(&uri.to_uri(), &track)
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let mut page = MusicPage::new(reference.clone(), row.title.clone());
    page.artists.clone_from(&row.artists);
    page.artist_credits.clone_from(&row.artist_credits);
    page.artwork = row.artwork.clone();
    page.album = row.album.clone();
    page.album_ref.clone_from(&row.album_ref);
    page.year = track
        .album
        .date
        .as_ref()
        .and_then(|date| positive(date.year()));
    page.duration = positive(track.duration());
    page.version = nonempty(track.version_title());
    page.content_version = Some(crate::model::ContentVersion::from_declarations(
        track.explicit.filter(|explicit| *explicit),
        None,
    ));
    page.isrc = external_id(&track.external_id, &["isrc"]);
    page.tracks.push(row);
    Ok(page)
}

async fn read_album(
    session: &Session,
    reference: &ObjectRef,
    uri: &SpotifyUri,
) -> Result<MusicPage, ProviderError> {
    let (mut page, counts) = tokio::try_join!(
        detail(
            "album_metadata",
            read_album_metadata(session, reference, uri)
        ),
        async {
            Ok::<_, ProviderError>(
                detail(
                    "supplemental_album_counts",
                    album_play_counts(session, reference),
                )
                .await,
            )
        },
    )?;
    set_track_play_counts(&mut page, counts);
    Ok(page)
}

async fn read_album_metadata(
    session: &Session,
    reference: &ObjectRef,
    uri: &SpotifyUri,
) -> Result<MusicPage, ProviderError> {
    let bytes = session
        .spclient()
        .get_album_metadata(uri)
        .await
        .map_err(playlist::service_error)?;
    let album = Album::parse_from_bytes(&bytes).map_err(|_| invalid_response(PROVIDER))?;
    let mut page = MusicPage::new(
        reference.clone(),
        nonempty(album.name()).ok_or_else(|| invalid_response(PROVIDER))?,
    );
    page.artist_credits = artist_credits(&album.artist).collect();
    page.artists = page
        .artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    page.artwork = album_artwork(&album);
    page.year = album_year(&album);
    page.version = nonempty(album.version_title());
    page.barcode = external_id(&album.external_id, &["upc", "ean"]);
    let details = album_release_details(&album);
    page.single = details.kind == Some(ReleaseKind::Single);
    page.release_details = Some(details);
    let uris = album
        .disc
        .iter()
        .flat_map(|disc| &disc.track)
        .filter_map(track_uri)
        .collect::<Vec<_>>();
    page.tracks = read_tracks(session, &uris).await?;
    page.fill_missing_track_albums();
    Ok(page)
}

async fn read_artist(
    session: &Session,
    reference: &ObjectRef,
    uri: &SpotifyUri,
) -> Result<MusicPage, ProviderError> {
    let bytes = session
        .spclient()
        .get_artist_metadata(uri)
        .await
        .map_err(playlist::service_error)?;
    let artist = Artist::parse_from_bytes(&bytes).map_err(|_| invalid_response(PROVIDER))?;
    let mut page = MusicPage::new(
        reference.clone(),
        nonempty(artist.name()).ok_or_else(|| invalid_response(PROVIDER))?,
    );
    page.artwork = artist_artwork(&artist);
    let country = session.country();
    let tracks = artist
        .top_track
        .iter()
        .find(|entry| entry.country() == country)
        .or_else(|| artist.top_track.first());
    let uris: Vec<_> = tracks
        .into_iter()
        .flat_map(|entry| &entry.track)
        .filter_map(track_uri)
        .collect();
    let (tracks, overview) = tokio::join!(
        read_tracks(session, &uris),
        timeout(
            ARTIST_RELEASE_TIMEOUT,
            pathfinder::artist(session, &reference.id)
        ),
    );
    page.tracks = tracks?;
    let mut details = ArtistDetails {
        biography: artist
            .biography
            .iter()
            .find_map(|bio| plain_biography(bio.text())),
        identity_ids: artist
            .external_id
            .iter()
            .filter_map(|entry| {
                let kind = entry.type_().to_ascii_lowercase();
                if matches!(kind.as_str(), "musicbrainz" | "musicbrainz_artist" | "mbid") {
                    nonempty(entry.id())
                } else {
                    musicbrainz_artist_from_url(entry.id())
                }
            })
            .collect(),
        profile_links: artist
            .external_id
            .iter()
            .filter_map(|id| artist_link(id.id()))
            .collect(),
        ..Default::default()
    };
    if let Ok(Ok(data)) = overview {
        apply_artist_overview(&mut page, &mut details, &data);
    }
    page.releases
        .extend(embedded_artist_releases(&artist, &page.title, &mut details));
    page.artist_details = Some(details);
    Ok(page)
}

fn apply_artist_overview(page: &mut MusicPage, details: &mut ArtistDetails, data: &Value) {
    let Some(artist_union) = bound_artist_overview(data, &page.reference) else {
        return;
    };
    set_track_play_counts(
        page,
        track_play_counts(&artist_union["discography"]["topTracks"]["items"]),
    );
    details.banner =
        artwork_from_images(PROVIDER, &artist_union["visuals"]["headerImage"]["sources"]);
    details.monthly_listeners = artist_union["stats"]["monthlyListeners"].as_u64();
    let profile = &artist_union["profile"];
    if let Some(bio) = profile["biography"]["text"]
        .as_str()
        .and_then(plain_biography)
    {
        details.biography = Some(bio);
    }
    details.genres = profile["genres"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|genre| {
            genre
                .as_str()
                .and_then(nonempty)
                .or_else(|| field(genre, "name"))
        })
        .collect();
    let profile_urls = profile["externalLinks"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["url"].as_str());
    details
        .identity_ids
        .extend(profile_urls.clone().filter_map(musicbrainz_artist_from_url));
    details
        .profile_links
        .extend(profile_urls.filter_map(artist_link));
    let discography = &artist_union["discography"];
    details.releases_extended = artist_discography_complete(discography);
    page.releases = artist_releases(discography, &page.title, details);
    if let Some(artwork) =
        artwork_from_images(PROVIDER, &artist_union["visuals"]["avatarImage"]["sources"])
    {
        page.artwork = Some(artwork);
    }
}

fn bound_artist_overview<'a>(data: &'a Value, reference: &ObjectRef) -> Option<&'a Value> {
    let artist = data.get("artistUnion")?;
    let id = artist.get("id").filter(|value| !value.is_null());
    let artist_uri = artist.get("uri").filter(|value| !value.is_null());
    if (id.is_none() && artist_uri.is_none())
        || id.is_some_and(|value| value.as_str() != Some(reference.id.as_str()))
        || artist_uri.is_some_and(|value| {
            value
                .as_str()
                .and_then(|value| value.strip_prefix("spotify:artist:"))
                != Some(reference.id.as_str())
        })
    {
        return None;
    }
    Some(artist)
}

async fn album_play_counts(session: &Session, reference: &ObjectRef) -> BTreeMap<String, u64> {
    let deadline = Instant::now() + ALBUM_PLAY_COUNT_TIMEOUT;
    let expected = uri(reference);
    let mut counts = BTreeMap::new();
    let mut offset = 0;
    for _ in 0..MAX_ALBUM_PLAY_COUNT_PAGES {
        let Ok(Ok(data)) = timeout_at(
            deadline,
            pathfinder::album_track_page(session, &reference.id, offset),
        )
        .await
        else {
            break;
        };
        let album = &data["albumUnion"];
        if album["uri"].as_str() != Some(expected.as_str()) {
            break;
        }
        let tracks = &album["tracksV2"];
        counts.extend(track_play_counts(&tracks["items"]));
        let received = tracks["items"].as_array().map_or(0, Vec::len);
        offset += received;
        if received < pathfinder::ALBUM_TRACK_PAGE_SIZE
            || tracks["totalCount"]
                .as_u64()
                .is_none_or(|total| offset as u64 >= total)
        {
            break;
        }
    }
    counts
}

fn track_play_counts(items: &Value) -> impl Iterator<Item = (String, u64)> + '_ {
    items.as_array().into_iter().flatten().filter_map(|item| {
        let track = &item["track"];
        let id = track["uri"].as_str()?.strip_prefix("spotify:track:")?;
        if !valid_id(id) {
            return None;
        }
        let value = &track["playcount"];
        let count = value
            .as_u64()
            .or_else(|| value.as_str().and_then(|value| value.parse().ok()))?;
        Some((id.to_owned(), count))
    })
}

fn set_track_play_counts(page: &mut MusicPage, counts: impl IntoIterator<Item = (String, u64)>) {
    let ids: HashSet<_> = page.tracks.iter().map(|track| track.id.as_str()).collect();
    page.track_play_counts.extend(
        counts
            .into_iter()
            .filter(|(id, _)| ids.contains(id.as_str())),
    );
}

fn plain_biography(value: &str) -> Option<String> {
    (!value.contains('<')).then_some(value).and_then(nonempty)
}

fn artist_link(url: &str) -> Option<ObjectRef> {
    ObjectRef::from_url(url)
        .filter(|reference| reference.kind == ObjectKind::Artist && reference.provider != PROVIDER)
}

fn embedded_artist_releases(
    artist: &Artist,
    title: &str,
    details: &mut ArtistDetails,
) -> Vec<HomeItem> {
    artist
        .album_group
        .iter()
        .chain(&artist.single_group)
        .chain(&artist.compilation_group)
        .flat_map(|group| &group.album)
        .filter_map(|album| {
            let id = catalog_gid(album.gid())?;
            let reference = ObjectRef {
                provider: PROVIDER,
                kind: ObjectKind::Album,
                id,
            };
            let item_id = self::uri(&reference);
            let album_title = nonempty(album.name())?;
            let kind = album_release_kind(album);
            let metadata = ArtistReleaseMetadata {
                kind,
                date: album_release_date(album),
                barcode: external_id(&album.external_id, &["upc", "ean"]),
                musicbrainz_release_id: album_musicbrainz_release_id(album),
                version: nonempty(album.version_title()),
            };
            if let Some(previous) = details.release_metadata.get_mut(&item_id) {
                previous.kind = previous.kind.or(metadata.kind);
                previous.date = previous.date.take().or(metadata.date);
                previous.barcode = previous.barcode.take().or(metadata.barcode);
                previous.musicbrainz_release_id = previous
                    .musicbrainz_release_id
                    .take()
                    .or(metadata.musicbrainz_release_id);
                previous.version = previous.version.take().or(metadata.version);
                return None;
            }
            if let Some(kind) = kind {
                details
                    .release_is_single
                    .insert(item_id.clone(), kind == ReleaseKind::Single);
            }
            details.release_metadata.insert(item_id.clone(), metadata);
            Some(HomeItem {
                id: item_id,
                title: album_title,
                subtitle: title.to_owned(),
                url: reference.url(),
                artwork: album_artwork(album),
            })
        })
        .collect()
}

fn album_release_details(album: &Album) -> ReleaseDetails {
    ReleaseDetails {
        kind: album_release_kind(album),
        date: album_release_date(album),
        label: nonempty(album.label()),
        musicbrainz_release_id: album_musicbrainz_release_id(album),
        track_count: (!album.disc.is_empty())
            .then(|| album.disc.iter().map(|disc| disc.track.len()).sum()),
        ..Default::default()
    }
}

fn album_release_kind(album: &Album) -> Option<ReleaseKind> {
    album
        .has_type()
        .then_some(album.type_())
        .and_then(|kind| match kind {
            album::Type::ALBUM | album::Type::COMPILATION => Some(ReleaseKind::Album),
            album::Type::SINGLE => Some(ReleaseKind::Single),
            album::Type::EP => Some(ReleaseKind::Ep),
            _ => None,
        })
        .or_else(|| spotify_release_kind(&album.type_str().to_ascii_uppercase()))
}

fn album_release_date(album: &Album) -> Option<String> {
    album.date.as_ref().and_then(|date| {
        release_date(
            Some(date.year().into()),
            Some(date.month().into()),
            Some(date.day().into()),
        )
    })
}

fn album_musicbrainz_release_id(album: &Album) -> Option<String> {
    external_id(
        &album.external_id,
        &["musicbrainz_release", "musicbrainz_album"],
    )
}

fn spotify_release_kind(kind: &str) -> Option<ReleaseKind> {
    match kind {
        "ALBUM" | "COMPILATION" => Some(ReleaseKind::Album),
        "SINGLE" => Some(ReleaseKind::Single),
        "EP" => Some(ReleaseKind::Ep),
        _ => None,
    }
}

fn release_date(year: Option<i64>, month: Option<i64>, day: Option<i64>) -> Option<String> {
    let year = year.filter(|year| (1800..=2100).contains(year))?;
    let Some(month) = month.filter(|month| (1..=12).contains(month)) else {
        return Some(year.to_string());
    };
    Some(day.filter(|day| (1..=31).contains(day)).map_or_else(
        || format!("{year:04}-{month:02}"),
        |day| format!("{year:04}-{month:02}-{day:02}"),
    ))
}

fn artist_releases(discography: &Value, title: &str, details: &mut ArtistDetails) -> Vec<HomeItem> {
    let mut seen = HashSet::new();
    ARTIST_RELEASE_GROUPS
        .iter()
        .flat_map(|group| discography[group]["items"].as_array().into_iter().flatten())
        .flat_map(|group| group["releases"]["items"].as_array().into_iter().flatten())
        .filter_map(|release| {
            let id = field(release, "id").filter(|id| valid_id(id))?;
            let reference = ObjectRef {
                provider: PROVIDER,
                kind: ObjectKind::Album,
                id,
            };
            let item = HomeItem {
                id: uri(&reference),
                title: field(release, "name")?,
                subtitle: release["date"]["year"].as_u64().map_or_else(
                    || title.to_owned(),
                    |year| {
                        let kind = if release["type"] == "SINGLE" {
                            "Сингл"
                        } else {
                            "Альбом"
                        };
                        format!("{year} · {kind}")
                    },
                ),
                url: reference.url(),
                artwork: artwork_from_images(PROVIDER, &release["coverArt"]["sources"]),
            };
            let kind = release["type"].as_str().and_then(spotify_release_kind);
            if let Some(kind) = kind {
                details
                    .release_is_single
                    .insert(item.id.clone(), kind == ReleaseKind::Single);
            }
            let date = &release["date"];
            details.release_metadata.insert(
                item.id.clone(),
                ArtistReleaseMetadata {
                    kind,
                    date: release_date(
                        date["year"].as_i64(),
                        date["month"].as_i64(),
                        date["day"].as_i64(),
                    ),
                    barcode: field(release, "upc").or_else(|| field(release, "ean")),
                    version: field(release, "versionTitle"),
                    ..Default::default()
                },
            );
            Some(item)
        })
        .filter(|card| seen.insert(card.id.clone()))
        .collect()
}

fn artist_discography_complete(discography: &Value) -> bool {
    fn items(group: &Value) -> Option<&[Value]> {
        let items = group["items"].as_array()?;
        group["totalCount"]
            .as_u64()
            .is_none_or(|count| count <= items.len() as u64)
            .then_some(items.as_slice())
    }
    ARTIST_RELEASE_GROUPS.iter().all(|group| {
        items(&discography[group]).is_some_and(|groups| {
            groups.iter().all(|group| {
                items(&group["releases"]).is_some_and(|releases| {
                    releases.iter().all(|release| {
                        field(release, "id").is_some_and(|id| valid_id(&id))
                            && field(release, "name").is_some()
                    })
                })
            })
        })
    })
}

async fn read_tracks(
    session: &Session,
    uris: &[String],
) -> Result<Vec<PlaylistTrack>, ProviderError> {
    let mut cache = HashMap::new();
    for page in uris.chunks(METADATA_BATCH) {
        playlist::metadata_for_page(session, page.iter().map(String::as_str), &mut cache).await?;
    }
    Ok(uris
        .iter()
        .map(|uri| {
            cache
                .get(uri)
                .and_then(Option::as_ref)
                .cloned()
                .unwrap_or_else(|| playlist::unavailable_recording(uri))
        })
        .collect())
}

fn uri(reference: &ObjectRef) -> String {
    format!("spotify:{}:{}", reference.kind.path(), reference.id)
}

fn valid_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn track_uri(track: &Track) -> Option<String> {
    let id = SpotifyId::from_raw(track.gid()).ok()?.to_base62();
    Some(format!("spotify:track:{id}"))
}

pub(super) fn artists(values: &[Artist]) -> Vec<String> {
    values
        .iter()
        .filter_map(|artist| nonempty(artist.name()))
        .collect()
}

pub(super) fn artist_credits(values: &[Artist]) -> impl Iterator<Item = ArtistCredit> {
    values.iter().filter_map(|artist| {
        let name = nonempty(artist.name())?;
        Some(ArtistCredit::from_catalog(
            name,
            PROVIDER,
            catalog_gid(artist.gid()),
        ))
    })
}

pub(super) fn catalog_gid(bytes: &[u8]) -> Option<String> {
    let id = SpotifyId::from_raw(bytes).ok()?;
    bytes.iter().any(|&byte| byte != 0).then(|| id.to_base62())
}

fn external_id(values: &[ExternalId], kinds: &[&str]) -> Option<String> {
    values
        .iter()
        .find(|id| {
            kinds
                .iter()
                .any(|kind| id.type_().eq_ignore_ascii_case(kind))
        })
        .and_then(|id| nonempty(id.id()))
}

pub(super) fn album_artwork(album: &Album) -> Option<String> {
    album
        .cover_group
        .image
        .iter()
        .chain(&album.cover)
        .find_map(|image| playlist::cdn_image(image.file_id()))
}

pub(super) fn album_year(album: &Album) -> Option<u32> {
    album.date.as_ref().and_then(|date| positive(date.year()))
}

pub(super) fn artist_artwork(artist: &Artist) -> Option<String> {
    artist
        .portrait_group
        .image
        .iter()
        .chain(&artist.portrait)
        .find_map(|image| playlist::cdn_image(image.file_id()))
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn positive(value: i32) -> Option<u32> {
    u32::try_from(value).ok().filter(|value| *value > 0)
}

fn search_entry(entry: &Value, kind: ObjectKind) -> Option<MusicPage> {
    let row = entry.pointer("/item/data").or_else(|| entry.get("data"))?;
    let uri = row["uri"].as_str()?;
    let id = uri
        .strip_prefix("spotify:")?
        .strip_prefix(kind.path())?
        .strip_prefix(':')?;
    if !valid_id(id) {
        return None;
    }
    let title = field(row, "name").or_else(|| field(&row["profile"], "name"))?;
    let mut page = MusicPage::new(
        ObjectRef {
            provider: PROVIDER,
            kind,
            id: id.to_owned(),
        },
        title,
    );
    page.artist_credits = row["artists"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| {
            let name = field(&artist["profile"], "name")?;
            let reference = artist["uri"]
                .as_str()
                .and_then(ObjectRef::from_url)
                .filter(|object| object.provider == PROVIDER && object.kind == ObjectKind::Artist);
            Some(ArtistCredit { name, reference })
        })
        .collect();
    page.artists = page
        .artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    let album = &row["albumOfTrack"];
    page.album = field(album, "name");
    page.album_ref = album["uri"]
        .as_str()
        .and_then(ObjectRef::from_url)
        .filter(|object| object.provider == PROVIDER && object.kind == ObjectKind::Album);
    page.year = row["date"]["year"]
        .as_u64()
        .or_else(|| album["date"]["year"].as_u64())
        .and_then(|year| year.try_into().ok());
    page.single = row["type"]
        .as_str()
        .is_some_and(|value| value.eq_ignore_ascii_case("single"));
    page.duration = row["duration"]["totalMilliseconds"]
        .as_u64()
        .or_else(|| row["trackDuration"]["totalMilliseconds"].as_u64())
        .and_then(|ms| ms.try_into().ok());
    page.artwork = [
        &row["coverArt"]["sources"],
        &album["coverArt"]["sources"],
        &row["visuals"]["avatarImage"]["sources"],
        &row["images"]["items"][0]["sources"],
    ]
    .into_iter()
    .find_map(|images| artwork_from_images(PROVIDER, images));
    if kind == ObjectKind::Track {
        let label = row["contentRating"]["label"].as_str();
        let explicit = row["explicit"].as_bool().filter(|explicit| {
            *explicit || label.is_some_and(|label| label.eq_ignore_ascii_case("explicit"))
        });
        page.content_version = Some(crate::model::ContentVersion::from_declarations(
            explicit, label,
        ));
        // The destination picker and cross-service match search consume the
        // first track row; a page with only metadata is invisible to them.
        page.tracks.push(PlaylistTrack {
            id: page.reference.id.clone(),
            title: page.title.clone(),
            artist: page.artists.join(", "),
            artists: page.artists.clone(),
            artist_credits: page.artist_credits.clone(),
            album: page.album.clone(),
            album_ref: page.album_ref.clone(),
            artwork: page.artwork.clone(),
            added: None,
            duration: page
                .duration
                .map(|millis| millis / 1000)
                .filter(|secs| *secs > 0),
            media: Some(Media::Provider {
                provider: PROVIDER,
                id: page.reference.id.clone(),
            }),
        });
    }
    Some(page)
}

#[cfg(test)]
mod tests;
