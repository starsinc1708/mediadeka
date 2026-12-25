use std::sync::atomic::AtomicBool;

use chrono::DateTime;
use serde_json::Value;
use ureq::Agent;
use url::Url;

use crate::{
    model::{
        ArtistDetails, ArtistReleaseMetadata, MusicPage, ObjectKind, ObjectRef, ReleaseDetails,
        musicbrainz_artist_from_url,
    },
    providers::{Credentials, ErrorKind, HomeItem, ProviderError, catalog, transport::*},
};

use super::{PROVIDER, at, auth, me, playlist, server, valid_item_id};

const FIELDS: &str = "ProviderIds";
const ARTIST_FIELDS: &str = "ProviderIds,Overview,Genres,ExternalUrls";
const ALBUM_FIELDS: &str = "ProviderIds,Genres,ExternalUrls";
const ALBUM_TRACK_SORT: &str = "ParentIndexNumber,IndexNumber,SortName";

pub(in crate::providers) fn resolve_link(
    credentials: &Credentials,
    web_root: &Url,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<ObjectRef, ProviderError> {
    check_cancelled(cancelled)?;
    if !valid_item_id(id) {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let client = Client::open(credentials, Some(web_root), Some(cancelled))?;
    check_cancelled(cancelled)?;
    let row = client.request(&format!("Items/{id}"), &[])?;
    check_cancelled(cancelled)?;
    linked_reference(&row, id).ok_or_else(|| {
        ProviderError::new(
            ErrorKind::Unavailable,
            crate::tr!("provider.jellyfin.object-not-found"),
        )
    })
}

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let id = reference.id.as_str();
    if !valid_item_id(id) || reference.kind == ObjectKind::Collection {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let catalog = Client::open(credentials, None, Some(cancelled))?;
    check_cancelled(cancelled)?;
    let fields = match reference.kind {
        ObjectKind::Artist => ARTIST_FIELDS,
        ObjectKind::Album => ALBUM_FIELDS,
        _ => FIELDS,
    };
    let row = catalog.request_with_fields(&format!("Items/{id}"), &[], fields)?;
    let mut page = from_entry(&row, reference.kind)
        .filter(|page| same_item_id(&page.reference.id, id))
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let id = page.reference.id.as_str();
    check_cancelled(cancelled)?;
    match reference.kind {
        ObjectKind::Album => {
            let data = catalog.request(
                "Items",
                &[
                    ("ParentId", id),
                    ("IncludeItemTypes", "Audio"),
                    ("SortBy", ALBUM_TRACK_SORT),
                ],
            )?;
            page.tracks = rows(&data)?
                .iter()
                .enumerate()
                .map(|(position, row)| playlist::track(row, position))
                .collect();
            if let Some(details) = &mut page.release_details {
                details.track_count = data["TotalRecordCount"]
                    .as_u64()
                    .and_then(|n| n.try_into().ok());
            }
            page.fill_missing_track_albums();
        }
        ObjectKind::Artist => {
            let data = catalog.request(
                "Items",
                &[
                    ("AlbumArtistIds", id),
                    ("IncludeItemTypes", "MusicAlbum"),
                    ("Recursive", "true"),
                    ("SortBy", "ProductionYear,SortName"),
                    ("SortOrder", "Descending"),
                ],
            )?;
            page.releases = rows(&data)?
                .iter()
                .filter_map(|row| {
                    let mut album = from_entry(row, ObjectKind::Album)?;
                    let id = format!("album:{}", album.reference.id);
                    let release_details = album.release_details.take().unwrap_or_default();
                    let metadata = ArtistReleaseMetadata {
                        date: release_details.date,
                        barcode: album.barcode,
                        musicbrainz_release_id: release_details.musicbrainz_release_id,
                        ..Default::default()
                    };
                    page.artist_details
                        .get_or_insert_with(ArtistDetails::default)
                        .release_metadata
                        .insert(id.clone(), metadata);
                    Some(HomeItem {
                        id,
                        title: album.title,
                        subtitle: album.artists.join(", "),
                        url: None,
                        artwork: None,
                    })
                })
                .collect();
        }
        _ => {}
    }
    Ok(page)
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    if kind == ObjectKind::Collection {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let client = Client::open(credentials, None, Some(cancelled))?;
    check_cancelled(cancelled)?;
    let limit = catalog::SEARCH_LIMIT.to_string();
    let mut parameters = vec![
        ("IncludeItemTypes", item_type(kind)),
        ("Recursive", "true"),
        ("SearchTerm", query),
        ("Limit", limit.as_str()),
    ];
    if kind == ObjectKind::Playlist {
        parameters.push(("MediaType", "Audio"));
    }
    let data = client.request("Items", &parameters)?;
    Ok(rows(&data)?
        .iter()
        .filter_map(|row| from_entry(row, kind))
        .collect())
}

pub(super) struct Client<'a> {
    agent: Agent,
    address: Url,
    header: String,
    user: String,
    cancelled: Option<&'a AtomicBool>,
}

impl<'a> Client<'a> {
    fn open(
        credentials: &Credentials,
        expected_web_root: Option<&Url>,
        cancelled: Option<&'a AtomicBool>,
    ) -> Result<Self, ProviderError> {
        let Credentials::Jellyfin {
            server: address,
            device,
            access_token,
        } = credentials
        else {
            return Err(catalog::missing_access(PROVIDER));
        };
        let address = scoped_server(address, expected_web_root)?;
        let (user, _) = me(&address, device, access_token, cancelled)?;
        Ok(Self {
            agent: agent(),
            address,
            header: auth(device, Some(access_token))?,
            user,
            cancelled,
        })
    }

    pub(super) fn scoped(
        credentials: &Credentials,
        profile: &str,
        cancelled: &'a AtomicBool,
    ) -> Result<Self, ProviderError> {
        let client = Self::open(credentials, None, Some(cancelled))?;
        let expected = super::profile_user(&client.address, profile)?;
        if !same_item_id(expected, &client.user) {
            return Err(ProviderError::new(
                ErrorKind::Expired,
                crate::tr!("provider.jellyfin.other-profile"),
            ));
        }
        Ok(client)
    }

    fn request(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        self.request_with_fields(path, query, FIELDS)
    }

    pub(super) fn request_with_fields(
        &self,
        path: &str,
        query: &[(&str, &str)],
        fields: &str,
    ) -> Result<Value, ProviderError> {
        let url = at(&self.address, path);
        fetch(PROVIDER, self.cancelled, || {
            let mut request = self
                .agent
                .get(url.as_str())
                .header("Authorization", &self.header)
                .query("UserId", &self.user)
                .query("Fields", fields);
            for (key, value) in query {
                request = request.query(*key, *value);
            }
            request.call()
        })
    }
}

fn scoped_server(stored: &str, expected_web_root: Option<&Url>) -> Result<Url, ProviderError> {
    let address = server(stored)?;
    if expected_web_root.is_some_and(|root| at(&address, "web/") != *root) {
        return Err(ProviderError::new(
            ErrorKind::InvalidInput,
            crate::tr!("provider.jellyfin.link-other-server"),
        ));
    }
    Ok(address)
}

fn linked_reference(row: &Value, id: &str) -> Option<ObjectRef> {
    let kind = match row["Type"].as_str()? {
        "MusicArtist" => ObjectKind::Artist,
        "MusicAlbum" => ObjectKind::Album,
        "Audio" => ObjectKind::Track,
        "Playlist" if matches!(row["MediaType"].as_str(), None | Some("Audio" | "Unknown")) => {
            ObjectKind::Playlist
        }
        _ => return None,
    };
    let returned_id = field(row, "Id").filter(|value| valid_item_id(value))?;
    same_item_id(&returned_id, id).then_some(ObjectRef {
        provider: PROVIDER,
        kind,
        id: returned_id,
    })
}

pub(in crate::providers) fn same_item_id(left: &str, right: &str) -> bool {
    left.replace('-', "")
        .eq_ignore_ascii_case(&right.replace('-', ""))
}

fn item_type(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Artist => "MusicArtist",
        ObjectKind::Album => "MusicAlbum",
        ObjectKind::Track => "Audio",
        ObjectKind::Playlist => "Playlist",
        ObjectKind::Collection | ObjectKind::Station => "",
    }
}

fn rows(data: &Value) -> Result<&[Value], ProviderError> {
    data["Items"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn from_entry(row: &Value, kind: ObjectKind) -> Option<MusicPage> {
    if row["Type"] != item_type(kind) {
        return None;
    }
    let id = field(row, "Id").filter(|id| valid_item_id(id))?;
    let reference = ObjectRef {
        provider: PROVIDER,
        kind,
        id,
    };
    let mut page = MusicPage::new(reference, field(row, "Name")?);
    page.artist_credits = playlist::artist_credits(row);
    page.artists = page
        .artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    if page.artists.is_empty() {
        page.artists.extend(field(row, "AlbumArtist"));
    }
    page.year = row["ProductionYear"]
        .as_u64()
        .and_then(|year| year.try_into().ok());
    page.album = field(row, "Album");
    page.album_ref = playlist::album_ref(row);
    page.duration = row["RunTimeTicks"]
        .as_u64()
        .and_then(|ticks| u32::try_from(ticks / 10_000).ok());
    page.isrc = field(&row["ProviderIds"], "Isrc");
    page.barcode = field(&row["ProviderIds"], "Upc").or_else(|| field(&row["ProviderIds"], "Ean"));
    if kind == ObjectKind::Artist {
        page.artist_details = Some(artist_details(row));
    }
    if kind == ObjectKind::Album {
        page.release_details = Some(ReleaseDetails {
            date: field(row, "PremiereDate")
                .and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
                .map(|date| date.date_naive().to_string())
                .or_else(|| page.year.map(|year| year.to_string())),
            genres: genres(row).collect(),
            musicbrainz_release_id: field(&row["ProviderIds"], "MusicBrainzAlbum"),
            profile_links: external_urls(row)
                .filter_map(ObjectRef::from_url)
                .filter(|link| link.kind == ObjectKind::Album && link.provider != PROVIDER)
                .collect(),
            ..Default::default()
        });
    }
    if kind == ObjectKind::Track {
        page.tracks.push(playlist::track(row, 0));
    }
    Some(page)
}

fn external_urls(row: &Value) -> impl Iterator<Item = &str> + Clone {
    row["ExternalUrls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| link["Url"].as_str())
}

fn genres(row: &Value) -> impl Iterator<Item = String> {
    row["Genres"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|genre| genre.as_str().map(str::to_owned))
}

fn artist_details(row: &Value) -> ArtistDetails {
    let urls = external_urls(row);
    ArtistDetails {
        biography: field(row, "Overview"),
        genres: genres(row).collect(),
        identity_ids: field(&row["ProviderIds"], "MusicBrainzArtist")
            .into_iter()
            .chain(urls.clone().filter_map(musicbrainz_artist_from_url))
            .collect(),
        profile_links: urls
            .filter_map(ObjectRef::from_url)
            .filter(|reference| {
                reference.kind == ObjectKind::Artist && reference.provider != PROVIDER
            })
            .collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "abcdef0123456789abcdef0123456789";

    #[test]
    fn jellyfin_artist_retains_musicbrainz_artist_id_and_catalog_profile_links() {
        let musicbrainz = "513258a4-5e90-49d8-8c75-744e6385745a";
        let row = json!({"Type": "MusicArtist", "Id": ID, "Name": "Artist",
            "Overview": "Artist biography", "Genres": ["Rock"],
            "ProviderIds": {"MusicBrainzArtist": musicbrainz, "MusicBrainzAlbum": "not-an-artist-id"},
            "ExternalUrls": [{"Url": "https://music.yandex.ru/artist/15"}]
        });
        let details = from_entry(&row, ObjectKind::Artist)
            .unwrap()
            .artist_details
            .unwrap();
        assert_eq!(details.identity_ids, [musicbrainz]);
        assert_eq!(details.genres, ["Rock"]);
        assert_eq!(details.biography.as_deref(), Some("Artist biography"));
        assert_eq!(details.profile_links[0].id, "15");
    }

    #[test]
    fn jellyfin_album_keeps_only_exact_release_links_and_release_id() {
        let release_id = "513258a4-5e90-49d8-8c75-744e6385745a";
        let row = json!({
            "Type": "MusicAlbum", "Id": ID, "Name": "Release",
            "PremiereDate": "2026-05-11T00:00:00.0000000Z", "Genres": ["Rock"],
            "ProviderIds": {"MusicBrainzAlbum": release_id, "MusicBrainzReleaseGroup": "another-id"},
            "ExternalUrls": [{"Url": "https://music.yandex.ru/artist/15"},
                {"Url": "https://music.yandex.ru/album/20"}]
        });
        let page = from_entry(&row, ObjectKind::Album).unwrap();
        assert_eq!(page.reference.id, ID);
        let details = page.release_details.unwrap();
        assert_eq!(details.kind, None);
        assert_eq!(details.date.as_deref(), Some("2026-05-11"));
        assert_eq!(details.genres, ["Rock"]);
        assert_eq!(details.musicbrainz_release_id.as_deref(), Some(release_id));
        assert_eq!(details.profile_links.len(), 1);
        assert_eq!(details.profile_links[0].id, "20");
    }

    #[test]
    fn jellyfin_audio_and_album_credits_keep_only_named_server_references() {
        let lead = "11111111111111111111111111111111";
        let release = "22222222-2222-2222-2222-222222222222";
        let row = json!({
            "Type": "Audio", "Id": ID, "Name": "Recording", "Album": "Release", "AlbumId": release,
            "Artists": ["Lead", "Guest"],
            "ArtistItems": [{"Name": "Lead", "Id": lead}, {"Id": "33333333333333333333333333333333"}]
        });
        let page = from_entry(&row, ObjectKind::Track).unwrap();
        assert_eq!(page.album_ref.as_ref().unwrap().id, release);
        assert_eq!(page.artist_credits[0].reference.as_ref().unwrap().id, lead);
        assert_eq!(page.artist_credits[1].name, "Guest");
        assert!(page.artist_credits[1].reference.is_none());
        assert_eq!(page.artist_credits, page.tracks[0].artist_credits);
        assert_eq!(page.album_ref, page.tracks[0].album_ref);

        let row = json!({
            "Type": "MusicAlbum", "Id": release, "Name": "Release",
            "AlbumArtists": [{"Name": "Lead", "Id": lead}]
        });
        let page = from_entry(&row, ObjectKind::Album).unwrap();
        assert_eq!(page.artist_credits[0].reference.as_ref().unwrap().id, lead);
    }

    #[test]
    fn linked_requests_match_scheme_authority_port_and_reverse_proxy_prefix() {
        const SERVER: &str = "https://media.example:8443/jellyfin";
        let exact = Url::parse("https://media.example:8443/jellyfin/web/").unwrap();
        assert!(scoped_server(SERVER, Some(&exact)).is_ok());
        for address in [
            "http://media.example:8443/jellyfin/web/",
            "https://media.example:8444/jellyfin/web/",
            "https://media.example.invalid:8443/jellyfin/web/",
            "https://media.example:8443/web/",
            "https://media.example:8443/other/jellyfin/web/",
        ] {
            let candidate = Url::parse(address).unwrap();
            assert!(matches!(
                scoped_server(SERVER, Some(&candidate)),
                Err(ProviderError {
                    kind: ErrorKind::InvalidInput,
                    ..
                })
            ));
        }
    }

    #[test]
    fn linked_reference_type_and_identity_come_from_the_server() {
        let alternate_id = "ABCDEF01-2345-6789-ABCD-EF0123456789";
        for (label, kind) in [
            ("Audio", ObjectKind::Track),
            ("MusicAlbum", ObjectKind::Album),
            ("MusicArtist", ObjectKind::Artist),
            ("Playlist", ObjectKind::Playlist),
        ] {
            let row = json!({"Type": label, "Id": ID, "MediaType": "Audio"});
            let reference = linked_reference(&row, alternate_id).unwrap();
            assert_eq!(reference.kind, kind);
            assert_eq!(reference.id, ID);
        }
        for row in [
            json!({"Type": "Movie", "Id": ID}),
            json!({"Type": "Playlist", "MediaType": "Video", "Id": ID}),
            json!({"Type": "Audio", "Id": "11111111111111111111111111111111"}),
        ] {
            assert!(linked_reference(&row, ID).is_none());
        }
    }
}
