use std::{fs, io, path::Path};

use rusqlite::{Connection, params};

use crate::{
    music::{
        ArtistDetails, ArtistReleaseMetadata, MusicPage, ObjectKind, ObjectRef, ReleaseKind, region,
    },
    playlist::{ArtistCredit, Media, PlaylistTrack},
    providers::{
        Capabilities, HomeItem, ProviderId,
        collections::{Collection, SavedItem},
    },
    storage::Store,
    ui::MainView,
};

pub(super) const TITLE: &str = "Полярная линия";
pub(super) const MAIN_PROVIDER: ProviderId = ProviderId::Spotify;
pub(super) const LINK_PROVIDER: ProviderId = ProviderId::YandexMusic;
pub(super) const MAIN_ARTIST: &str = "UArtistMain00000000001";
pub(super) const LINK_ARTIST: &str = "71501";
pub(super) const OTHER_ARTIST: &str = "71502";
pub(super) const MAIN_ALBUM: &str = "UAlbumMatch00000000001";
pub(super) const LINK_ALBUM: &str = "72501";
pub(super) const DELUXE: &str = "UAlbumDeluxe0000000001";
pub(super) const EP: &str = "UAlbumShort00000000001";
pub(super) const SINGLE: &str = "72502";
pub(super) const OTHER_ALBUM: &str = "72503";
pub(super) const MAIN_RELEASE: &str = "Ночной прилив";
pub(super) const OTHER_RELEASE: &str = "Тёмные волны";
pub(super) const MAIN_BIO: &str = "Дуэт записывает музыку на севере.";
pub(super) const LINK_BIO: &str = "Электронный дуэт из северного города.";
pub(super) const MAIN_GENRE: &str = "Электроника";
pub(super) const LINK_GENRE: &str = "Дрим-поп";
pub(super) const PORTRAIT: &str = "https://i.scdn.co/image/unified-artist-portrait";

const COVER: &str = "https://i.scdn.co/image/unified-artist-release";
const AUDIO_DURATION: u32 = 20;

struct Edition {
    id: &'static str,
    title: &'static str,
    date: &'static str,
    kind: ReleaseKind,
    barcode: Option<&'static str>,
    version: Option<&'static str>,
}

const STANDARD: Edition = Edition {
    id: MAIN_ALBUM,
    title: MAIN_RELEASE,
    date: "2025-08-03",
    kind: ReleaseKind::Album,
    barcode: Some("012345678905"),
    version: None,
};
const SPOTIFY_RELEASES: &[Edition] = &[
    STANDARD,
    Edition {
        id: DELUXE,
        title: "Ночной прилив (Deluxe)",
        date: "2026-02-18",
        kind: ReleaseKind::Album,
        barcode: Some("036000291452"),
        version: Some("Deluxe"),
    },
    Edition {
        id: EP,
        title: "Короткий сигнал",
        date: "2024-03-12",
        kind: ReleaseKind::Ep,
        barcode: None,
        version: None,
    },
];
const YANDEX_RELEASES: &[Edition] = &[
    Edition {
        id: LINK_ALBUM,
        ..STANDARD
    },
    Edition {
        id: SINGLE,
        title: "Пятый берег",
        date: "2023-04-15",
        kind: ReleaseKind::Single,
        barcode: None,
        version: None,
    },
];
const OTHER_RELEASES: &[Edition] = &[Edition {
    id: OTHER_ALBUM,
    title: OTHER_RELEASE,
    date: "2024-01-01",
    kind: ReleaseKind::Album,
    barcode: None,
    version: None,
}];

pub(in crate::ui::music::detail::related_acceptance) fn profile_id(provider: ProviderId) -> String {
    format!("capture-{}", provider.as_str())
}

pub(in crate::ui::music::detail::related_acceptance) fn reference(
    provider: ProviderId,
    kind: ObjectKind,
    id: &str,
) -> ObjectRef {
    ObjectRef::native(provider, kind, id.into()).expect("valid fixture object")
}

fn item(reference: &ObjectRef, title: &str, artwork: Option<&str>) -> HomeItem {
    let name = format!("{}:{}", reference.kind.path(), reference.id);
    HomeItem {
        id: if reference.provider == MAIN_PROVIDER {
            format!("spotify:{name}")
        } else {
            name
        },
        title: title.into(),
        subtitle: if reference.kind == ObjectKind::Album {
            TITLE.into()
        } else {
            String::new()
        },
        url: reference.url(),
        artwork: artwork.map(str::to_owned),
    }
}

pub(super) fn seed(directory: &Path) -> gpui::Result<()> {
    let store = Store::open(directory)?;
    let audio = directory.join("native-artist-tone.wav");
    write_tone(&audio)?;
    let connection = Connection::open(directory.join("mediadeka.sqlite3"))?;
    seed_accounts(&connection, [MAIN_PROVIDER, LINK_PROVIDER])?;
    let region = region();
    let main = reference(MAIN_PROVIDER, ObjectKind::Artist, MAIN_ARTIST);
    let linked = reference(LINK_PROVIDER, ObjectKind::Artist, LINK_ARTIST);
    let other = reference(LINK_PROVIDER, ObjectKind::Artist, OTHER_ARTIST);
    for (artist, editions, details) in [
        (
            &main,
            SPOTIFY_RELEASES,
            ArtistDetails {
                profile_links: vec![linked.clone()],
                biography: Some(MAIN_BIO.into()),
                genres: vec![MAIN_GENRE.into()],
                monthly_listeners: Some(31_440),
                ..Default::default()
            },
        ),
        (
            &linked,
            YANDEX_RELEASES,
            ArtistDetails {
                profile_links: vec![main.clone()],
                biography: Some(LINK_BIO.into()),
                genres: vec![LINK_GENRE.into(), MAIN_GENRE.to_lowercase()],
                monthly_listeners: Some(7_100),
                ..Default::default()
            },
        ),
        (
            &other,
            OTHER_RELEASES,
            ArtistDetails {
                biography: Some("Отдельный коллектив с тем же названием.".into()),
                ..Default::default()
            },
        ),
    ] {
        let provider = artist.provider;
        let account = store.account(provider, &profile_id(provider))?.unwrap();
        let mut page = MusicPage::new(artist.clone(), TITLE.into());
        if artist == &main {
            page.artwork = Some(PORTRAIT.into());
        }
        let mut details = details;
        for edition in editions {
            let album = reference(provider, ObjectKind::Album, edition.id);
            let card = item(&album, edition.title, Some(COVER));
            details.release_metadata.insert(
                card.id.clone(),
                ArtistReleaseMetadata {
                    kind: Some(edition.kind),
                    date: Some(edition.date.into()),
                    barcode: edition.barcode.map(str::to_owned),
                    version: edition.version.map(str::to_owned),
                    ..Default::default()
                },
            );
            page.releases.push(card);
            let mut release = MusicPage::new(album.clone(), edition.title.into());
            release.artwork = Some(COVER.into());
            release.artists = vec![TITLE.into()];
            release.artist_credits = vec![ArtistCredit {
                name: TITLE.into(),
                reference: Some(artist.clone()),
            }];
            release.tracks = vec![PlaylistTrack {
                id: format!("tone-{}", album.id),
                title: "Запись для приёмки".into(),
                artist: TITLE.into(),
                artists: release.artists.clone(),
                artist_credits: release.artist_credits.clone(),
                album: Some(edition.title.into()),
                album_ref: Some(album),
                artwork: None,
                added: None,
                duration: Some(AUDIO_DURATION),
                media: Some(Media::File(audio.clone())),
            }];
            assert!(store.save_music_snapshot(
                provider,
                Some(&account),
                &region,
                &format!("album:{}", edition.id),
                &release
            )?);
        }
        if artist != &other {
            page.tracks = vec![PlaylistTrack {
                id: "artist-tone".into(),
                title: "Запись для приёмки".into(),
                artist: TITLE.into(),
                artists: vec![TITLE.into()],
                artist_credits: vec![ArtistCredit {
                    name: TITLE.into(),
                    reference: Some(artist.clone()),
                }],
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: Some(AUDIO_DURATION),
                media: Some(Media::File(audio.clone())),
            }];
        }
        page.artist_details = Some(details);
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            &format!("artist:{}", artist.id),
            &page
        )?);
    }
    for (provider, artists) in [
        (MAIN_PROVIDER, &[main][..]),
        (LINK_PROVIDER, &[linked, other][..]),
    ] {
        let collection = Collection::Artists(
            artists
                .iter()
                .map(|artist| SavedItem {
                    item: item(artist, TITLE, None),
                    added: None,
                    year: None,
                })
                .collect(),
        );
        let account = store.account(provider, &profile_id(provider))?.unwrap();
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            "followed-artists",
            &collection
        )?);
    }
    seed_artwork(directory, [PORTRAIT, COVER])
}

pub(in crate::ui::music::detail::related_acceptance) fn age_snapshot(
    directory: &Path,
    provider: ProviderId,
    slot: &str,
    age_ms: i64,
) -> gpui::Result<()> {
    let connection = Connection::open(directory.join("mediadeka.sqlite3"))?;
    assert_eq!(
        connection.execute(
            "UPDATE music_snapshot SET saved_at_ms = saved_at_ms - ?4
         WHERE provider = ?1 AND profile_id = ?2 AND slot = ?3",
            params![provider.as_str(), profile_id(provider), slot, age_ms],
        )?,
        1
    );
    Ok(())
}

pub(in crate::ui::music::detail::related_acceptance) fn seed_accounts(
    connection: &Connection,
    providers: impl IntoIterator<Item = ProviderId>,
) -> gpui::Result<()> {
    let capabilities = serde_json::to_string(&Capabilities {
        home: true,
        profile_selection: false,
        device_code: false,
    })?;
    for provider in providers {
        let profile = profile_id(provider);
        // Fixtures exercise the real account-scoped cache without creating vault entries.
        connection.execute(
            "INSERT INTO account VALUES (?1, ?2, 'Проверка', ?3, hex(randomblob(16)))",
            params![provider.as_str(), profile, capabilities],
        )?;
        connection.execute(
            "INSERT INTO account_source VALUES (?1, ?2)",
            params![provider.as_str(), profile],
        )?;
    }
    Ok(())
}

pub(in crate::ui::music::detail::related_acceptance) fn seed_artwork<'a>(
    directory: &Path,
    urls: impl IntoIterator<Item = &'a str>,
) -> gpui::Result<()> {
    let source = include_bytes!("../../../../../../assets/home-hero.png");
    let preview = image::load_from_memory(source)?.resize_to_fill(
        320,
        320,
        image::imageops::FilterType::Triangle,
    );
    let art = directory.join("native-artist-portrait.cover");
    // The artwork seed accepts an inline cache record: one PNG tag byte, then image bytes.
    let mut record = io::Cursor::new(vec![2]);
    record.set_position(1);
    preview.write_to(&mut record, image::ImageFormat::Png)?;
    fs::write(&art, record.into_inner())?;
    for url in urls {
        MainView::seed_artist_artwork_for_capture(directory, url, &art)?;
    }
    Ok(())
}

pub(in crate::ui::music::detail::related_acceptance) fn write_tone(path: &Path) -> io::Result<()> {
    const RATE: u32 = 48_000;
    const FRAME_BYTES: u16 = 2;
    let bytes = RATE * AUDIO_DURATION * u32::from(FRAME_BYTES);
    let mut pcm = Vec::with_capacity(44 + bytes as usize);
    pcm.extend(b"RIFF");
    pcm.extend((36 + bytes).to_le_bytes());
    pcm.extend(b"WAVEfmt ");
    pcm.extend(16_u32.to_le_bytes());
    pcm.extend(1_u16.to_le_bytes());
    pcm.extend(1_u16.to_le_bytes());
    pcm.extend(RATE.to_le_bytes());
    pcm.extend((RATE * u32::from(FRAME_BYTES)).to_le_bytes());
    pcm.extend(FRAME_BYTES.to_le_bytes());
    pcm.extend(16_u16.to_le_bytes());
    pcm.extend(b"data");
    pcm.extend(bytes.to_le_bytes());
    for frame in 0..RATE * AUDIO_DURATION {
        let phase = f64::from(frame % RATE) * 330. * std::f64::consts::TAU / f64::from(RATE);
        pcm.extend(((phase.sin() * 180.) as i16).to_le_bytes());
    }
    fs::write(path, pcm)
}
