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
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = &credentials
    else {
        panic!("saved native Spotify connection required");
    };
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
    let result = with_session(client_id, saved, &cancelled, async |session| {
        for _ in 0..4 {
            discography::extend_with(&mut page, async |offset| {
                let raw = pathfinder::artist_discography_page(session, id, offset).await?;
                let artist = &raw["artistUnion"];
                let all = &artist["discography"]["all"];
                println!(
                    "page offset={offset} artist_type={} native_artist_id={} total={:?} groups={:?} first_group_has_editions={}",
                    artist["__typename"] == "Artist",
                    artist["id"].is_string() || artist["uri"].is_string(),
                    all["totalCount"].as_u64(),
                    all["items"].as_array().map(Vec::len),
                    all["items"][0]["releases"]["items"].is_array(),
                );
                let Some(total) = all["totalCount"].as_u64() else {
                    return Err(invalid_response(PROVIDER));
                };
                let Some(groups) = all["items"].as_array() else {
                    return Err(invalid_response(PROVIDER));
                };
                if offset != group_rows || external_total.is_some_and(|prior| prior != total) {
                    return Err(invalid_response(PROVIDER));
                }
                for group in groups {
                    let Some(editions) = group["releases"]["items"].as_array() else {
                        return Err(invalid_response(PROVIDER));
                    };
                    for edition in editions {
                        let native = edition["uri"].as_str().and_then(|uri| uri.strip_prefix("spotify:album:"));
                        let Some(id) = native.or_else(|| edition["id"].as_str()).filter(|id| valid_id(id)) else {
                            return Err(invalid_response(PROVIDER));
                        };
                        expected.insert(id.to_owned());
                    }
                }
                pages += 1;
                group_rows += groups.len();
                external_total = Some(total);
                Ok(raw)
            }).await?;
            if external_total == Some(group_rows as u64) {
                break;
            }
        }
        Ok(())
    });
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
            .filter(|event| event["operation"] == "queryArtistDiscographyAll")
            .filter_map(|event| Some((event["status"].as_u64()?, event["retry_after_us"].as_u64())))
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

struct DiscographyReference {
    totals: [Option<u64>; 3],
    groups: [usize; 3],
    release_ids: HashSet<String>,
    partial: bool,
    counts_reported: bool,
}

impl DiscographyReference {
    fn read(value: &Value) -> Result<Self, &'static str> {
        let mut result = Self {
            totals: [None; 3],
            groups: [0; 3],
            release_ids: HashSet::new(),
            partial: false,
            counts_reported: true,
        };
        for (index, key) in ARTIST_RELEASE_GROUPS.into_iter().enumerate() {
            let category = &value[key];
            let groups = category["items"]
                .as_array()
                .ok_or("missing release groups")?;
            result.groups[index] = groups.len();
            result.totals[index] = result.check_count(category, groups.len())?;
            for group in groups {
                let releases = &group["releases"];
                let items = releases["items"]
                    .as_array()
                    .ok_or("missing grouped releases")?;
                if items.is_empty() {
                    return Err("empty release group");
                }
                result.check_count(releases, items.len())?;
                for item in items {
                    let id = field(item, "id")
                        .filter(|id| valid_id(id))
                        .ok_or("invalid grouped release ID")?;
                    result.release_ids.insert(id);
                }
            }
        }
        if result.release_ids.is_empty() {
            return Err("no reference releases");
        }
        Ok(result)
    }

    fn check_count(&mut self, value: &Value, read: usize) -> Result<Option<u64>, &'static str> {
        let Some(count) = value.get("totalCount") else {
            self.counts_reported = false;
            return Ok(None);
        };
        let count = count.as_u64().ok_or("invalid reference count")?;
        if count < read as u64 {
            return Err("reference count lower than returned rows");
        }
        self.partial |= count > read as u64;
        Ok(Some(count))
    }
}

#[test]
#[ignore = "reads Spotify discography and availability without refreshing the saved connection"]
fn live_spotify_discography_and_availability() {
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
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = &credentials
    else {
        panic!("saved native Spotify connection required");
    };
    let cancelled = AtomicBool::new(false);
    let mut failures = 0;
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
        let expected = DiscographyReference::read(raw).expect("valid reference release IDs");
        let loaded: HashSet<_> = page
            .releases
            .iter()
            .filter_map(|row| ObjectRef::from_item(PROVIDER, row))
            .filter(|object| object.provider == PROVIDER && object.kind == ObjectKind::Album)
            .map(|object| object.id)
            .collect();
        let valid_cards = !loaded.is_empty() && loaded.len() == page.releases.len();
        let missing = expected.release_ids.difference(&loaded).count();
        let claimed_complete = page
            .artist_details
            .as_ref()
            .is_some_and(|details| details.releases_extended);
        let status = if page.reference != reference || !valid_cards {
            "invalid"
        } else if expected.partial || missing > 0 {
            "partial"
        } else if expected.counts_reported && claimed_complete {
            "complete"
        } else {
            "unverified"
        };
        failures += usize::from(status != "complete");
        println!(
            "artist {label} group_totals={:?} overview_groups={:?} reference_release_ids={} loaded={} missing_reference_ids={missing} claimed_complete={claimed_complete} status={status} elapsed_ms={elapsed}",
            expected.totals,
            expected.groups,
            expected.release_ids.len(),
            loaded.len(),
        );
    }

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
