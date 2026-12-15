use super::*;
use super::{matching::rank, write::missing};

fn track(id: &str) -> TransferTrack {
    TransferTrack {
        id: Some(id.into()),
        title: "Night".into(),
        artists: vec!["Ensemble".into()],
        duration_ms: Some(181000),
        explicit: Some(false),
        ..Default::default()
    }
}

#[test]
fn matching_keeps_editions_separate_and_requires_evidence() {
    let mut source = track("1");
    let other = track("2");
    assert_eq!(
        rank(&source, &[other.clone(), track("3")], Default::default()).0,
        Status::Ambiguous
    );
    assert_eq!(
        rank(&source, std::slice::from_ref(&other), Default::default()).0,
        Status::Exact
    );
    for changed in [
        TransferTrack {
            title: "Night (Live)".into(),
            ..other.clone()
        },
        TransferTrack {
            title: "Night (Remix)".into(),
            ..other.clone()
        },
        TransferTrack {
            explicit: Some(true),
            ..other.clone()
        },
        TransferTrack {
            explicit: None,
            ..other.clone()
        },
        TransferTrack {
            duration_ms: Some(185000),
            ..other.clone()
        },
        TransferTrack {
            artists: vec!["Ensemble".into(), "Another".into()],
            ..other.clone()
        },
    ] {
        assert_eq!(
            rank(&source, &[changed], Default::default()).0,
            Status::Ambiguous
        );
    }
    let unrelated = TransferTrack {
        artists: vec!["Another".into()],
        ..other.clone()
    };
    let (status, hits) = rank(&source, &[unrelated], Default::default());
    assert_eq!(status, Status::Missing);
    assert!(hits.is_empty());
    source.isrc = Some("USABC2412345".into());
    let conflict = TransferTrack {
        isrc: Some("USABC2412346".into()),
        ..other.clone()
    };
    assert_eq!(
        rank(&source, &[conflict], Default::default()).0,
        Status::Ambiguous
    );
    let canonical = TransferTrack {
        isrc: source.isrc.clone(),
        ..other
    };
    let (status, hits) = rank(&source, &[track("3"), canonical], Default::default());
    assert_eq!(status, Status::Exact);
    assert_eq!(hits[0].id, "2");
}

#[test]
fn arc_raiders_candidates_keep_recordings_separate_in_a_large_catalog() {
    let recording = |id: &str, title: &str, duration_ms| TransferTrack {
        id: Some(id.into()),
        title: title.into(),
        album: Some("ARC Raiders (Original Game Soundtrack)".into()),
        artists: vec!["Patrik Andrén".into()],
        duration_ms: Some(duration_ms),
        explicit: Some(false),
        ..Default::default()
    };
    let theme = recording("theme", "ARC Raiders", 142_000);
    let sequel = recording("sequel", "ARC Raiders (II)", 170_000);
    let mut catalog = (0..2050)
        .map(|index| {
            recording(
                &format!("other-{index}"),
                &format!("Other piece {index}"),
                142_000,
            )
        })
        .collect::<Vec<_>>();
    catalog.extend([
        TransferTrack {
            artists: vec!["Unrelated".into()],
            ..recording("unrelated", "ARC Raiders", 142_000)
        },
        recording("invasion", "ARC Invasion", 142_000),
        recording("speranza", "Speranza", 142_000),
        recording("rust", "The Rust Belt", 142_000),
        recording("live", "ARC Raiders (Live)", 152_000),
        recording("wrong-length", "ARC Raiders", 170_000),
        sequel.clone(),
        theme.clone(),
    ]);
    let (status, hits) = rank(&theme, &catalog, Default::default());
    assert_eq!(status, Status::Exact);
    assert_eq!(
        hits.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["theme", "wrong-length", "live"]
    );
    assert_eq!(hits[0].duration_ms, 142_000);
    let (status, hits) = rank(&sequel, &catalog, Default::default());
    assert_eq!(status, Status::Exact);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].duration_ms, 170_000);
}

#[test]
fn both_directions_preserve_repeated_occurrences_on_restart() {
    for to in [0, 1] {
        let tracks = (0..10001)
            .map(|i| track(&(i % 709 + 1).to_string()))
            .collect::<Vec<_>>();
        let mut rows = Vec::new();
        for t in &tracks {
            let source = Track::from(t);
            rows.push(Row {
                collection: String::new(),
                candidates: vec![source.clone()],
                source,
                status: Status::Exact,
                selected: Some(0),
                skipped: false,
                context: String::new(),
            });
        }
        let remaining = missing(&rows, to, &tracks[..3743], false);
        assert_eq!(
            remaining,
            tracks[3743..]
                .iter()
                .map(|t| t.id.clone().unwrap())
                .collect::<Vec<_>>()
        );
        assert!(missing(&rows, to, &tracks, false).is_empty());
        assert_eq!(missing(&rows, to, &[], true).len(), 709);
        assert!(missing(&rows, to, &tracks[..709], true).is_empty());
    }
}

#[test]
fn conflicting_choice_requires_a_user() {
    let mut plan = fixture();
    assert_eq!(missing(&plan.rows, 0, &[track("3")], false), ["0"]);
    plan.rows[1].selected = Some(1);
    assert_eq!(
        super::write::insertions(&plan.rows, 0, &[track("5")], 100),
        [(0, vec!["0".to_owned()]), (2, vec!["3".to_owned()])]
    );
    assert_eq!(missing(&plan.rows, 0, &[track("3")], false), ["0", "5"]);
}

#[cfg(windows)]
fn live_clients() -> (tempfile::TempDir, [TransferProvider; 2]) {
    let (dir, store) = crate::storage::test_support::copy_profile();
    let pair = [SP, YA].map(|provider| {
        store
            .preferred_account(provider)
            .unwrap()
            .expect("connected account")
    });
    let clients = pair.map(|a| {
        let credentials = store.credentials(&a).unwrap().expect("saved credentials");
        TransferProvider::new(&Session {
            provider: a.provider,
            profile: a.profile,
            credentials,
            capabilities: a.capabilities,
        })
        .unwrap()
    });
    (dir, clients)
}

#[cfg(windows)]
#[test]
#[ignore = "reads explicitly authorized connected accounts on an isolated profile snapshot"]
fn live_read() {
    let (_dir, clients) = live_clients();
    let cancel = AtomicBool::new(false);
    let mut errors = vec![];
    for (i, client) in clients.iter().enumerate() {
        let lists = client.playlists(&cancel);
        let likes = client.likes(&cancel);
        eprintln!(
            "source {i}: playlists {:?}, likes {:?}",
            lists.as_ref().map(Vec::len),
            likes.as_ref().map(Vec::len)
        );
        if let Ok(lists) = &lists
            && let Some(p) = lists
                .iter()
                .find(|p| p.owned && p.track_count.unwrap_or_default() > 0)
        {
            let read = client.playlist(&p.id, &cancel);
            eprintln!("playlist read {:?}", read.as_ref().map(|p| p.tracks.len()));
            if let Err(e) = read {
                errors.push(e)
            }
        }
        if let Ok(likes) = &likes
            && let Some(t) = likes.iter().find(|t| t.id.is_some())
        {
            let search =
                clients[1 - i].search(&format!("{} {}", t.artists.join(" "), t.title), &cancel);
            eprintln!(
                "cross-service search {:?}",
                search.as_ref().map(|c| rank(t, c, Default::default()).0)
            );
            if let Err(e) = search {
                errors.push(e)
            }
        }
        errors.extend(lists.err());
        errors.extend(likes.err());
    }
    assert!(errors.is_empty(), "{errors:?}");
}

#[cfg(windows)]
#[test]
#[ignore = "creates and retains one private playlist on the explicitly authorized service"]
fn live_private_append() {
    let provider = match std::env::var("MEDIADEKA_PRIVATE_APPEND").as_deref() {
        Ok("spotify") => SP,
        Ok("yandex") => YA,
        _ => panic!("Select one authorized provider"),
    };
    let (_dir, store) = crate::storage::test_support::copy_profile();
    let account = store
        .preferred_account(provider)
        .unwrap()
        .expect("connected account");
    let credentials = store
        .credentials(&account)
        .unwrap()
        .expect("saved credentials");
    let api = TransferProvider::new(&Session {
        provider,
        profile: account.profile,
        credentials,
        capabilities: account.capabilities,
    })
    .unwrap();
    let cancel = AtomicBool::new(false);
    let title = "Mediadeka RC2";
    let prior = api.playlists(&cancel).expect("list before creation");
    assert!(!prior.iter().any(|entry| entry.title == title));
    let ids = if provider == SP {
        vec![
            "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            "11dFghVXANMlKmJXsNCbNl".to_owned(),
        ]
    } else {
        api.search("Mozart", &cancel)
            .expect("target search")
            .into_iter()
            .filter_map(|track| track.id)
            .take(2)
            .collect()
    };
    assert!(ids.len() == 2 && ids[0] != ids[1]);
    eprintln!("checked inventory and two target recordings");
    let id = api
        .create_playlist(title, None, &cancel)
        .expect("private creation");
    assert!(!prior.iter().any(|entry| entry.id == id));
    let before = api.playlist(&id, &cancel).expect("read new playlist");
    assert!(before.playlist.owned && before.playlist.private == Some(true));
    assert!(before.playlist.title == title && before.tracks.is_empty());
    eprintln!("new private owned playlist, 0 positions");
    api.append(&id, &ids, before.revision.as_deref(), 0, &cancel)
        .expect("append two recordings");
    let after = api.playlist(&id, &cancel).expect("read saved playlist");
    assert!(after.playlist.owned && after.playlist.private == Some(true));
    assert!(after.playlist.title == title && after.tracks.len() == ids.len());
    assert!(
        after
            .tracks
            .iter()
            .filter_map(|track| track.id.as_ref())
            .eq(&ids)
    );
    eprintln!("private playlist retained, 2/2 positions in order");
}

#[cfg(windows)]
#[test]
#[ignore = "creates and removes a private temporary playlist per explicitly authorized provider"]
fn live_temporary_playlists() {
    assert_eq!(
        std::env::var("MEDIADEKA_TRANSFER_TEMPORARY").as_deref(),
        Ok("1")
    );
    let (_dir, clients) = live_clients();
    let cancel = AtomicBool::new(false);
    assert!(clients[0].uses_native_playlists());
    let mut failures = vec![];
    for (i, api) in clients.iter().enumerate() {
        if i == 1 && std::env::var("MEDIADEKA_SPOTIFY_PLAYLIST_ONLY").as_deref() == Ok("1") {
            continue;
        }
        let run = || -> Result<()> {
            let selected = if i == 0 {
                vec![
                    "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
                    "11dFghVXANMlKmJXsNCbNl".to_owned(),
                ]
            } else {
                api.search("Mozart", &cancel)
                    .map_err(message)?
                    .into_iter()
                    .filter_map(|t| t.id)
                    .take(2)
                    .collect::<Vec<_>>()
            };
            if selected.len() != 2 {
                return Err("target search".into());
            }
            let ids = vec![
                selected[0].clone(),
                selected[1].clone(),
                selected[0].clone(),
            ];
            let title = format!("Mediadeka QA {:016x}", getrandom::u64().unwrap());
            let created = api
                .create_playlist(&title, Some("Mediadeka test"), &cancel)
                .map_err(message)?;
            eprintln!("source {i}: private playlist created");
            let verify = || -> Result<()> {
                let before = api.playlist(&created, &cancel).map_err(message)?;
                if before.playlist.private != Some(true)
                    || before.playlist.title != title
                    || !before.playlist.owned
                    || !before.tracks.is_empty()
                {
                    return Err("unexpected playlist".into());
                }
                api.set_playlist_title(&created, "Mediadeka QA · transfer", &cancel)
                    .map_err(message)?;
                if i == 1 {
                    api.set_playlist_description(&created, "Mediadeka test", &cancel)
                        .map_err(message)?
                }
                let current = api.playlist(&created, &cancel).map_err(message)?;
                api.append(
                    &created,
                    &[ids[0].clone(), ids[2].clone()],
                    current.revision.as_deref(),
                    0,
                    &cancel,
                )
                .map_err(message)?;
                eprintln!("source {i}: first append acknowledged");
                let intermediate = api.playlist(&created, &cancel).map_err(message)?;
                api.append(
                    &created,
                    &ids[1..2],
                    intermediate.revision.as_deref(),
                    1,
                    &cancel,
                )
                .map_err(message)?;
                let saved = api.playlist(&created, &cancel).map_err(message)?;
                if saved.playlist.title != "Mediadeka QA · transfer"
                    || saved.playlist.description.as_deref() != Some("Mediadeka test")
                    || saved.tracks.iter().filter_map(|t| t.id.as_ref()).ne(&ids)
                {
                    return Err(format!(
                        "metadata or order mismatch, {} tracks",
                        saved.tracks.len()
                    ));
                }
                Ok(())
            };
            let result = verify();
            api.remove_temporary_playlist(&created, &cancel)
                .map_err(|e| format!("cleanup {title}: {e}"))?;
            eprintln!("source {i}: cleanup confirmed");
            result
        };
        if let Err(e) = run() {
            failures.push((i, e))
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[cfg(all(windows, feature = "capture"))]
mod loopback;

#[cfg(windows)]
mod acceptance;
