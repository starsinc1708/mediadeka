use crate::{providers::live_tests::profile_snapshot, storage::Store};

use super::*;

#[derive(serde::Deserialize)]
struct AlbumReference {
    label: String,
    id: String,
    recordings: Vec<(String, bool)>,
}

#[test]
#[ignore = "reads Spotify discography and availability without refreshing the saved connection"]
fn live_spotify_discography_and_availability() {
    let path =
        std::env::var_os("MEDIADEKA_SPOTIFY_ALBUM_REFERENCE").expect("public album reference");
    let albums: Vec<AlbumReference> =
        serde_json::from_slice(&std::fs::read(path).expect("read public album reference"))
            .expect("decode public album reference");
    assert!(albums.len() <= 4);
    let directory = profile_snapshot("MEDIADEKA_CATALOG_TEST_PROFILE");
    let store = Store::open(directory.path()).expect("open isolated profile");
    let account = store
        .preferred_account(PROVIDER)
        .expect("read Spotify account")
        .expect("saved Spotify account required");
    let credentials = store
        .credentials(&account)
        .expect("read isolated connection")
        .expect("saved Spotify connection required");
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = &credentials
    else {
        panic!("saved native Spotify connection required");
    };
    let cancelled = AtomicBool::new(false);
    for (label, id) in [
        ("miles-davis", "0kbYTNQb4Pb1rPbbaF0pT4"),
        ("elvis-presley", "43ZHCT0cAZBISjO8DG9PnE"),
    ] {
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, id.into()).unwrap();
        let started = std::time::Instant::now();
        let page = catalog::read(&reference, Some(&credentials), &cancelled)
            .unwrap_or_else(|error| panic!("{label}: {:?}", error.kind));
        let elapsed = started.elapsed().as_millis();
        let overview = with_session(client_id, saved, &cancelled, async |session| {
            pathfinder::artist(session, id).await
        })
        .unwrap_or_else(|error| panic!("{label} overview: {:?}", error.kind));
        let raw =
            &bound_artist_overview(&overview, &reference).expect("exact artist")["discography"];
        let totals = ARTIST_RELEASE_GROUPS.map(|group| raw[group]["totalCount"].as_u64());
        let received =
            ARTIST_RELEASE_GROUPS.map(|group| raw[group]["items"].as_array().map(Vec::len));
        let unique = page
            .releases
            .iter()
            .map(|row| row.id.as_str())
            .collect::<HashSet<_>>();
        let complete = page
            .artist_details
            .as_ref()
            .is_some_and(|details| details.releases_extended);
        assert_eq!(page.reference, reference);
        println!(
            "artist {label} total={totals:?} overview={received:?} loaded={} unique={} complete={complete} elapsed_ms={elapsed}",
            page.releases.len(),
            unique.len(),
        );
    }

    for album in albums {
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Album, album.id).unwrap();
        let page = match catalog::read(&reference, Some(&credentials), &cancelled) {
            Ok(page) => page,
            Err(error) if matches!(error.kind, ErrorKind::Unavailable | ErrorKind::Rejected) => {
                println!("album {} unavailable {:?}", album.label, error.kind);
                continue;
            }
            Err(error) => panic!("{}: {:?}", album.label, error.kind),
        };
        let unavailable = |index: usize, playable: bool| (!playable).then_some(index + 1);
        let reference_unavailable: Vec<_> = album
            .recordings
            .iter()
            .enumerate()
            .filter_map(|(index, (_, playable))| unavailable(index, *playable))
            .collect();
        let loaded_unavailable: Vec<_> = page
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, row)| unavailable(index, row.media.is_some()))
            .collect();
        let ordered = page
            .tracks
            .iter()
            .map(|row| row.id.as_str())
            .eq(album.recordings.iter().map(|(id, _)| id.as_str()));
        let bound = page.reference == reference
            && page
                .tracks
                .iter()
                .all(|row| row.album_ref.as_ref() == Some(&reference));
        println!(
            "album {} expected={} loaded={} ordered={ordered} bound={bound} public_unavailable={reference_unavailable:?} loaded_unavailable={loaded_unavailable:?}",
            album.label,
            album.recordings.len(),
            page.tracks.len(),
        );
    }
}
