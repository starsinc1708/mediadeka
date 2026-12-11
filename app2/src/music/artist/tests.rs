use super::*;
use crate::model::musicbrainz_artist_from_url;
use crate::music::ArtistDetails;

const MBID: &str = "e8374d3a-3f6e-4e36-9276-a950ba57b342";
const OTHER_MBID: &str = "90f7ccc6-0b4a-4078-846b-40cde000a1a8";

fn artist(provider: ProviderId, id: &str) -> MusicPage {
    MusicPage::new(
        ObjectRef::native(provider, ObjectKind::Artist, id.into()).unwrap(),
        "Тёзка".into(),
    )
}

fn details(page: &mut MusicPage) -> &mut ArtistDetails {
    page.artist_details
        .get_or_insert_with(ArtistDetails::default)
}

fn release(page: &mut MusicPage, id: &str, title: &str, code: &str, date: &str, kind: ReleaseKind) {
    page.releases.push(HomeItem {
        id: id.into(),
        title: title.into(),
        subtitle: String::new(),
        url: None,
        artwork: None,
    });
    details(page).release_metadata.insert(
        id.into(),
        ArtistReleaseMetadata {
            barcode: Some(code.into()),
            date: Some(date.into()),
            kind: Some(kind),
            ..Default::default()
        },
    );
}

fn scope(page: MusicPage, profile: &str) -> ScopedPage {
    ScopedPage {
        page: std::sync::Arc::new(page),
        profile: Some(profile.into()),
        receipt: None,
    }
}

#[test]
fn names_and_unverified_release_titles_do_not_confirm_artists() {
    let mut a = artist(ProviderId::YandexMusic, "101");
    let mut b = artist(ProviderId::Jellyfin, "102");
    for page in [&mut a, &mut b] {
        release(page, "album:303", "Первый", "", "2022", ReleaseKind::Album);
        release(page, "album:304", "Второй", "", "2023", ReleaseKind::Album);
    }
    assert_eq!(identity(&a, &b), None);
    assert_eq!(crate::music::same_object(&a, &b), None);
    details(&mut a).identity_ids.push(MBID.to_ascii_uppercase());
    details(&mut b).identity_ids.push(MBID.into());
    assert_eq!(identity(&a, &b), Some(IdentityEvidence::MusicBrainz));
    details(&mut b).identity_ids.push(OTHER_MBID.into());
    assert_eq!(identity(&a, &b), None);
}

#[test]
fn explicit_links_work_with_distinct_titles_but_conflicting_ids_do_not() {
    let mut a = artist(ProviderId::YandexMusic, "101");
    let mut b = artist(ProviderId::Spotify, "AAAAAAAAAAAAAAAAAAAAAA");
    b.title = "Confirmed alias".into();
    details(&mut a).profile_links.push(b.reference.clone());
    assert_eq!(identity(&a, &b), Some(IdentityEvidence::ProviderLink));
    assert_eq!(identity(&b, &a), Some(IdentityEvidence::ProviderLink));
    details(&mut a).identity_ids.push(MBID.into());
    details(&mut b).identity_ids.push(OTHER_MBID.into());
    assert_eq!(identity(&a, &b), None);
}

#[test]
fn edition_groups_preserve_distinct_issues_and_exact_platform_routes() {
    let mut a = artist(ProviderId::YandexMusic, "101");
    let mut b = artist(ProviderId::Spotify, "AAAAAAAAAAAAAAAAAAAAAA");
    release(
        &mut a,
        "album:303",
        "Диск",
        "0781234567800",
        "2024-02-03",
        ReleaseKind::Album,
    );
    release(
        &mut a,
        "album:304",
        "Диск (Deluxe)",
        "0781234567800",
        "2024-03-04",
        ReleaseKind::Album,
    );
    release(
        &mut b,
        "spotify:album:BBBBBBBBBBBBBBBBBBBBBB",
        "Диск",
        "781234567800",
        "2024",
        ReleaseKind::Album,
    );
    release(
        &mut b,
        "spotify:album:CCCCCCCCCCCCCCCCCCCCCC",
        "Диск (Live)",
        "781234567800",
        "2024",
        ReleaseKind::Ep,
    );
    let profile = ArtistProfile::new(vec![scope(a, "yandex-test"), scope(b, "spotify-test")]);
    assert_eq!(profile.sources.len(), 2);
    assert_eq!(profile.releases.len(), 3);
    let standard = profile
        .releases
        .iter()
        .find(|release| release.variants.len() == 2)
        .unwrap();
    assert_eq!(standard.kind, Some(ReleaseKind::Album));
    assert_eq!(standard.date.as_deref(), Some("2024-02-03"));
    assert_eq!(standard.variants[0].object.id, "303");
    assert_eq!(standard.variants[0].profile.as_deref(), Some("yandex-test"));
    assert_eq!(standard.variants[1].object.id, "BBBBBBBBBBBBBBBBBBBBBB");
    assert_eq!(
        standard.variants[1].profile.as_deref(),
        Some("spotify-test")
    );
}

#[test]
fn a_title_without_stable_evidence_or_conflicting_edition_fields_stays_separate() {
    let mut a = artist(ProviderId::YandexMusic, "101");
    let mut b = artist(ProviderId::Spotify, "AAAAAAAAAAAAAAAAAAAAAA");
    release(&mut a, "album:303", "Диск", "", "2024", ReleaseKind::Album);
    release(
        &mut b,
        "spotify:album:BBBBBBBBBBBBBBBBBBBBBB",
        "Диск",
        "",
        "2024",
        ReleaseKind::Album,
    );
    let profiles = vec![scope(a.clone(), "ya"), scope(b.clone(), "sp")];
    assert_eq!(ArtistProfile::new(profiles).releases.len(), 2);
    details(&mut a)
        .release_metadata
        .get_mut("album:303")
        .unwrap()
        .barcode = Some("0781234567800".into());
    let props = details(&mut b)
        .release_metadata
        .get_mut("spotify:album:BBBBBBBBBBBBBBBBBBBBBB")
        .unwrap();
    props.barcode = Some("0781234567800".into());
    props.version = Some("Deluxe".into());
    let profiles = vec![scope(a, "ya"), scope(b, "sp")];
    assert_eq!(ArtistProfile::new(profiles).releases.len(), 2);
}

#[test]
fn a_release_mbid_groups_localized_titles_but_deluxe_stays_separate() {
    let mut yandex = artist(ProviderId::YandexMusic, "100");
    let mut jellyfin = artist(ProviderId::Jellyfin, "x1");
    let mut spotify = artist(ProviderId::Spotify, "AAAAAAAAAAAAAAAAAAAAAA");
    for (page, id, title) in [
        (&mut yandex, "album:200", "Осенний свет"),
        (&mut jellyfin, "album:x2", "Autumn Light"),
        (
            &mut spotify,
            "spotify:album:BBBBBBBBBBBBBBBBBBBBBB",
            "Autumn Light (Deluxe)",
        ),
    ] {
        release(page, id, title, "", "2024", ReleaseKind::Album);
        details(page)
            .release_metadata
            .get_mut(id)
            .unwrap()
            .musicbrainz_release_id = Some(MBID.into());
    }
    let profile = ArtistProfile::new(vec![
        scope(yandex, "ya"),
        scope(spotify, "sp"),
        scope(jellyfin, "jf"),
    ]);
    assert_eq!(profile.releases.len(), 2);
    let standard = profile
        .releases
        .iter()
        .find(|item| item.variants.len() == 2)
        .unwrap();
    assert_eq!(standard.variants[0].item.title, "Осенний свет");
    assert_eq!(standard.variants[1].item.title, "Autumn Light");
}

#[test]
fn shared_release_id_does_not_group_conflicting_version_markers() {
    for (left, left_version, right, right_version, expected) in [
        ("Релиз (Clean)", None, "Release (Explicit)", None, 2),
        ("Релиз", None, "Release — Remix", None, 2),
        ("Релиз [ремикс]", None, "Release (Remix)", None, 1),
        ("Clean Slate", None, "С чистого листа", None, 1),
        ("Edition (Cover Me)", None, "Накрой меня", None, 1),
        (
            "Cover Me",
            Some("Remaster"),
            "Накрой меня",
            Some("Remaster"),
            1,
        ),
        (
            "Release (Radio Edit)",
            Some("Radio Edit"),
            "Release (Radio Edit)",
            Some("Edit"),
            2,
        ),
        ("Title", None, "Title Deluxe Edition", None, 2),
        ("Title", None, "Title Live", None, 2),
        ("Title", None, "Title 2011 Remastered", None, 2),
        ("Title Remaster", None, "Title Deluxe Remastered", None, 2),
        ("Title", Some("Radio Edit"), "Title [Radio Edit]", None, 1),
        ("Title", Some("Explicit"), "Title (Clean)", None, 2),
        (
            "Title (Clean) [Remaster]",
            Some("Clean"),
            "Title (Clean) (Remaster)",
            None,
            1,
        ),
        (
            "Title (Clean)",
            Some("Explicit"),
            "Title (Clean)",
            Some("Explicit"),
            2,
        ),
        (
            "Title (Clean) [Remaster]",
            None,
            "Title (Explicit) [Remaster]",
            None,
            2,
        ),
        ("Title (Live at Wembley)", None, "Title", None, 2),
        ("Title (Live Forever)", None, "Жить вечно", None, 1),
        ("Title (Live in Berlin)", None, "Title", None, 2),
        ("Title (Live from Paris)", None, "Title", None, 2),
        ("Title (Live from)", None, "Title", None, 1),
        ("Title (Remastered by Bob Ludwig)", None, "Title", None, 2),
        ("Title (Remastered Life)", None, "Title", None, 1),
        (
            "Title (Clean) [Bonus Tracks]",
            None,
            "Title (Explicit) [Bonus Tracks]",
            None,
            2,
        ),
        (
            "Title (Live) [Bonus Tracks] Deluxe",
            None,
            "Title Deluxe",
            None,
            2,
        ),
        (
            "Title (Clean) Deluxe",
            None,
            "Title (Explicit) Deluxe",
            None,
            2,
        ),
        (
            "Title (Clean) Deluxe",
            Some("Clean"),
            "Название [чистая версия] делюкс",
            Some("Clean"),
            1,
        ),
        ("Title", Some("Clean"), "Title (Clean) Deluxe", None, 2),
        (
            "Title Deluxe",
            Some("Clean"),
            "Title (Clean) Deluxe",
            None,
            1,
        ),
        (
            "Edition (Cover Me) Deluxe",
            None,
            "Накрой меня делюкс",
            None,
            1,
        ),
        (
            "Title (Live at Wembley) Deluxe",
            None,
            "Title (Live at Wembley)",
            None,
            2,
        ),
        (
            "Title — Live at Wembley Deluxe",
            None,
            "Title — Live at Wembley",
            None,
            2,
        ),
        (
            "Title — Live at Wembley Deluxe",
            Some("Live at Wembley Deluxe"),
            "Название — Live at Wembley Deluxe",
            None,
            1,
        ),
        ("Title — Live at Deluxe", None, "Название — Live", None, 1),
        (
            "Title (Clean) — Remix Deluxe",
            None,
            "Title (Explicit) — Remix Deluxe",
            None,
            2,
        ),
        (
            "Title (Clean) — Live at Wembley",
            None,
            "Title (Explicit) — Live at Wembley",
            None,
            2,
        ),
    ] {
        let mut yandex = artist(ProviderId::YandexMusic, "101");
        let mut spotify = artist(ProviderId::Spotify, "AAAAAAAAAAAAAAAAAAAAAA");
        for (page, id, title, version) in [
            (&mut yandex, "album:303", left, left_version),
            (
                &mut spotify,
                "spotify:album:BBBBBBBBBBBBBBBBBBBBBB",
                right,
                right_version,
            ),
        ] {
            release(page, id, title, "", "2024", ReleaseKind::Album);
            let metadata = details(page).release_metadata.get_mut(id).unwrap();
            metadata.musicbrainz_release_id = Some(MBID.into());
            metadata.version = version.map(str::to_owned);
        }
        let profile = ArtistProfile::new(vec![scope(yandex, "ya"), scope(spotify, "sp")]);
        assert_eq!(
            profile.releases.len(),
            expected,
            "{left} {left_version:?} / {right} {right_version:?}"
        );
        for (provider, id) in [(ProviderId::YandexMusic, "ya"), (ProviderId::Spotify, "sp")] {
            assert!(
                profile
                    .releases
                    .iter()
                    .flat_map(|release| &release.variants)
                    .any(|variant| variant.object.provider == provider
                        && variant.profile.as_deref() == Some(id))
            );
        }
    }
}

#[test]
fn edition_suffix_peeling_strictly_shortens_titles() {
    for mut title in [
        " Название (Clean) — Live at Wembley Deluxe  ",
        "Альбом (Live) [Bonus Tracks] делюкс",
        "Title ( [ — Remastered",
        "Title ] — ",
        "  ",
    ] {
        for _ in 0..title.len() {
            let Some((base, _)) = edition_tail(title) else {
                break;
            };
            assert!(base.len() < title.len());
            title = base;
        }
        assert!(edition_tail(title).is_none());
    }
}

#[test]
fn musicbrainz_artist_url_is_exact_and_date_fullness_is_preserved() {
    assert_eq!(
        musicbrainz_artist_from_url(&format!("https://musicbrainz.org/artist/{MBID}")),
        Some(MBID.into())
    );
    assert_eq!(
        musicbrainz_artist_from_url(&format!("https://musicbrainz.org/release/{MBID}")),
        None
    );
    assert_eq!(
        musicbrainz_artist_from_url(&format!(
            "https://musicbrainz.org.evil.example/artist/{MBID}"
        )),
        None
    );
    assert_eq!(
        release_date("2024-03-04T00:00:00+00:00").as_deref(),
        Some("2024-03-04")
    );
    assert_eq!(release_date("2024-03").as_deref(), Some("2024-03"));
    assert_eq!(release_date("2024-13-01"), None);
}
