mod apple;
pub(super) use apple::apple_catalog_detail;
use apple::apple_collection;

use std::sync::atomic::AtomicBool;

use serde_json::Value;
use ureq::Agent;
use url::Url;

use crate::{
    music::{
        MusicPage,
        ObjectKind::{self, Album, Artist, Collection, Playlist, Station, Track},
        ObjectRef,
    },
    playlist::PlaylistTrack,
    providers::HomeItem,
};

use super::{
    PublicLink,
    http::{self, LookupError, Result},
    public_link,
};

#[derive(Clone, Default)]
pub(crate) struct PublicMetadata {
    pub(crate) title: String,
    pub(crate) artists: Vec<String>,
    pub(crate) album: Option<String>,
    pub(crate) year: Option<u32>,
    pub(crate) duration: Option<u32>,
    pub(crate) isrc: Option<String>,
    pub(crate) barcode: Option<String>,
    pub(crate) release_mbid: Option<String>,
    pub(crate) tracks: Vec<PlaylistTrack>,
    pub(crate) version: Option<String>,
    pub(crate) artwork: Option<String>,
    pub(crate) releases: Vec<HomeItem>,
    pub(crate) single: bool,
}

impl PublicMetadata {
    pub(crate) fn into_page(self, reference: ObjectRef) -> MusicPage {
        let mut page = MusicPage::new(reference, self.title);
        page.artists = self.artists;
        page.album = self.album;
        page.year = self.year;
        page.duration = self.duration;
        page.isrc = self.isrc;
        page.barcode = self.barcode;
        if page.reference.kind == Album
            && let Some(mbid) = self.release_mbid
        {
            page.release_details = Some(crate::model::ReleaseDetails {
                musicbrainz_release_id: Some(mbid),
                track_count: Some(self.tracks.len()),
                ..Default::default()
            });
        }
        page.tracks = self.tracks;
        page.version = self.version;
        page.artwork = self.artwork;
        page.releases = self.releases;
        page.single = self.single;
        page
    }
}

pub(crate) fn public_metadata(
    link: &PublicLink,
    region: &str,
    cancelled: &AtomicBool,
) -> Option<PublicMetadata> {
    let checked = in_region(link.clone(), region);
    read(&http::client(), &checked, region, cancelled).ok()
}

pub(super) fn covers(platform: &str, kind: ObjectKind) -> bool {
    match (platform, kind) {
        ("deezer", Track | Album | Artist) => true,
        ("apple-music", Track | Album | Artist) | ("tidal", Track) | ("qobuz", Album) => true,
        _ => false,
    }
}

pub(super) fn evidence_source(platform: &str) -> &str {
    match platform {
        "apple-music" => "Apple Music",
        "deezer" => "Deezer",
        "tidal" => "TIDAL",
        "qobuz" => "MusicBrainz",
        _ => platform,
    }
}

pub(super) fn in_region(mut link: PublicLink, region: &str) -> PublicLink {
    if link.platform == "apple-music"
        && valid_region(region)
        && let Ok(mut url) = Url::parse(&link.url)
        && let Some((_, path)) = url.path().trim_start_matches('/').split_once('/')
    {
        url.set_path(&format!("/{}/{path}", region.to_ascii_lowercase()));
        link.url = url.into();
    }
    link
}

pub(super) fn read(
    agent: &Agent,
    link: &PublicLink,
    region: &str,
    cancelled: &AtomicBool,
) -> Result<PublicMetadata> {
    match (link.platform.as_str(), link.kind) {
        ("deezer", Track | Album | Artist) => {
            deezer(link, region, |url| http::json(agent, url, cancelled))
        }
        ("apple-music", Album | Artist) => apple_collection(agent, link, cancelled),
        ("qobuz", Album) => super::musicbrainz::release(agent, link, region, cancelled),
        ("apple-music", Track) | ("tidal", Track | Album | Artist) => {
            http::html(agent, link, cancelled, |body| {
                structured_music(body, link).ok_or(LookupError::Missing)
            })
        }
        _ => Err(LookupError::Unsupported),
    }
}

pub(super) fn valid_region(region: &str) -> bool {
    region != "ZZ" && region.len() == 2 && region.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn deezer(
    link: &PublicLink,
    region: &str,
    mut request: impl FnMut(&str) -> Result<Value>,
) -> Result<PublicMetadata> {
    let path = match link.kind {
        Track => "track",
        Album => "album",
        Artist => "artist",
        Playlist | Collection | Station => return Err(LookupError::Unsupported),
    };
    let url = format!("https://api.deezer.com/{path}/{}", link.id);
    let response = request(&url)?;
    if number_string(&response["id"]).as_ref() != Some(&link.id)
        || response["readable"].as_bool() == Some(false)
        || (valid_region(region)
            && response["available_countries"]
                .as_array()
                .is_some_and(|countries| {
                    !countries.iter().any(|value| {
                        value
                            .as_str()
                            .is_some_and(|value| value.eq_ignore_ascii_case(region))
                    })
                }))
    {
        return Err(LookupError::Missing);
    }
    let mut result = deezer_metadata(&response, link.kind).ok_or(LookupError::Missing)?;
    if link.kind == Artist {
        let albums = request(&format!("{url}/albums?limit=20"))?;
        result.releases = items(&albums["data"])
            .filter_map(|row| {
                let id = number_string(&row["id"])?;
                let url = format!("https://www.deezer.com/album/{id}");
                Some(release(
                    "deezer",
                    id,
                    url,
                    text(&row["title"])?,
                    text(&row["cover_medium"]),
                ))
            })
            .collect();
    }
    Ok(result)
}

pub(super) fn deezer_artwork(row: &Value, kind: ObjectKind) -> Option<String> {
    let pick = |object: &Value, fields: &[&str]| {
        fields
            .iter()
            .find_map(|&field| artwork_url(text(&object[field]), &["dzcdn.net", "deezer.com"]))
    };
    let covers = [
        "cover_xl",
        "cover_big",
        "cover_medium",
        "cover_small",
        "cover",
    ];
    match kind {
        Artist => pick(
            row,
            &[
                "picture_xl",
                "picture_big",
                "picture_medium",
                "picture_small",
            ],
        ),
        Track => pick(&row["album"], &covers).or_else(|| pick(row, &covers)),
        Album => pick(row, &covers),
        _ => None,
    }
}

pub(super) fn deezer_metadata(response: &Value, kind: ObjectKind) -> Option<PublicMetadata> {
    let title = text(&response[if kind == Artist { "name" } else { "title" }])?;
    let mut artists = names(&response["contributors"]);
    if artists.is_empty()
        && let Some(artist) = text(&response["artist"]["name"])
    {
        artists.push(artist);
    }
    let rows: Vec<_> = items(&response["tracks"]["data"])
        .filter_map(|row| {
            let title = text(&row["title"])?;
            let id = number_string(&row["id"])?;
            let artist = text(&row["artist"]["name"])?;
            let duration = number(&row["duration"]);
            Some(track_row(
                id,
                title,
                artist,
                names(&row["contributors"]),
                duration,
            ))
        })
        .collect();
    let tracks = if number(&response["nb_tracks"]).is_some_and(|count| count as usize == rows.len())
    {
        rows
    } else {
        Vec::new()
    };
    Some(PublicMetadata {
        title,
        artists,
        album: text(&response["album"]["title"]),
        year: year(&response["release_date"]),
        duration: number(&response["duration"]).and_then(|value| value.checked_mul(1_000)),
        isrc: text(&response["isrc"]),
        barcode: text(&response["upc"]),
        tracks,
        version: text(&response["title_version"])
            .map(|value| value.trim_matches(['(', ')']).to_owned()),
        artwork: deezer_artwork(response, kind),
        single: response["record_type"] == "single",
        ..PublicMetadata::default()
    })
}

fn structured_music(html: &str, link: &PublicLink) -> Option<PublicMetadata> {
    html.split("<script")
        .skip(1)
        .filter_map(|tag| {
            let (attributes, body) = tag.split_once('>')?;
            if !attributes.contains("type=\"application/ld+json\"")
                && !attributes.contains("type='application/ld+json'")
            {
                return None;
            }
            let json = serde_json::from_str::<Value>(body.split_once("</script>")?.0).ok()?;
            let data = if json["@type"] == "MusicComposition"
                && json["audio"]["@type"] == "MusicRecording"
            {
                &json["audio"]
            } else {
                &json
            };
            let kind = match data["@type"].as_str()? {
                "MusicRecording" => Track,
                "MusicAlbum" => Album,
                "MusicGroup" | "Person" => Artist,
                _ => return None,
            };
            let actual = public_link(data["url"].as_str()?)?;
            if kind != link.kind || !link.same_address(&actual) {
                return None;
            }
            Some(PublicMetadata {
                title: text(&data["name"])?,
                artists: names(&data["byArtist"]),
                album: text(&data["inAlbum"]["name"]),
                year: year(&data["datePublished"]),
                duration: data["duration"].as_str().and_then(iso_duration),
                isrc: text(&data["isrcCode"]),
                barcode: text(&data["gtin13"]).or_else(|| text(&data["gtin12"])),
                artwork: text(&data["image"]),
                ..PublicMetadata::default()
            })
        })
        .next()
}

fn iso_duration(value: &str) -> Option<u32> {
    let mut remainder = value.strip_prefix("PT")?;
    if remainder.is_empty() {
        return None;
    }
    let mut milliseconds = 0u32;
    for (unit, scale) in [('H', 3_600_000), ('M', 60_000), ('S', 1_000)] {
        if let Some((value, rest)) = remainder.split_once(unit) {
            let value = value.parse::<f64>().ok()?;
            if !value.is_finite() || value < 0. || value > (u32::MAX / scale) as f64 {
                return None;
            }
            milliseconds = milliseconds.checked_add((value * scale as f64) as u32)?;
            remainder = rest;
        }
    }
    remainder.is_empty().then_some(milliseconds)
}

fn names(value: &Value) -> Vec<String> {
    if let Some(values) = value.as_array() {
        return values
            .iter()
            .filter_map(|item| text(&item["name"]))
            .collect();
    }
    text(&value["name"]).into_iter().collect()
}

pub(super) fn artwork_url(value: Option<String>, domains: &[&str]) -> Option<String> {
    let value = value?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return None;
    }
    let parsed = crate::model::parse_https(trimmed, None)?;
    if parsed.query().is_some() {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    domains
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
        .then(|| trimmed.to_owned())
}

pub(super) fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(super) fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub(super) fn number(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

fn number_string(value: &Value) -> Option<String> {
    value.as_u64().map(|value| value.to_string())
}

pub(super) fn year(value: &Value) -> Option<u32> {
    value.as_str()?.get(..4)?.parse().ok()
}

fn release(
    platform: &str,
    id: String,
    url: String,
    title: String,
    artwork: Option<String>,
) -> HomeItem {
    HomeItem {
        id: format!("{platform}:album:{id}"),
        title,
        subtitle: String::new(),
        url: Some(url),
        artwork,
    }
}

pub(super) fn track_row(
    id: String,
    title: String,
    artist: String,
    artists: Vec<String>,
    duration: Option<u32>,
) -> PlaylistTrack {
    PlaylistTrack {
        id,
        title,
        artist,
        artists,
        artist_credits: Vec::new(),
        album_ref: None,
        duration,
        album: None,
        artwork: None,
        added: None,
        media: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deezer_metadata_reads_artist_albums() {
        let link = public_link("https://www.deezer.com/artist/42").unwrap();
        let mut requested = Vec::new();
        let artist = deezer(&link, "US", |url| {
            requested.push(url.to_owned());
            match url {
                "https://api.deezer.com/artist/42" => {
                    Ok(serde_json::json!({"id": 42, "name": "Fixture"}))
                }
                "https://api.deezer.com/artist/42/albums?limit=20" => {
                    Ok(serde_json::json!({"data": []}))
                }
                _ => panic!("unexpected Deezer request"),
            }
        })
        .unwrap();
        assert_eq!(artist.title, "Fixture");
        assert_eq!(
            requested,
            [
                "https://api.deezer.com/artist/42",
                "https://api.deezer.com/artist/42/albums?limit=20",
            ]
        );
    }

    #[test]
    fn metadata_must_identify_the_requested_recording() {
        let url = public_link("https://tidal.com/browse/track/548933173").unwrap();
        let body = r#"<script type="application/ld+json">{"@type":"MusicRecording","name":"ПЕРВЫЙ РАЗ","byArtist":[{"name":"GATASKI"}],"url":"https://tidal.com/track/548933173","duration":"PT2M56S","isrcCode":"FRX452603197"}</script>"#;
        let page = structured_music(body, &url).unwrap();
        assert_eq!(page.title, "ПЕРВЫЙ РАЗ");
        assert_eq!(page.artists, ["GATASKI"]);
        assert_eq!(page.duration, Some(176_000));
        assert_eq!(page.isrc.as_deref(), Some("FRX452603197"));
        assert!(structured_music(&body.replace("548933173", "111"), &url).is_none());
    }

    #[test]
    fn apple_validation_checks_the_requested_storefront() {
        let link = public_link("https://music.apple.com/us/album/12?i=34").unwrap();
        assert_eq!(
            in_region(link.clone(), "FR").url,
            "https://music.apple.com/fr/album/12?i=34"
        );
        assert_eq!(in_region(link.clone(), "ZZ"), link);
    }

    #[test]
    #[ignore = "requires the public Apple Music page"]
    fn live_apple_geo_song_reads_the_same_recording() {
        let url = "https://geo.music.apple.com/us/song/617154366";
        let link = public_link(url).unwrap();
        let meta = public_metadata(&link, "US", &AtomicBool::new(false)).unwrap();
        assert_eq!(meta.title, "Get Lucky");
        assert!(meta.artists.iter().any(|artist| artist == "Daft Punk"));
    }
}
