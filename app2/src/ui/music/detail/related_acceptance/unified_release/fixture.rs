use std::{fs, path::Path};

use rusqlite::Connection;

use crate::{
    music::{ArtistDetails, MusicPage, ObjectKind, ReleaseDetails, ReleaseKind, region},
    playlist::{ArtistCredit, Media, PlaylistTrack},
    providers::{
        HomeItem, ProviderId,
        collections::{Collection, SavedItem},
    },
    storage::Store,
};

use super::super::unified_artist::fixture::{
    profile_id, reference, seed_accounts, seed_artwork, write_tone,
};

pub(super) const ARTIST: &str = "Северный порт";
pub(in crate::ui::music::detail::related_acceptance) const STANDARD: &str = "Линия прибоя";
pub(in crate::ui::music::detail::related_acceptance) const DELUXE_TITLE: &str =
    "Линия прибоя (Deluxe)";
pub(super) const EP_TITLE: &str = "На рейде";
pub(super) const SINGLE_TITLE: &str = "Белый маяк";
pub(super) const SPOTIFY: ProviderId = ProviderId::Spotify;
pub(super) const YANDEX: ProviderId = ProviderId::YandexMusic;
pub(in crate::ui::music::detail::related_acceptance) const SPOTIFY_ARTIST: &str =
    "ReleaseArtist000000001";
pub(in crate::ui::music::detail::related_acceptance) const YANDEX_ARTIST: &str = "8200000001041";
pub(in crate::ui::music::detail::related_acceptance) const SPOTIFY_ALBUM: &str =
    "ReleaseAlbum0000000001";
pub(in crate::ui::music::detail::related_acceptance) const YANDEX_ALBUM: &str = "8200000002041";
pub(in crate::ui::music::detail::related_acceptance) const SPOTIFY_DELUXE: &str =
    "ReleaseDeluxe000000001";
pub(super) const SPOTIFY_EP: &str = "ReleaseEp0000000000001";
pub(super) const YANDEX_EP: &str = "8200000002042";
pub(super) const SPOTIFY_SINGLE: &str = "ReleaseSingle000000001";
pub(super) const YANDEX_SINGLE: &str = "8200000002043";
pub(super) const SPOTIFY_LABEL: &str = "North Harbour Records";
pub(super) const YANDEX_LABEL: &str = "Северные записи";
pub(super) const SPOTIFY_GENRE: &str = "Синти-поп";
pub(super) const YANDEX_GENRE: &str = "Электроника";

const SPOTIFY_COVER: &str = "https://i.scdn.co/image/unified-release-spotify";
const YANDEX_COVER: &str = "https://avatars.yandex.net/get-music-content/123456/fixture/400x400";
const ORDER: [u32; 13] = [1, 2, 3, 4, 5, 6, 1, 8, 9, 10, 11, 12, 13];

#[derive(Clone, Copy)]
struct Album {
    ids: [&'static str; 2],
    title: &'static str,
    kind: ReleaseKind,
    date: &'static str,
    barcode: &'static str,
    order: &'static [u32],
    version: Option<&'static str>,
}

const RELEASES: [Album; 4] = [
    Album {
        ids: [SPOTIFY_ALBUM, YANDEX_ALBUM],
        title: STANDARD,
        kind: ReleaseKind::Album,
        date: "2024-07-12",
        barcode: "012345678905",
        order: &ORDER,
        version: None,
    },
    Album {
        // This distinct edition has no linked source and a conflicting barcode and tracklist.
        ids: [SPOTIFY_DELUXE, ""],
        title: DELUXE_TITLE,
        kind: ReleaseKind::Album,
        date: "2024-10-20",
        barcode: "036000291452",
        order: &[1, 2, 3, 14],
        version: Some("Deluxe"),
    },
    Album {
        ids: [SPOTIFY_EP, YANDEX_EP],
        title: EP_TITLE,
        kind: ReleaseKind::Ep,
        date: "2024-02-02",
        barcode: "042100005264",
        order: &[21, 22, 23],
        version: None,
    },
    Album {
        ids: [SPOTIFY_SINGLE, YANDEX_SINGLE],
        title: SINGLE_TITLE,
        kind: ReleaseKind::Single,
        date: "2023-03-03",
        barcode: "4006381333931",
        order: &[31],
        version: None,
    },
];

pub(in crate::ui::music::detail::related_acceptance) fn seed(directory: &Path) -> gpui::Result<()> {
    let store = Store::open(directory)?;
    let connection = Connection::open(directory.join("mediadeka.sqlite3"))?;
    seed_accounts(&connection, [SPOTIFY, YANDEX])?;
    let audio = directory.join("native-release-tone.wav");
    write_tone(&audio)?;
    seed_artwork(directory, [SPOTIFY_COVER, YANDEX_COVER])?;

    let region = region();
    for (index, (provider, artist_id, cover, label, genre)) in [
        (
            SPOTIFY,
            SPOTIFY_ARTIST,
            SPOTIFY_COVER,
            SPOTIFY_LABEL,
            SPOTIFY_GENRE,
        ),
        (
            YANDEX,
            YANDEX_ARTIST,
            YANDEX_COVER,
            YANDEX_LABEL,
            YANDEX_GENRE,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let account = store.account(provider, &profile_id(provider))?.unwrap();
        let other = if index == 0 { YANDEX } else { SPOTIFY };
        let artist = reference(provider, ObjectKind::Artist, artist_id);
        let credit = ArtistCredit {
            name: ARTIST.into(),
            reference: Some(artist.clone()),
        };
        let mut artist_page = MusicPage::new(artist, ARTIST.into());
        artist_page.artist_details = Some(ArtistDetails {
            releases_extended: true,
            ..Default::default()
        });
        let mut albums = Vec::new();
        for album in RELEASES {
            let id = album.ids[index];
            if id.is_empty() {
                continue;
            }
            let object = reference(provider, ObjectKind::Album, id);
            let mut page = MusicPage::new(object.clone(), album.title.into());
            page.artists = vec![ARTIST.into()];
            page.artist_credits = vec![credit.clone()];
            page.year = album.date.get(..4).and_then(|year| year.parse().ok());
            page.artwork = Some(cover.into());
            page.barcode = Some(album.barcode.into());
            page.version = album.version.map(str::to_owned);
            page.single = album.kind == ReleaseKind::Single;
            let other_id = album.ids[1 - index];
            page.release_details = Some(ReleaseDetails {
                kind: Some(album.kind),
                date: Some(album.date.into()),
                label: Some(label.into()),
                genres: vec![genre.into()],
                profile_links: (!other_id.is_empty())
                    .then(|| reference(other, ObjectKind::Album, other_id))
                    .into_iter()
                    .collect(),
                track_count: Some(album.order.len()),
                ..Default::default()
            });
            let item = HomeItem {
                id: if provider == SPOTIFY {
                    format!("spotify:album:{id}")
                } else {
                    format!("album:{id}")
                },
                title: album.title.into(),
                subtitle: ARTIST.into(),
                url: object.url(),
                artwork: page.artwork.clone(),
            };
            artist_page.releases.push(item.clone());
            albums.push(SavedItem {
                item,
                added: None,
                year: page.year,
            });
            for &number in album.order {
                let id = track_id(provider, &object.id, number);
                let recording_audio = directory.join(format!("recording-{number:02}.wav"));
                if !recording_audio.is_file() {
                    fs::copy(&audio, &recording_audio)?;
                }
                let track = PlaylistTrack {
                    id: id.clone(),
                    title: track_title(number),
                    artist: ARTIST.into(),
                    artists: vec![ARTIST.into()],
                    artist_credits: vec![credit.clone()],
                    album: Some(album.title.into()),
                    album_ref: Some(object.clone()),
                    artwork: page.artwork.clone(),
                    duration: Some(20),
                    media: Some(Media::File(recording_audio)),
                    added: None,
                };
                if album.version.is_none() {
                    let mut recording = MusicPage::new(
                        reference(provider, ObjectKind::Track, &id),
                        track.title.clone(),
                    );
                    recording.artists = track.artists.clone();
                    recording.artist_credits = track.artist_credits.clone();
                    recording.album = track.album.clone();
                    recording.album_ref = track.album_ref.clone();
                    recording.tracks = vec![track.clone()];
                    assert!(store.save_music_snapshot(
                        provider,
                        Some(&account),
                        &region,
                        &format!("track:{id}"),
                        &recording
                    )?);
                }
                page.tracks.push(track);
            }
            assert!(store.save_music_snapshot(
                provider,
                Some(&account),
                &region,
                &format!("album:{id}"),
                &page
            )?);
        }
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            &format!("artist:{artist_id}"),
            &artist_page
        )?);
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            "saved-albums",
            &Collection::Albums(albums)
        )?);
    }
    Ok(())
}

pub(in crate::ui::music::detail::related_acceptance) fn expected_tracks(
    provider: ProviderId,
    title: &str,
) -> Vec<String> {
    let release = RELEASES
        .iter()
        .find(|release| release.title == title)
        .unwrap();
    let album_id = release.ids[usize::from(provider == YANDEX)];
    release
        .order
        .iter()
        .map(|number| track_id(provider, album_id, *number))
        .collect()
}

fn track_title(number: u32) -> String {
    format!("Морская запись {number:02}")
}

pub(super) fn track_id(provider: ProviderId, album_id: &str, number: u32) -> String {
    if provider == SPOTIFY {
        format!("RelTrack{number:014}")
    } else {
        format!("{}:{album_id}", 8_200_000_003_000 + u64::from(number))
    }
}
