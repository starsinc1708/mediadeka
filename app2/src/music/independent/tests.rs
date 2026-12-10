use super::*;
use crate::{model::public_link, music::identity::IdentityScheme};

fn artist(id: &str, title: &str) -> CatalogHit {
    CatalogHit::new(
        public_link(&format!("https://music.apple.com/us/artist/{id}")).unwrap(),
        title.to_owned(),
    )
}

#[test]
fn matching_names_do_not_merge_without_evidence() {
    let a = artist("1", "Иван");
    let mut b = artist("2", "Иван");
    assert_eq!(
        rank::aggregate(
            vec![(0, a.clone()), (0, b.clone())],
            &SearchQuery::parse("Иван").unwrap()
        )
        .len(),
        2
    );
    b.sources.push(a.link.clone());
    let result = rank::aggregate(vec![(0, a), (0, b)], &SearchQuery::parse("Иван").unwrap());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].sources.len(), 1);
}

#[test]
fn namespace_and_id_must_match_public_route() {
    let id = "6044f3d9-11b7-460c-b68d-5e37746fa2ab";
    let mut link = PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Album,
        id: id.to_owned(),
        url: format!("https://musicbrainz.org/release-group/{id}"),
    };
    assert_eq!(
        CatalogSource::from_link(&link),
        Some(CatalogSource::MusicBrainz)
    );
    let group = CatalogHit::new(link.clone(), "Album".into());
    link.url = format!("https://musicbrainz.org/release/{id}");
    let release = CatalogHit::new(link.clone(), "Album".into());
    assert_eq!(
        rank::aggregate(
            vec![(0, group), (0, release)],
            &SearchQuery::parse("album").unwrap()
        )
        .len(),
        2
    );
    link.url = format!("https://musicbrainz.org.example/release/{id}");
    assert_eq!(CatalogSource::from_link(&link), None);
    let mut apple = artist("1", "X").link;
    apple.url.push_str("?tracking=oops");
    assert_eq!(CatalogSource::from_link(&apple), None);
}

#[test]
fn conflicting_evidence_blocks_alias_even_when_titles_and_aliases_match() {
    let mut a = artist("1", "Emma");
    let mut b = artist("2", "Emma");
    a.identities.push((
        IdentityScheme::ArtistMbid,
        "6044f3d9-11b7-460c-b68d-5e37746fa2ab".into(),
    ));
    b.identities.push((
        IdentityScheme::ArtistMbid,
        "6044f3d9-11b7-460c-b68d-5e37746fa2ac".into(),
    ));
    b.sources.push(a.link.clone());
    assert_eq!(
        rank::aggregate(vec![(0, a), (0, b)], &SearchQuery::parse("Emma").unwrap()).len(),
        2
    );
}

#[test]
fn public_free_text_does_not_export_pasted_paths_trackers_or_credentials() {
    for private in [
        r"C:\Users\Me\Music\song.flac",
        "/home/user/private.flac",
        "~/Music/x",
        r"\\server\share",
        "artist magnet:?xt=urn:btih:deadbeef",
        "spotify:artist:abcd",
        "file:/private/file",
        "data:audio/wav;base64,xxx",
        "private https://tracker.invalid/a",
        "tracker?passkey=private",
        "share access_token=private",
    ] {
        assert!(!public_query(private), "{private}");
    }
    for music in ["AC/DC", "Songs: Ohia", "Иван Дорн", "Björk – Jóga"] {
        assert!(public_query(music), "{music}");
    }
}
