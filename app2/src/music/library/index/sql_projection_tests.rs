use crate::{
    music::library::playlist_entry,
    providers::collections::SavedItem,
    storage::{LocalPlaylistSummary, Store, library_projection::ProjectionSummary},
};

use super::*;

#[derive(Clone, Copy)]
struct Query<'a> {
    scopes: &'a [Scope],
    text: &'a str,
    downloaded: bool,
    sort: LibrarySort,
}

impl LibraryProjection {
    fn rank_query(&mut self, query: &Query<'_>) -> rusqlite::Result<ProjectionSummary> {
        self.rank(
            query.scopes.iter().map(scope_fields),
            normalized(query.text).split_whitespace(),
            query.downloaded,
            query.sort.projection_key(),
        )
    }

    fn rank_of(&self, key: &EntryKey) -> rusqlite::Result<Option<usize>> {
        let (provider, profile, id) = key_fields(key);
        self.anchor_rank(provider, profile, &id)
    }
}

const LOCAL_COUNT: usize = 10_013;
const PAGE_SIZE: usize = 127;

fn local_playlists() -> Arc<[Entry]> {
    (0..LOCAL_COUNT)
        .map(|id| {
            playlist_entry(&LocalPlaylistSummary {
                id: id as i64,
                name: format!("Ёлка {:02}", id % 97),
                track_count: id % 23,
                added: (id % 3 != 0).then(|| format!("2026-03-{:02}", id % 28 + 1)),
                has_files: id % 5 == 0,
            })
        })
        .collect()
}

fn provider_playlists(provider: ProviderId, profile: &str, ids: Range<usize>) -> Arc<[Entry]> {
    let items = ids
        .map(|id| {
            let id_text = match provider {
                ProviderId::Spotify => format!("spotify:playlist:Playlist{id:014}"),
                ProviderId::YandexMusic => format!("playlist:74711:{id}"),
                ProviderId::Jellyfin => format!("playlist:{id:032x}"),
                _ => unreachable!(),
            };
            HomeItem {
                id: id_text,
                title: match (provider, profile) {
                    (ProviderId::Spotify, "cached-alternate") => format!("Альтернативный {id:02}"),
                    (ProviderId::YandexMusic, _) => format!("Живой {id:02}"),
                    _ => format!("Основной {id:02}"),
                },
                subtitle: provider.display_name().into(),
                artwork: None,
                url: None,
            }
        })
        .collect();
    source_entries(provider, profile, Collection::Playlists(items)).into()
}

fn assert_equal_queries(index: &LibraryIndex, queries: &[Query<'_>]) {
    let mut sql = index.library_projection(None).unwrap();
    for query in queries {
        let expected = index.project(query.scopes, None, query.text, query.downloaded, query.sort);
        let summary = ProjectionSummary {
            total: expected.visible.len(),
            unfiltered: expected.unfiltered,
            counts: expected
                .scope_counts
                .iter()
                .map(|(scope, &count)| {
                    let (provider, profile) = scope_fields(scope);
                    ((provider.to_owned(), profile.to_owned()), count)
                })
                .collect(),
            visible_providers: expected.visible_providers,
            downloaded: expected.downloaded,
            first_added: expected.first_added,
        };
        assert_eq!(sql.rank_query(query).unwrap(), summary);
        for (page, groups) in expected.visible.chunks(PAGE_SIZE).enumerate() {
            let start = page * PAGE_SIZE;
            let rows = sql.page(start..start + PAGE_SIZE).unwrap();
            assert_eq!(rows.len(), groups.len());
            for ((rank, row_id, ordinal), (offset, &group)) in
                rows.into_iter().zip(groups.iter().enumerate())
            {
                assert_eq!((rank, row_id), (start + offset, group));
                let row = &index.rows[group];
                let entry = row.entries().nth(ordinal).unwrap();
                assert_eq!(entry.key, row.entry(query.scopes).key);
                if offset == 0 {
                    for member in row.entries() {
                        assert_eq!(sql.rank_of(&member.key).unwrap(), Some(rank));
                    }
                }
            }
        }
        let end = expected.visible.len();
        assert!(sql.page(end..end + PAGE_SIZE).unwrap().is_empty());
    }
}

#[test]
fn playlist_sql_pages_match_the_combined_projection_across_generations() {
    let local = local_playlists();
    let spotify = provider_playlists(ProviderId::Spotify, "main", 1..161);
    let alternate = provider_playlists(ProviderId::Spotify, "cached-alternate", 1..41);
    let departed = provider_playlists(ProviderId::Spotify, "departed", 201..202);
    let yandex = provider_playlists(ProviderId::YandexMusic, "current", 1..81);
    let jellyfin_first = provider_playlists(ProviderId::Jellyfin, "server-one", 1..3);
    let jellyfin_second = provider_playlists(ProviderId::Jellyfin, "server-two", 1..3);
    let matches = MatchLinks {
        native: vec![
            (spotify[0].object().unwrap(), yandex[0].object().unwrap()),
            (spotify[1].object().unwrap(), yandex[1].object().unwrap()),
            (
                spotify[2].object().unwrap(),
                jellyfin_first[0].object().unwrap(),
            ),
        ],
        choices: Vec::new(),
    };
    let alternate_scope = &alternate[0].key.0;
    let jellyfin_scope = &jellyfin_second[0].key.0;
    let missing_scope = Scope::Provider {
        provider: ProviderId::Spotify,
        profile: "missing".into(),
    };
    let all = Query {
        scopes: &[],
        text: "",
        downloaded: false,
        sort: LibrarySort::Recent,
    };
    let queries = [
        Query {
            sort: LibrarySort::Title,
            ..all
        },
        Query {
            sort: LibrarySort::Artist,
            ..all
        },
        Query {
            scopes: &[Scope::Local],
            text: "елка ЕЛКА",
            downloaded: true,
            ..all
        },
        Query {
            scopes: std::slice::from_ref(alternate_scope),
            text: "основной живой",
            ..all
        },
        Query {
            scopes: std::slice::from_ref(jellyfin_scope),
            ..all
        },
        Query {
            scopes: std::slice::from_ref(&missing_scope),
            ..all
        },
        Query {
            text: "missing",
            ..all
        },
        all,
    ];
    assert_equal_queries(&LibraryIndex::build([local.clone()], &matches), &queries);

    let cached = LibraryIndex::build(
        [local.clone(), alternate.clone(), departed.clone()],
        &matches,
    );
    assert_equal_queries(&cached, &queries);
    let current = LibraryIndex::build(
        [
            local,
            spotify.clone(),
            alternate.clone(),
            yandex,
            jellyfin_first,
            jellyfin_second.clone(),
        ],
        &matches,
    );
    assert_equal_queries(&current, &queries);

    let mut before = cached.library_projection(None).unwrap();
    let mut after = current.library_projection(None).unwrap();
    before.rank_query(&queries[0]).unwrap();
    after.rank_query(&queries[0]).unwrap();
    let saved = &alternate[0].key;
    assert_ne!(
        before.rank_of(saved).unwrap(),
        after.rank_of(saved).unwrap()
    );
    let rank = after.rank_of(saved).unwrap().unwrap();
    assert_eq!(after.rank_of(&spotify[0].key).unwrap(), Some(rank));
    assert_eq!(after.page(rank..rank + 1).unwrap()[0].0, rank);
    assert!(before.rank_of(&departed[0].key).unwrap().is_some());
    assert_eq!(after.rank_of(&departed[0].key).unwrap(), None);
}

#[test]
fn playlist_window_and_anchor_use_indexed_seeks() {
    let index = LibraryIndex::build([local_playlists()], &MatchLinks::default());
    let mut projection = index.library_projection(None).unwrap();
    let query = Query {
        scopes: &[],
        text: "",
        downloaded: false,
        sort: LibrarySort::Recent,
    };
    projection.rank_query(&query).unwrap();
    let (page_plan, anchor_plan) = projection.seek_plans().unwrap();
    assert!(
        page_plan
            .iter()
            .any(|plan| plan.contains("SEARCH ranked_row USING INTEGER PRIMARY KEY")),
        "{page_plan:?}"
    );
    assert!(
        !page_plan.iter().any(|plan| plan.contains("TEMP B-TREE")),
        "{page_plan:?}"
    );
    assert!(
        anchor_plan
            .iter()
            .any(|plan| plan.contains("SEARCH member USING INDEX library_member_key")),
        "{anchor_plan:?}"
    );
    assert!(
        anchor_plan
            .iter()
            .any(|plan| plan.contains("SEARCH ranked USING COVERING INDEX")),
        "{anchor_plan:?}"
    );
}

#[test]
fn artist_sql_pages_match_local_groups_and_linked_provider_members() {
    let local: Arc<[_]> = (0..LOCAL_COUNT)
        .map(|id| {
            let item = HomeItem {
                id: String::new(),
                title: format!("Ёлка {:04}", id % 401),
                subtitle: String::new(),
                artwork: None,
                url: None,
            };
            let group = LibraryGroup::Artist(format!("{} {id}", item.title));
            Entry::item(
                EntryKey(Scope::Local, EntryId::LocalGroup(group.clone())),
                &item,
                None,
                id % 5 == 0,
                EntryAction::LocalGroup(group),
            )
        })
        .collect();
    let make_artist = |provider: ProviderId, profile: &str, id: &str, title: &str| {
        Arc::<[Entry]>::from(source_entries(
            provider,
            profile,
            Collection::Artists(vec![SavedItem {
                item: HomeItem {
                    id: id.into(),
                    title: title.into(),
                    subtitle: provider.display_name().into(),
                    artwork: None,
                    url: None,
                },
                added: Some("2026-03-02".into()),
                year: None,
            }]),
        ))
    };
    let spotify = make_artist(
        ProviderId::Spotify,
        "active",
        "spotify:artist:Artist0000000000000001",
        "Полночь",
    );
    let yandex = make_artist(ProviderId::YandexMusic, "active", "artist:42", "Рассвет");
    let matches = MatchLinks {
        native: vec![(spotify[0].object().unwrap(), yandex[0].object().unwrap())],
        ..Default::default()
    };
    let spotify_scope = spotify[0].key.0.clone();
    let yandex_scope = yandex[0].key.0.clone();
    let index = LibraryIndex::build([local, spotify, yandex], &matches);
    let remote_scopes = [spotify_scope.clone(), yandex_scope.clone()];
    let all = Query {
        scopes: &[],
        text: "",
        downloaded: false,
        sort: LibrarySort::Recent,
    };
    assert_equal_queries(
        &index,
        &[
            all,
            Query {
                scopes: &[Scope::Local],
                text: "елка 001",
                downloaded: true,
                ..all
            },
            Query {
                scopes: std::slice::from_ref(&spotify_scope),
                text: "полночь рассвет",
                ..all
            },
            Query {
                scopes: std::slice::from_ref(&yandex_scope),
                sort: LibrarySort::Artist,
                ..all
            },
            Query {
                scopes: &remote_scopes,
                sort: LibrarySort::Artist,
                ..all
            },
            Query {
                scopes: &[Scope::Local, yandex_scope.clone()],
                ..all
            },
            all,
        ],
    );
}

#[test]
fn album_group_keys_keep_the_title_and_artist_boundary() {
    let entries: Arc<[_]> = [("C", "AB"), ("BC", "A")]
        .into_iter()
        .map(|(title, artist)| {
            let group = LibraryGroup::Album {
                title: title.into(),
                artist: artist.into(),
            };
            Entry::item(
                EntryKey(Scope::Local, EntryId::LocalGroup(group.clone())),
                &HomeItem {
                    id: String::new(),
                    title: title.into(),
                    subtitle: artist.into(),
                    artwork: None,
                    url: None,
                },
                None,
                true,
                EntryAction::LocalGroup(group),
            )
        })
        .collect();
    let index = LibraryIndex::build([entries.clone()], &MatchLinks::default());
    let generation =
        LibraryGeneration::new(index, &[], None, "", true, LibrarySort::Title).unwrap();
    assert_eq!(generation.anchor_rank(&entries[0].key).unwrap(), Some(1));
    assert_eq!(generation.anchor_rank(&entries[1].key).unwrap(), Some(0));
    assert_eq!(
        generation.window(0..1).unwrap()[0].entry(&[]).action,
        entries[1].action
    );
}

#[test]
fn track_group_window_and_playable_order_match_the_local_projection() {
    let rows: Arc<[_]> = (0..LOCAL_COUNT)
        .map(|id| {
            let mut entry = Entry::track(
                Scope::Local,
                PlaylistKey::Local(id as i64),
                PlaylistTrack {
                    id: format!("track-{id}"),
                    title: format!("Вечер {:05}", LOCAL_COUNT - id),
                    artist: if id % 3 == 0 {
                        "Other".into()
                    } else {
                        "Artist".into()
                    },
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album_ref: None,
                    album: Some("Album".into()),
                    artwork: None,
                    added: None,
                    duration: None,
                    media: None,
                },
                true,
            );
            entry.downloaded = id % 2 == 0;
            entry
        })
        .collect();
    let index = LibraryIndex::build([rows], &MatchLinks::default());
    let scope = Scope::Local;
    let group = LibraryGroup::Album {
        title: "Album".into(),
        artist: "Artist".into(),
    };
    let expected = index.project(
        std::slice::from_ref(&scope),
        Some(&group),
        "вечер",
        false,
        LibrarySort::Title,
    );
    let expected_tracks: Vec<_> = expected
        .visible
        .iter()
        .filter_map(|&row| {
            let entry = index.rows[row].entry(std::slice::from_ref(&scope));
            match &entry.action {
                EntryAction::Track(key, track) if entry.downloaded => {
                    Some((key.clone(), track.id.clone()))
                }
                _ => None,
            }
        })
        .collect();
    let key = index.rows[expected.visible[300]]
        .entry(std::slice::from_ref(&scope))
        .key
        .clone();
    let generation = LibraryGeneration::new(
        index,
        std::slice::from_ref(&scope),
        Some(&group),
        "вечер",
        false,
        LibrarySort::Title,
    )
    .unwrap();
    assert_eq!(generation.total, expected.visible.len());
    assert_eq!(generation.results.downloaded, expected.downloaded);
    assert_eq!(generation.anchor_rank(&key).unwrap(), Some(300));
    assert_eq!(
        generation.window(300..301).unwrap()[0]
            .entry(std::slice::from_ref(&scope))
            .key,
        key
    );
    let queue = generation
        .local_group_tracks(&AtomicBool::new(false))
        .unwrap();
    assert_eq!(
        queue
            .into_iter()
            .map(|(key, track)| (key, track.id))
            .collect::<Vec<_>>(),
        expected_tracks
    );
    assert!(
        generation
            .local_group_tracks(&AtomicBool::new(true))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn ordinary_downloaded_tracks_recheck_removed_original_without_redirecting_playback() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let removed = directory.path().join("removed.flac");
    let surviving = directory.path().join("surviving.flac");
    let detached = directory.path().join("detached.flac");
    let audio = include_bytes!("../../../../tests/torrent_acquisition_chain/one.flac");
    for path in [&removed, &surviving] {
        std::fs::write(path, audio).unwrap();
    }
    store
        .create_local_playlist("Local originals", &[removed.clone(), surviving])
        .unwrap();

    let generation = || {
        let local =
            super::super::local::read(&store, crate::providers::collections::CollectionKind::Liked)
                .unwrap();
        let index = LibraryIndex::build([Arc::from(local)], &MatchLinks::default());
        LibraryGeneration::new(index, &[], None, "", true, LibrarySort::Title).unwrap()
    };
    let stale = generation();
    assert_eq!(stale.total, 2);
    let key = stale
        .window(0..2)
        .unwrap()
        .into_iter()
        .find_map(|row| match &row.entry(&[]).action {
            EntryAction::Track(_, track)
                if matches!(
                    &track.media,
                    Some(Media::File(path)) if path.file_name() == removed.file_name()
                ) =>
            {
                Some(row.entry(&[]).key.clone())
            }
            _ => None,
        })
        .unwrap();
    let selected = stale.anchor_rank(&key).unwrap().unwrap();
    let cancelled = AtomicBool::new(false);
    assert!(
        stale
            .track_queue(Some(selected), &cancelled)
            .unwrap()
            .is_some()
    );

    std::fs::rename(&removed, &detached).unwrap();
    assert!(
        stale
            .track_queue(Some(selected), &cancelled)
            .unwrap()
            .is_none()
    );
    let (entries, current) = stale.track_queue(None, &cancelled).unwrap().unwrap();
    assert_eq!((entries.len(), current), (1, 0));
    let refreshed = generation();
    assert_eq!(refreshed.total, 1);
    assert_eq!(refreshed.anchor_rank(&key).unwrap(), None);
    assert_eq!(store.local_library_tracks().unwrap().len(), 2);

    std::fs::rename(detached, removed).unwrap();
    let restored = generation();
    assert_eq!(restored.total, 2);
    assert!(restored.anchor_rank(&key).unwrap().is_some());
}
