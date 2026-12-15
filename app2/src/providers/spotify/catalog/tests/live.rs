use crate::{providers::live_tests::profile_snapshot, storage::Store, telemetry::diagnostics};

use super::*;

#[test]
#[ignore = "reads one public discography using a saved native Spotify connection"]
fn live_spotify_discography_continues_to_exact_terminal_page() {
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
    let cancelled = AtomicBool::new(false);
    let id = "43ZHCT0cAZBISjO8DG9PnE";
    let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, id.into()).unwrap();
    diagnostics::start();
    let started = std::time::Instant::now();
    let mut page = catalog::read(&reference, Some(&credentials), &cancelled)
        .unwrap_or_else(|error| panic!("artist overview: {:?}", error.kind));
    let overview_count = page.releases.len();
    let mut expected = HashSet::new();
    let mut external_total = None;
    let mut group_rows = 0;
    let mut pages = 0;
    let mut reference_valid = true;
    let result: Result<(), ProviderError> = (|| {
        for _ in 0..4 {
            let previous = page.clone();
            discography::extend_observed(
                &mut page,
                Some(&credentials),
                &cancelled,
                |offset, raw| {
                    let artist = &raw["artistUnion"];
                    let all = &artist["discography"]["all"];
                    let Some(offset) = offset else {
                        external_total = all["totalCount"].as_u64();
                        println!("discography overview total_groups={external_total:?}");
                        return;
                    };
                    println!(
                        "page offset={offset} groups={:?} first_group_has_editions={}",
                        all["items"].as_array().map(Vec::len),
                        all["items"][0]["releases"]["items"].is_array(),
                    );
                    let Some((groups, ids)) = reference_page(all) else {
                        reference_valid = false;
                        return;
                    };
                    reference_valid &= offset == group_rows;
                    pages += 1;
                    group_rows += groups;
                    expected.extend(ids);
                },
            )?;
            if !discography::can_continue_artist_releases(&previous, &page) {
                break;
            }
        }
        Ok(())
    })();
    let loaded: HashSet<_> = page
        .releases
        .iter()
        .filter_map(|row| ObjectRef::from_item(PROVIDER, row))
        .filter(|object| object.provider == PROVIDER && object.kind == ObjectKind::Album)
        .map(|object| object.id)
        .collect();
    let complete = page
        .artist_details
        .as_ref()
        .is_some_and(|details| details.releases_extended);
    let missing = expected.difference(&loaded).count();
    let extra = loaded.difference(&expected).count();
    let status = if result.is_ok()
        && complete
        && reference_valid
        && pages > 1
        && group_rows > overview_count
        && external_total == Some(group_rows as u64)
        && page.reference == reference
        && !expected.is_empty()
        && loaded.len() == page.releases.len()
        && missing == 0
        && extra == 0
    {
        "complete"
    } else {
        "partial"
    };
    let error = result.as_ref().err().map(|error| error.kind);
    diagnostics::stop();
    if let Some(report) = diagnostics::report() {
        let report: Value = serde_json::from_slice(&report).expect("transport diagnostics");
        let statuses: Vec<_> = report["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|event| {
                let operation = event["operation"].as_str()?;
                matches!(
                    operation,
                    "queryArtistOverview"
                        | "queryArtistDiscographyOverview"
                        | "queryArtistDiscographyAll"
                )
                .then_some((
                    operation,
                    event["status"].as_u64()?,
                    event["retry_after_us"].as_u64(),
                ))
            })
            .collect();
        println!("pathfinder responses (status, retry_after_us)={statuses:?}");
    }
    diagnostics::clear();
    println!(
        "artist public-1 overview={overview_count} pages={pages} groups={group_rows} total_groups={external_total:?} expected_ids={} loaded_ids={} expected_minus_loaded={missing} loaded_minus_expected={extra} claimed_complete={complete} error={error:?} status={status} elapsed_ms={}",
        expected.len(),
        loaded.len(),
        started.elapsed().as_millis(),
    );
    assert_eq!(status, "complete");
}

#[derive(serde::Deserialize)]
struct AlbumReference {
    id: String,
    recordings: Vec<(String, bool)>,
}

fn reference_page(value: &Value) -> Option<(usize, HashSet<String>)> {
    let groups = value["items"].as_array()?;
    let mut ids = HashSet::new();
    for group in groups {
        let editions = group["releases"]["items"].as_array()?;
        for edition in editions {
            let native = edition["uri"]
                .as_str()
                .and_then(|uri| uri.strip_prefix("spotify:album:"));
            let id = native
                .or_else(|| edition["id"].as_str())
                .filter(|id| valid_id(id))?;
            ids.insert(id.to_owned());
        }
    }
    Some((groups.len(), ids))
}

#[test]
#[ignore = "reads Spotify album availability without refreshing the saved connection"]
fn live_spotify_album_availability() {
    let path =
        std::env::var_os("MEDIADEKA_SPOTIFY_ALBUM_REFERENCE").expect("public album reference");
    let albums: Vec<AlbumReference> =
        serde_json::from_slice(&std::fs::read(path).expect("read public album reference"))
            .expect("decode public album reference");
    assert!((1..=4).contains(&albums.len()));
    let mut albums_seen = HashSet::new();
    for (index, album) in albums.iter().enumerate() {
        assert!(
            valid_id(&album.id)
                && albums_seen.insert(album.id.clone())
                && !album.recordings.is_empty()
                && album.recordings.iter().all(|(id, _)| valid_id(id)),
            "invalid public album reference {}",
            index + 1
        );
    }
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
    let cancelled = AtomicBool::new(false);
    let mut failures = 0;
    for (index, album) in albums.into_iter().enumerate() {
        let number = index + 1;
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Album, album.id).unwrap();
        let page = match catalog::read(&reference, Some(&credentials), &cancelled) {
            Ok(page) => page,
            Err(error) if matches!(error.kind, ErrorKind::Unavailable | ErrorKind::Rejected) => {
                println!("album {number} skipped {:?}", error.kind);
                failures += 1;
                continue;
            }
            Err(error) => panic!("album {number}: {:?}", error.kind),
        };
        let unavailable = |index: usize, playable: bool| (!playable).then_some(index + 1);
        let public_unavailable: Vec<_> = album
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
        let reported = page
            .release_details
            .as_ref()
            .and_then(|details| details.track_count);
        failures += usize::from(!ordered || !bound || reported != Some(album.recordings.len()));
        println!(
            "album {number} expected={} loaded={} reported={reported:?} ordered={ordered} bound={bound} public_unavailable={public_unavailable:?} loaded_unavailable={loaded_unavailable:?}",
            album.recordings.len(),
            page.tracks.len(),
        );
    }
    assert_eq!(failures, 0, "partial, unverified, invalid or skipped cases");
}
