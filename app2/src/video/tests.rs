use std::io::Write;

use sha2::{Digest, Sha256};

use super::*;
use crate::model::ProviderId;

fn movie_id(value: &str) -> TitleId {
    TitleId::for_title(TitleKind::Movie, &[value])
}

fn series_id(value: &str) -> TitleId {
    TitleId::for_title(TitleKind::Series, &[value])
}

fn movie(name: &str, year: Option<u16>) -> Movie {
    let mut movie = Movie::new(movie_id(name), name).unwrap();
    movie.year = year;
    movie
}

fn external(scheme: ExternalScheme, value: &str) -> Vec<ExternalId> {
    vec![ExternalId::new(scheme, value).unwrap()]
}

fn state(
    title: &TitleId,
    episode: Option<EpisodeId>,
    position_ms: u64,
    duration_ms: u64,
    updated_at_ms: u64,
) -> PlaybackState {
    PlaybackState {
        profile: None,
        video: VideoId::stable(&[title.as_str(), &position_ms.to_string()]),
        title: title.clone(),
        episode,
        position_ms,
        duration_ms,
        completed: false,
        audio_track: None,
        subtitle_track: None,
        updated_at_ms,
    }
}

fn series_with_episodes() -> (Series, Vec<EpisodeId>) {
    let mut series = Series::new(series_id("Night Route"), "Night Route").unwrap();
    let mut episodes = Vec::new();
    for (season, number) in [(0, 1), (1, 1), (1, 2), (2, 1)] {
        let season_id = SeasonId::for_season(&series.id, season);
        let episode = Episode {
            id: EpisodeId::for_episode(&series.id, season, number),
            series_id: series.id.clone(),
            season_id: season_id.clone(),
            season_number: season,
            number,
            name: format!("S{season}E{number}"),
            overview: None,
            runtime_ms: Some(2_400_000),
            air_date: None,
            still: None,
        };
        episodes.push(episode.id.clone());
        if let Some(existing) = series.seasons.iter_mut().find(|item| item.id == season_id) {
            existing.episodes.push(episode);
        } else {
            series.seasons.push(Season {
                id: season_id,
                series_id: series.id.clone(),
                number: season,
                name: None,
                overview: None,
                poster: None,
                episodes: vec![episode],
            });
        }
    }
    series.validate().unwrap();
    (series, episodes)
}

#[test]
fn jellyfin_locator_keeps_saved_format_and_requires_current_profile() {
    let profile = "viewer";
    let source = SourceId::for_jellyfin(profile);
    let item = "A1234567-B123-C123-D123-E123456789AB";
    let saved =
        "jellyfin-item:f5b4e40801d2b5f076fe43a34fc23d80:A1234567-B123-C123-D123-E123456789AB";

    assert_eq!(jellyfin_locator(&source, item), saved);
    assert_eq!(jellyfin_locator_item(profile, saved), Some(item));
    assert_eq!(jellyfin_locator_item("other-viewer", saved), None);
    assert_eq!(
        jellyfin_locator_item(profile, &jellyfin_locator(&source, "a/b")),
        None
    );
}

#[test]
fn resume_keys_stay_byte_compatible_with_the_existing_player() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("movie.mkv");
    {
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"video-bytes").unwrap();
    }
    let canonical = path.canonicalize().unwrap();
    let metadata = canonical.metadata().unwrap();
    let modified = metadata
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let key = file_resume_key(&canonical, metadata.len(), modified);
    let mut expected = Sha256::new();
    expected.update(metadata.len().to_le_bytes());
    expected.update(modified.to_le_bytes());
    expected.update(canonical.as_os_str().as_encoded_bytes());
    let expected = expected.finalize();
    assert_eq!(key.as_bytes().as_slice(), expected.as_slice());
    assert_eq!(ResumeKey::parse_hex(&key.to_hex()).unwrap(), key);
    assert_eq!(key.to_hex().len(), 64);
}

#[test]
fn ids_and_resume_keys_keep_a_strict_string_form_in_serde() {
    let title = movie_id("movie");
    let encoded = serde_json::to_string(&title).unwrap();
    assert_eq!(encoded, format!("\"{}\"", title.as_str()));
    assert_eq!(serde_json::from_str::<TitleId>(&encoded).unwrap(), title);
    assert!(serde_json::from_str::<TitleId>("\"not-an-id\"").is_err());

    let key = file_resume_key(std::path::Path::new("/tmp/a.mkv"), 1, 2);
    let encoded = serde_json::to_string(&key).unwrap();
    assert_eq!(serde_json::from_str::<ResumeKey>(&encoded).unwrap(), key);
    assert!(serde_json::from_str::<ResumeKey>("\"abc\"").is_err());
}

#[test]
fn resume_keys_change_with_file_identity_and_reject_bad_hex() {
    let first = file_resume_key(std::path::Path::new("/tmp/a.mkv"), 10, 20);
    let second = file_resume_key(std::path::Path::new("/tmp/a.mkv"), 11, 20);
    let third = file_resume_key(std::path::Path::new("/tmp/b.mkv"), 10, 20);
    assert_ne!(first, second);
    assert_ne!(first, third);
    assert!(ResumeKey::parse_hex("abc").is_err());
    assert!(ResumeKey::parse_hex(&"z".repeat(64)).is_err());
}

#[test]
fn shared_external_ids_are_decisive_and_conflicts_block_a_merge() {
    let mut left = movie("Night Route", Some(2025));
    let mut right = movie("Night Route", Some(2025));
    left.external_ids = external(ExternalScheme::Tmdb, "12345");
    right.external_ids = external(ExternalScheme::Tmdb, "12345");
    let left_title = Title::Movie(left.clone());
    let right_title = Title::Movie(right.clone());
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&left_title),
            &TitleKey::from_title(&right_title)
        ),
        TitleMatch::SameWork(MatchEvidence::SharedExternalId(ExternalScheme::Tmdb))
    );

    right.external_ids = external(ExternalScheme::Tmdb, "99999");
    let right_title = Title::Movie(right);
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&left_title),
            &TitleKey::from_title(&right_title)
        ),
        TitleMatch::Different(ConflictReason::ConflictingExternalId(ExternalScheme::Tmdb))
    );
}

#[test]
fn title_and_year_merge_but_a_remake_never_does() {
    let first_title = Title::Movie(movie("Night Route", Some(2025)));
    let same_title = Title::Movie(movie("night route", Some(2025)));
    let remake_title = Title::Movie(movie("Night Route", Some(1998)));
    let unknown_title = Title::Movie(movie("Night Route", None));
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&first_title),
            &TitleKey::from_title(&same_title)
        ),
        TitleMatch::SameWork(MatchEvidence::MatchingTitleAndYear)
    );
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&first_title),
            &TitleKey::from_title(&remake_title)
        ),
        TitleMatch::Different(ConflictReason::DifferentYear {
            left: 2025,
            right: 1998
        })
    );
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&first_title),
            &TitleKey::from_title(&unknown_title)
        ),
        TitleMatch::Possible(60)
    );
}

#[test]
fn a_movie_never_merges_with_a_series_and_name_only_evidence_stays_possible() {
    let movie_title = Title::Movie(movie("Night Route", Some(2025)));
    let series_title = Title::Series(Series::new(series_id("Night Route"), "Night Route").unwrap());
    assert_eq!(
        compare_titles(
            &TitleKey::from_title(&movie_title),
            &TitleKey::from_title(&series_title)
        ),
        TitleMatch::Different(ConflictReason::DifferentKind)
    );
    let key = TitleKey::from_title(&movie_title);
    let other = TitleKey {
        kind: TitleKind::Movie,
        name: "Night Route",
        year: None,
        external_ids: &[],
    };
    assert_eq!(compare_titles(&key, &other), TitleMatch::Possible(60));
}

#[test]
fn duplicate_resolution_groups_only_pairwise_confirmed_titles() {
    let first_title = Title::Movie(movie("Night Route", Some(2025)));
    let second_title = Title::Movie(movie("Night Route", Some(2025)));
    let unrelated_title = Title::Movie(movie("Other Film", Some(2025)));
    let keys = vec![
        TitleKey::from_title(&first_title),
        TitleKey::from_title(&second_title),
        TitleKey::from_title(&unrelated_title),
    ];
    let resolution = resolve_duplicates(&keys);
    assert_eq!(resolution.groups, vec![vec![0, 1]]);
    assert!(resolution.conflicts.contains(&(0, 2)));
}

#[test]
fn episode_identity_uses_series_numbers_and_never_merges_different_episodes() {
    let mut series = Series::new(series_id("Night Route"), "Night Route").unwrap();
    series.year = Some(2025);
    let mut other = Series::new(series_id("Other Show"), "Other Show").unwrap();
    other.year = Some(2025);
    let series_title = Title::Series(series);
    let other_title = Title::Series(other);
    let left = EpisodeKey {
        series: TitleKey::from_title(&series_title),
        season_number: 1,
        episode_number: 4,
        name: "Chapter Four",
    };
    let same = EpisodeKey {
        series: TitleKey::from_title(&series_title),
        season_number: 1,
        episode_number: 4,
        name: "Глава четвёртая",
    };
    let different = EpisodeKey {
        series: TitleKey::from_title(&series_title),
        season_number: 1,
        episode_number: 5,
        name: "Chapter Five",
    };
    let foreign = EpisodeKey {
        series: TitleKey::from_title(&other_title),
        season_number: 1,
        episode_number: 4,
        name: "Chapter Four",
    };
    assert_eq!(compare_episodes(&left, &same), EpisodeMatch::Same);
    assert_eq!(compare_episodes(&left, &different), EpisodeMatch::Different);
    assert_eq!(compare_episodes(&left, &foreign), EpisodeMatch::Different);
}

#[test]
fn progress_uses_the_resume_floor_and_the_finished_tail() {
    let policy = ProgressPolicy::default();
    assert!(ProgressPolicy::new(15_000, 90_000, 0.0).is_err());
    assert!(ProgressPolicy::new(15_000, 90_000, 1.5).is_err());
    assert!(ProgressPolicy::new(15_000, 90_000, 0.95).is_ok());
    let title = movie_id("Night Route");
    assert_eq!(
        progress(&state(&title, None, 5_000, 600_000, 1), &policy),
        Progress::NotStarted
    );
    assert_eq!(
        progress(&state(&title, None, 120_000, 600_000, 1), &policy),
        Progress::InProgress
    );
    assert_eq!(
        progress(&state(&title, None, 580_000, 600_000, 1), &policy),
        Progress::Finished
    );
    let mut completed = state(&title, None, 1_000, 600_000, 1);
    completed.completed = true;
    assert_eq!(progress(&completed, &policy), Progress::Finished);
    assert_eq!(
        progress(&state(&title, None, 1_000, 0, 1), &policy),
        Progress::InProgress
    );
    assert_eq!(
        progress(&state(&title, None, 5_000, 60_000, 1), &policy),
        Progress::NotStarted
    );
    assert_eq!(
        progress(&state(&title, None, 54_000, 60_000, 1), &policy),
        Progress::Finished
    );
    assert_eq!(
        progress(&state(&title, None, 4_000, 10_000, 1), &policy),
        Progress::NotStarted
    );
    assert_eq!(
        progress(&state(&title, None, 6_000, 10_000, 1), &policy),
        Progress::InProgress
    );
    let mut tracks = state(&title, None, 120_000, 600_000, 1);
    tracks.audio_track = Some("2".into());
    tracks.subtitle_track = Some("1".into());
    assert_eq!(tracks.validate(), Ok(()));
    tracks.audio_track = Some("".into());
    assert!(tracks.validate().is_err());
}

#[test]
fn a_newer_finished_state_suppresses_older_progress_for_the_same_episode() {
    let policy = ProgressPolicy::default();
    let series = series_id("Night Route");
    let episode = EpisodeId::stable(&["episode-4"]);
    let older = state(&series, Some(episode.clone()), 120_000, 600_000, 10);
    let mut newer = state(&series, Some(episode), 590_000, 600_000, 20);
    newer.completed = true;
    assert!(continue_watching(&[older, newer], &policy).is_empty());
}

#[test]
fn continue_watching_keeps_one_entry_per_episode_and_prefers_the_latest_source() {
    let policy = ProgressPolicy::default();
    let series = series_id("Night Route");
    let episode = EpisodeId::stable(&["episode-4"]);
    let mut older = state(&series, Some(episode.clone()), 120_000, 600_000, 10);
    let mut newer = state(&series, Some(episode.clone()), 240_000, 600_000, 20);
    older.video = VideoId::stable(&["local"]);
    newer.video = VideoId::stable(&["jellyfin"]);
    let finished = PlaybackState {
        profile: None,
        video: VideoId::stable(&["finished"]),
        title: movie_id("Other Film"),
        episode: None,
        position_ms: 590_000,
        duration_ms: 600_000,
        completed: false,
        audio_track: None,
        subtitle_track: None,
        updated_at_ms: 30,
    };
    let unseen = state(
        &series,
        Some(EpisodeId::stable(&["episode-5"])),
        4_000,
        600_000,
        30,
    );
    let entries = continue_watching(&[older, newer, finished, unseen], &policy);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].position_ms, 240_000);
    assert_eq!(entries[0].video, VideoId::stable(&["jellyfin"]));
    assert_eq!(entries[0].remaining_ms(), Some(360_000));
}

#[test]
fn continue_watching_sorts_by_recency_and_is_deterministic() {
    let policy = ProgressPolicy::default();
    let first = state(&movie_id("A"), None, 120_000, 600_000, 10);
    let second = state(&movie_id("B"), None, 120_000, 600_000, 20);
    let entries = continue_watching(&[first, second], &policy);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.updated_at_ms)
            .collect::<Vec<_>>(),
        [20, 10]
    );
}

#[test]
fn next_episode_crosses_seasons_after_specials_and_stops_at_the_end() {
    let (series, episodes) = series_with_episodes();
    assert_eq!(
        next_episode(&series, &episodes[0]).map(|episode| &episode.id),
        Some(&episodes[1])
    );
    assert_eq!(
        next_episode(&series, &episodes[2]).map(|episode| &episode.id),
        Some(&episodes[3])
    );
    assert_eq!(next_episode(&series, &episodes[3]), None);
    assert_eq!(
        next_episode(&series, &EpisodeId::stable(&["missing"])),
        None
    );
}

#[test]
fn watch_history_keeps_newest_events_replaces_ids_and_respects_the_limit() {
    let title = movie_id("Night Route");
    let event = |event_id: u64, started_at_ms: u64, completed: bool| WatchEvent {
        profile: None,
        id: event_id,
        video: VideoId::stable(&["video"]),
        title: title.clone(),
        episode: None,
        started_at_ms,
        ended_at_ms: started_at_ms + 60_000,
        position_ms: if completed { 600_000 } else { 300_000 },
        duration_ms: 600_000,
        completed,
    };
    let mut history = WatchHistory::new(2).unwrap();
    history.record(event(1, 10, false)).unwrap();
    history.record(event(2, 20, true)).unwrap();
    history.record(event(3, 30, false)).unwrap();
    assert_eq!(
        history
            .events()
            .iter()
            .map(|event| event.id)
            .collect::<Vec<_>>(),
        [3, 2]
    );
    history.record(event(3, 40, true)).unwrap();
    assert_eq!(history.events()[0].started_at_ms, 40);
    assert_eq!(history.events().len(), 2);
    assert_eq!(
        history.last_completed(None, &title).map(|event| event.id),
        Some(3)
    );
    assert_eq!(history.watched_ms(None, &title), 600_000 + 600_000);
    assert!(WatchHistory::new(0).is_err());
}

#[test]
fn collections_keep_a_stable_order_and_ignore_duplicate_titles() {
    let mut collection =
        Collection::new(CollectionId::stable(&["favourites"]), "Favourites").unwrap();
    let first = movie_id("A");
    let second = movie_id("B");
    collection.insert(first.clone(), 10).unwrap();
    collection.insert(second.clone(), 20).unwrap();
    collection.insert(first.clone(), 30).unwrap();
    assert_eq!(collection.items.len(), 2);
    assert_eq!(collection.items[0].order, 0);
    assert_eq!(collection.items[1].order, 1);
    assert!(collection.remove(&first));
    assert_eq!(collection.items.len(), 1);
    collection.insert(first, 40).unwrap();
    assert_eq!(collection.items[1].order, 2);
}

#[test]
fn sources_are_idempotent_and_keep_profiles_apart() {
    let profile = ProfileScope::new(ProviderId::Jellyfin, "user-1").unwrap();
    let first = Source::jellyfin(
        SourceId::stable(&["jellyfin"]),
        profile.clone(),
        "https://media.example.test/jellyfin",
        "Home server",
    )
    .unwrap();
    let second = Source::jellyfin(
        SourceId::stable(&["jellyfin-2"]),
        profile,
        "https://media.example.test/jellyfin/",
        "Home server copy",
    )
    .unwrap();
    assert_eq!(first.dedup_key(), second.dedup_key());
    assert_eq!(first.stable_id(), second.stable_id());
    assert!(ProfileScope::new(ProviderId::Jellyfin, "").is_err());
    let other_profile = ProfileScope::new(ProviderId::Jellyfin, "user-2").unwrap();
    let third = Source::jellyfin(
        SourceId::stable(&["jellyfin-3"]),
        other_profile,
        "https://media.example.test/jellyfin",
        "Other server",
    )
    .unwrap();
    assert_ne!(first.dedup_key(), third.dedup_key());
}

#[test]
fn source_and_video_validation_rejects_unsafe_or_inconsistent_values() {
    assert!(Source::local_folder(SourceId::stable(&["a"]), "relative/path", "Relative").is_err());
    assert!(
        Source::torrserver(
            SourceId::stable(&["b"]),
            "https://user:secret@media.example.test/stream?link=1",
            "TorrServer"
        )
        .is_err()
    );
    assert!(Source::direct_url(SourceId::stable(&["c"]), "file:///etc/passwd").is_err());
    assert!(
        Source::torrserver(
            SourceId::stable(&["d"]),
            "https://torr.example.test",
            "TorrServer"
        )
        .is_ok()
    );
    assert!(Source::direct_url(SourceId::stable(&["e"]), "https://example.test/video.mp4").is_ok());

    let video = Video {
        id: VideoId::stable(&["video"]),
        source_id: SourceId::stable(&["source"]),
        title_id: None,
        season_id: Some(SeasonId::stable(&["season"])),
        episode_id: Some(EpisodeId::stable(&["episode"])),
        locator: "/media/movie.mkv".into(),
        resume_key: file_resume_key(std::path::Path::new("/media/movie.mkv"), 1, 2),
        size_bytes: None,
        modified_at_ms: None,
        duration_ms: Some(1_000),
        width: Some(1920),
        height: Some(1080),
        video_codec: Some("hevc".into()),
        audio_codec: Some("aac".into()),
        container: Some("mkv".into()),
        probe: ProbeState::Pending,
        availability: VideoAvailability::Available,
    };
    assert_eq!(video.validate(), Err(VideoModelError::InvalidEpisode));
}

#[test]
fn titles_reject_invalid_external_ids_years_and_artwork() {
    assert!(ExternalId::new(ExternalScheme::Imdb, "12345").is_err());
    assert!(ExternalId::new(ExternalScheme::Imdb, "tt1234567").is_ok());
    assert!(ExternalId::new(ExternalScheme::Tmdb, "abc").is_err());
    let mut movie = movie("Night Route", Some(2025));
    movie.year = Some(1600);
    assert_eq!(movie.validate(), Err(VideoModelError::InvalidYear));
    movie.year = Some(2025);
    assert!(Artwork::new("   ").is_err());
    movie.poster = Some(Artwork {
        uri: "   ".into(),
        width: None,
        height: None,
    });
    assert_eq!(movie.validate(), Err(VideoModelError::InvalidArtwork));
}

#[test]
fn stable_ids_include_kind_and_parents() {
    let movie = movie_id("Night Route");
    let series = series_id("Night Route");
    assert_ne!(movie, series);
    let first = Series::new(series.clone(), "Night Route").unwrap();
    let second = Series::new(series_id("Other Show"), "Other Show").unwrap();
    assert_ne!(
        SeasonId::for_season(&first.id, 1),
        SeasonId::for_season(&second.id, 1)
    );
    assert_ne!(
        EpisodeId::for_episode(&first.id, 1, 1),
        EpisodeId::for_episode(&first.id, 2, 1)
    );
    assert_eq!(
        EpisodeId::for_episode(&first.id, 1, 1),
        EpisodeId::for_episode(&first.id, 1, 1)
    );
}

#[test]
fn local_sources_normalize_trailing_separators_and_parent_components() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("videos");
    std::fs::create_dir_all(&base).unwrap();
    let trailing = format!("{}{}", base.display(), std::path::MAIN_SEPARATOR);
    let parent = base.join("..").join("videos");
    let first = Source::local_folder(SourceId::stable(&["a"]), &base, "First").unwrap();
    let second = Source::local_folder(SourceId::stable(&["b"]), &trailing, "Second").unwrap();
    let third = Source::local_folder(SourceId::stable(&["c"]), &parent, "Third").unwrap();
    assert_eq!(first.dedup_key(), second.dedup_key());
    assert_eq!(first.dedup_key(), third.dedup_key());
}

#[test]
fn playback_and_history_are_isolated_by_profile() {
    let policy = ProgressPolicy::default();
    let series = series_id("Night Route");
    let episode = EpisodeId::stable(&["episode-4"]);
    let first = ProfileScope::new(ProviderId::Jellyfin, "first").unwrap();
    let second = ProfileScope::new(ProviderId::Jellyfin, "second").unwrap();
    let mut left = state(&series, Some(episode.clone()), 120_000, 600_000, 10);
    left.profile = Some(first.clone());
    left.video = VideoId::stable(&["first"]);
    let mut right = state(&series, Some(episode), 240_000, 600_000, 20);
    right.profile = Some(second.clone());
    right.video = VideoId::stable(&["second"]);
    let entries = continue_watching(&[left.clone(), right], &policy);
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.profile.as_ref() == Some(&first))
            .count(),
        1
    );

    let mut history = WatchHistory::new(10).unwrap();
    history
        .record(WatchEvent {
            id: 1,
            profile: Some(first.clone()),
            video: VideoId::stable(&["first"]),
            title: series.clone(),
            episode: None,
            started_at_ms: 0,
            ended_at_ms: 120_000,
            position_ms: 120_000,
            duration_ms: 600_000,
            completed: false,
        })
        .unwrap();
    history
        .record(WatchEvent {
            id: 2,
            profile: None,
            video: VideoId::stable(&["guest"]),
            title: series.clone(),
            episode: None,
            started_at_ms: 0,
            ended_at_ms: 300_000,
            position_ms: 300_000,
            duration_ms: 600_000,
            completed: false,
        })
        .unwrap();
    assert_eq!(history.watched_ms(Some(&first), &series), 120_000);
    assert_eq!(history.watched_ms(None, &series), 300_000);
}

#[test]
fn equal_timestamps_resolve_to_the_same_source_regardless_of_input_order() {
    let policy = ProgressPolicy::default();
    let title = movie_id("A");
    let mut first = state(&title, None, 120_000, 600_000, 10);
    first.video = VideoId::stable(&["a"]);
    let mut second = state(&title, None, 120_000, 600_000, 10);
    second.video = VideoId::stable(&["b"]);
    let forward = continue_watching(&[first.clone(), second.clone()], &policy);
    let reverse = continue_watching(&[second, first], &policy);
    assert_eq!(forward[0].video, reverse[0].video);
    let left = VideoId::stable(&["a"]);
    let right = VideoId::stable(&["b"]);
    let expected = if left.as_str() > right.as_str() {
        left
    } else {
        right
    };
    assert_eq!(forward[0].video, expected);
}

#[test]
fn duplicate_resolution_does_not_merge_through_a_transitive_candidate() {
    let mut first = movie("Night Route", Some(2025));
    first.external_ids = external(ExternalScheme::Tmdb, "1");
    let second = movie("Night Route", Some(2025));
    let mut third = movie("Night Route", Some(2025));
    third.external_ids = external(ExternalScheme::Tmdb, "2");
    let titles = [
        Title::Movie(first),
        Title::Movie(second),
        Title::Movie(third),
    ];
    let keys = titles.iter().map(TitleKey::from_title).collect::<Vec<_>>();
    let resolution = resolve_duplicates(&keys);
    assert_eq!(resolution.groups, vec![vec![0, 1]]);
    assert!(resolution.conflicts.contains(&(0, 2)));
}

#[test]
fn watched_time_uses_the_real_interval_after_a_resume() {
    let event = WatchEvent {
        id: 1,
        profile: None,
        video: VideoId::stable(&["video"]),
        title: movie_id("Night Route"),
        episode: None,
        started_at_ms: 0,
        ended_at_ms: 600_000,
        position_ms: 5_400_000,
        duration_ms: 6_000_000,
        completed: false,
    };
    assert_eq!(event.watched_ms(), 600_000);
    let zero = WatchEvent {
        started_at_ms: 10,
        ended_at_ms: 10,
        position_ms: 100,
        ..event
    };
    assert_eq!(zero.watched_ms(), 0);
}

#[test]
fn history_limit_is_applied_per_profile() {
    let profile = ProfileScope::new(ProviderId::Jellyfin, "viewer").unwrap();
    let mut history = WatchHistory::new(1).unwrap();
    let event = |id: u64, profile: Option<ProfileScope>| WatchEvent {
        id,
        profile,
        video: VideoId::stable(&["video"]),
        title: movie_id("Night Route"),
        episode: None,
        started_at_ms: id * 10,
        ended_at_ms: id * 10 + 60_000,
        position_ms: 30_000,
        duration_ms: 600_000,
        completed: false,
    };
    history.record(event(1, None)).unwrap();
    history.record(event(2, None)).unwrap();
    history.record(event(3, Some(profile.clone()))).unwrap();
    history.record(event(4, Some(profile.clone()))).unwrap();
    assert_eq!(history.events().len(), 2);
    assert_eq!(history.events_for(None).count(), 1);
    assert_eq!(history.events_for(Some(&profile)).count(), 1);
}

#[test]
fn jellyfin_sources_require_the_jellyfin_profile_provider() {
    let scope = ProfileScope::new(ProviderId::Spotify, "listener").unwrap();
    assert!(
        Source::jellyfin(
            SourceId::stable(&["jellyfin"]),
            scope,
            "https://media.example.test",
            "Wrong provider"
        )
        .is_err()
    );
}

#[test]
fn video_schema_enforces_identity_and_state_invariants() {
    use rusqlite::{Connection, params};

    let connection = Connection::open_in_memory().unwrap();
    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    connection.execute_batch(MIGRATION).unwrap();
    let source = "a".repeat(32);
    let other_source = "b".repeat(32);
    let movie = "c".repeat(32);
    let series = "d".repeat(32);
    let season = "e".repeat(32);
    let episode = "f".repeat(32);
    let item = "1".repeat(32);
    let other_item = "2".repeat(32);
    let third_item = "3".repeat(32);
    let fourth_item = "6".repeat(32);
    let collection = "4".repeat(32);

    connection
        .execute(
            "INSERT INTO video_source(id,kind,dedup_key,location,name)
             VALUES(?1,'local-folder','local:/media','/media','Movies')",
            [&source],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_source(id,kind,provider,profile_id,dedup_key,location,name)
                 VALUES(?1,'jellyfin','jellyfin',NULL,'jellyfin:null','/media','Null')",
                [&other_source],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO video_source(id,kind,provider,profile_id,dedup_key,location,name)
                 VALUES(?1,'jellyfin','spotify','viewer','jellyfin:wrong','/media','Wrong')",
                [&other_source],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO video_source(id,kind,dedup_key,location,name)
                 VALUES(?1,'local-folder','local:/media','/media','Duplicate')",
                [&other_source],
            )
            .is_err()
    );

    connection
        .execute(
            "INSERT INTO video_title(id,kind,name,year) VALUES(?1,'movie','Night Route',2025)",
            [&movie],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_title(id,kind,name,year) VALUES(?1,'series','Night Route',2025)",
            [&series],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_external_id(title_id,kind,scheme,value)
             VALUES(?1,'movie','tmdb','123')",
            [&movie],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_external_id(title_id,kind,scheme,value)
                 VALUES(?1,'movie','tmdb','123')",
                [&series],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO video_external_id(title_id,kind,scheme,value)
                 VALUES(?1,'series','tmdb','124')",
                [&movie],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_external_id(title_id,kind,scheme,value)
             VALUES(?1,'series','tmdb','123')",
            [&series],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_external_id(title_id,kind,scheme,value)
                 VALUES(?1,'movie','imdb','12345')",
                [&movie],
            )
            .is_err()
    );

    connection
        .execute(
            "INSERT INTO video_season(id,series_id,number) VALUES(?1,?2,1)",
            params![season, series],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_season(id,series_id,number) VALUES(?1,?2,1)",
                params![other_item, series],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_episode(id,series_id,season_id,number,name)
             VALUES(?1,?2,?3,1,'Pilot')",
            params![episode, series, season],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_episode(id,series_id,season_id,number,name)
                 VALUES(?1,?2,?3,1,'Duplicate')",
                params![other_item, series, season],
            )
            .is_err()
    );

    connection
        .execute(
            "INSERT INTO video_item(id,source_id,title_id,locator,resume_key,probe,availability)
             VALUES(?1,?2,?3,'file1',?4,'pending','available')",
            params![item, source, movie, [0u8; 32].as_slice()],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_item(id,source_id,title_id,locator,resume_key,probe,availability)
                 VALUES(?1,?2,?3,'file1',?4,'pending','available')",
                params![other_item, source, movie, [0u8; 32].as_slice()],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO video_item(id,source_id,title_id,season_id,locator,resume_key,probe,availability)
                 VALUES(?1,?2,?3,?4,'file2',?5,'pending','available')",
                params![other_item, source, movie, season, [0u8; 32].as_slice()],
            )
            .is_err()
    );

    connection
        .execute(
            "INSERT INTO video_playback_state(video_id,title_id,position_ms,duration_ms,completed,updated_at_ms)
             VALUES(?1,?2,100,1000,0,1)",
            params![item, movie],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_playback_state(video_id,provider,profile_id,title_id,position_ms,duration_ms,completed,updated_at_ms)
             VALUES(?1,'jellyfin','viewer-a',?2,100,1000,0,1)",
            params![item, movie],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_playback_state(video_id,provider,profile_id,title_id,position_ms,duration_ms,completed,updated_at_ms)
             VALUES(?1,'jellyfin','viewer-b',?2,200,1000,0,2)",
            params![item, movie],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_playback_state(video_id,provider,profile_id,title_id,position_ms,duration_ms,completed,updated_at_ms)
                 VALUES(?1,'jellyfin','viewer-a',?2,300,1000,0,3)",
                params![item, movie],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_item(id,source_id,title_id,locator,resume_key,probe,availability)
             VALUES(?1,?2,?3,'file3',?4,'pending','available')",
            params![third_item, source, movie, [0u8; 32].as_slice()],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_playback_state(video_id,title_id,position_ms,duration_ms,completed,updated_at_ms)
                 VALUES(?1,?2,2000,1000,0,2)",
                params![third_item, movie],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_playback_state(video_id,title_id,position_ms,duration_ms,completed,updated_at_ms,audio_track,subtitle_track)
             VALUES(?1,?2,100,1000,0,1,'2','1')",
            params![third_item, movie],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_item(id,source_id,title_id,locator,resume_key,probe,availability)
             VALUES(?1,?2,?3,'file4',?4,'pending','available')",
            params![fourth_item, source, movie, [0u8; 32].as_slice()],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_playback_state(video_id,title_id,position_ms,duration_ms,completed,updated_at_ms,audio_track)
                 VALUES(?1,?2,100,1000,0,1,'')",
                params![fourth_item, movie],
            )
            .is_err()
    );
    assert!(
        connection
            .execute(
                "INSERT INTO video_watch_event(video_id,title_id,started_at_ms,ended_at_ms,position_ms,duration_ms,completed)
                 VALUES(?1,?2,10,5,1,10,0)",
                params![item, movie],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_watch_event(provider,profile_id,video_id,title_id,started_at_ms,ended_at_ms,position_ms,duration_ms,completed)
             VALUES('jellyfin','viewer-a',?1,?2,0,600000,100,1000,0)",
            params![item, movie],
        )
        .unwrap();

    assert!(
        connection
            .execute(
                "INSERT INTO video_collection(id,name,kind,created_at_ms,updated_at_ms)
                 VALUES(?1,'Invalid','manual',10,5)",
                [&"5".repeat(32)],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_collection(id,name,kind) VALUES(?1,'Favourites','manual')",
            [&collection],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO video_collection_item(collection_id,title_id,position)
             VALUES(?1,?2,0)",
            params![collection, movie],
        )
        .unwrap();
    assert!(
        connection
            .execute(
                "INSERT INTO video_collection_item(collection_id,title_id,position)
                 VALUES(?1,?2,0)",
                params![collection, series],
            )
            .is_err()
    );
    connection
        .execute(
            "INSERT INTO video_collection_item(collection_id,title_id,position)
             VALUES(?1,?2,1)",
            params![collection, series],
        )
        .unwrap();

    connection
        .execute("DELETE FROM video_title WHERE id=?1", [&movie])
        .unwrap();
    let events: i64 = connection
        .query_row("SELECT COUNT(*) FROM video_watch_event", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(events, 0);
}

#[test]
fn navigation_routes_round_trip_without_touching_music_routes() {
    let routes = [
        VideoRoute::Library(VideoSection::Overview),
        VideoRoute::Library(VideoSection::Continue),
        VideoRoute::Library(VideoSection::History),
        VideoRoute::Movie(movie_id("movie")),
        VideoRoute::Series(series_id("series")),
        VideoRoute::Collection(CollectionId::stable(&["collection"])),
        VideoRoute::Player(VideoId::stable(&["video"])),
    ];
    for route in routes {
        assert_eq!(VideoRoute::parse(&route.key()), Some(route.clone()));
    }
    assert_eq!(VideoRoute::parse("video").unwrap().key(), "video");
    assert_eq!(
        VideoRoute::parse("video/library/movies"),
        Some(VideoRoute::Library(VideoSection::Movies))
    );
    assert_eq!(VideoRoute::parse("video/movie/not-an-id"), None);
    assert_eq!(VideoRoute::parse("library/movies"), None);
    assert_eq!(VideoRoute::parse("video/library/unknown"), None);
}

#[test]
fn local_name_parsing_splits_movies_and_episodes() {
    let movie = parse_name("Дюна (2021) 1080p");
    assert_eq!(movie.kind, TitleKind::Movie);
    assert_eq!(movie.title, "Дюна");
    assert_eq!(movie.year, Some(2021));
    assert_eq!(movie.season, None);

    let episode = parse_name("Пространство S02E07 Тихий океан");
    assert_eq!(episode.kind, TitleKind::Series);
    assert_eq!(episode.title, "Пространство");
    assert_eq!(episode.season, Some(2));
    assert_eq!(episode.episode, Some(7));
    assert_eq!(episode.episode_name, "Тихий океан");

    let alternate = parse_name("Dark.3840X2160.1x04.Pilot.1280x720");
    assert_eq!(alternate.kind, TitleKind::Series);
    assert_eq!(alternate.title, "Dark");
    assert_eq!(alternate.episode_name, "Pilot");
    assert_eq!(alternate.year, None);
    assert_eq!((alternate.season, alternate.episode), (Some(1), Some(4)));
}

#[test]
fn local_name_parsing_uses_folder_fallback_without_inventing_metadata() {
    let episode = parse_name_with_folders("S01E01", &["Северный ветер 2020", "Видео"]);
    assert_eq!(episode.kind, TitleKind::Series);
    assert_eq!(episode.title, "Северный ветер");
    assert_eq!(episode.year, Some(2020));
    assert_eq!((episode.season, episode.episode), (Some(1), Some(1)));

    let movie = parse_name_with_folders("01", &["Дорога домой 1920x1080 2019"]);
    assert_eq!(movie.kind, TitleKind::Movie);
    assert_eq!(movie.title, "Дорога домой");
    assert_eq!(movie.year, Some(2019));

    let named = parse_name_with_folders("Дюна (2021)", &["Видео"]);
    assert_eq!(named.title, "Дюна");
    assert_eq!(named.year, Some(2021));

    let generic = parse_name_with_folders("notes", &["Сезон 1", "Видео"]);
    assert_eq!(generic.title, "notes");
    assert_eq!(generic.year, None);

    let untitled_episode = parse_name_with_folders("S01E01", &["Видео"]);
    assert_eq!(untitled_episode.title, crate::tr!("video.library.untitled"));
    assert!(!untitled_episode.title.contains("S01E01"));

    let untitled_movie = parse_name_with_folders("01", &["Movies"]);
    assert_eq!(untitled_movie.title, crate::tr!("video.library.untitled"));
    assert!(!untitled_movie.title.contains('0'));

    let service_folder = parse_name_with_folders("S01E01", &["Сериалы"]);
    assert_eq!(service_folder.title, crate::tr!("video.library.untitled"));
}

#[test]
fn folder_scan_discovers_local_posters_and_caches_them_by_content() {
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    let show = library.path().join("Северный ветер 2020");
    std::fs::create_dir_all(show.join("Сезон 1")).unwrap();
    std::fs::write(show.join("Сезон 1").join("S01E01.mkv"), b"episode fixture").unwrap();
    let poster = show.join("poster.png");
    image::RgbaImage::from_pixel(2, 3, image::Rgba([40, 110, 180, 255]))
        .save(&poster)
        .unwrap();

    let source = SourceId::stable(&["local"]);
    let mut scan = scan_folder(&source, library.path()).unwrap();
    assert_eq!(scan.files.len(), 1);
    assert_eq!(scan.files[0].title, "Северный ветер");
    assert_eq!(scan.files[0].year, Some(2020));
    let canonical_poster = poster.canonicalize().unwrap();
    assert_eq!(
        scan.files[0].poster.as_deref(),
        Some(canonical_poster.as_path())
    );

    let cache = profile.path().join("video-posters");
    cache_posters(&mut scan, &cache).unwrap();
    let uri = scan.files[0].poster_uri.clone().unwrap();
    let key = uri.strip_prefix(POSTER_URI_PREFIX).unwrap();
    let cached = cache.join(key);
    assert_eq!(
        std::fs::read(&cached).unwrap(),
        std::fs::read(&poster).unwrap()
    );
    assert!(key.ends_with(".png"));

    let removed = prune_posters(&cache, &[key.to_owned()]).unwrap();
    assert_eq!(removed, 0);
    let junk = cache.join("evil.txt");
    std::fs::write(&junk, b"keep me").unwrap();
    let removed = prune_posters(&cache, &[] as &[String]).unwrap();
    assert_eq!(removed, 1);
    assert!(!cached.exists());
    assert!(junk.exists());
    std::fs::remove_file(&junk).unwrap();
}

#[test]
fn oversized_or_non_image_posters_are_not_cached() {
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    std::fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
    std::fs::write(
        library.path().join("poster.png"),
        vec![0_u8; 9 * 1024 * 1024],
    )
    .unwrap();
    let source = SourceId::stable(&["local"]);
    let mut scan = scan_folder(&source, library.path()).unwrap();
    assert!(scan.files[0].poster.is_some());
    cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
    assert!(scan.files[0].poster_uri.is_none());

    std::fs::write(library.path().join("poster.png"), b"not an image").unwrap();
    let mut scan = scan_folder(&source, library.path()).unwrap();
    cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
    assert!(scan.files[0].poster_uri.is_none());

    let mismatch = library.path().join("mismatch.png");
    image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
        .save(&mismatch)
        .unwrap();
    std::fs::write(
        library.path().join("poster.jpg"),
        std::fs::read(&mismatch).unwrap(),
    )
    .unwrap();
    std::fs::remove_file(&mismatch).unwrap();
    std::fs::remove_file(library.path().join("poster.png")).unwrap();
    let mut scan = scan_folder(&source, library.path()).unwrap();
    cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
    assert!(scan.files[0].poster_uri.is_none());

    std::fs::remove_file(library.path().join("poster.jpg")).unwrap();
    image::RgbImage::from_pixel(2, 3, image::Rgb([1, 2, 3]))
        .save(library.path().join("poster.jpg"))
        .unwrap();
    let mut scan = scan_folder(&source, library.path()).unwrap();
    cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
    assert!(scan.files[0].poster_uri.is_some());
}

#[test]
fn poster_symlinks_are_not_followed() {
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
    let target = outside.path().join("poster.png");
    image::RgbaImage::from_pixel(2, 3, image::Rgba([40, 110, 180, 255]))
        .save(&target)
        .unwrap();
    let link = library.path().join("poster.png");
    #[cfg(windows)]
    let created = std::os::windows::fs::symlink_file(&target, &link);
    #[cfg(unix)]
    let created = std::os::unix::fs::symlink(&target, &link);
    if created.is_err() {
        return;
    }
    let source = SourceId::stable(&["local"]);
    let mut scan = scan_folder(&source, library.path()).unwrap();
    assert!(scan.files[0].poster.is_none());
    cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
    assert!(scan.files[0].poster_uri.is_none());
}

#[test]
fn local_folder_scan_upserts_incrementally_into_video_tables() {
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    std::fs::write(library.path().join("Дюна 1920x1080 (2021).mkv"), b"movie").unwrap();
    std::fs::write(library.path().join("Пространство S01E02.mkv"), b"episode").unwrap();
    std::fs::write(library.path().join("notes.txt"), b"ignored").unwrap();
    let store = crate::storage::Store::open(profile.path()).unwrap();
    let source =
        Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library").unwrap();
    let id = store.upsert_video_source(&source).unwrap();
    let scan = scan_folder(&id, library.path()).unwrap();
    assert_eq!(scan.files.len(), 2);
    let outcome = store.apply_video_scan(&id, &scan).unwrap();
    assert_eq!(outcome.added, 2);

    let movies = store.video_titles(TitleKind::Movie).unwrap();
    assert_eq!(movies.len(), 1);
    assert_eq!(movies[0].name, "Дюна");
    assert_eq!(movies[0].year, Some(2021));
    let series = store.video_titles(TitleKind::Series).unwrap();
    assert_eq!(series.len(), 1);
    let detail = store.video_detail(&series[0].id, "", "").unwrap().unwrap();
    assert_eq!(detail.seasons.len(), 1);
    assert_eq!(detail.seasons[0].episodes.len(), 1);
    assert_eq!(detail.seasons[0].episodes[0].number, 2);
    assert!(detail.seasons[0].episodes[0].locator.is_some());

    store
        .save_video_position(scan.files[0].resume_key.as_bytes(), 5_000)
        .unwrap();
    let continuing = store.video_continue("", "").unwrap();
    assert_eq!(continuing.len(), 1);
    assert_eq!(continuing[0].position_ms, 5_000);

    let again = store.apply_video_scan(&id, &scan).unwrap();
    assert_eq!(again.added, 0);
    assert_eq!(again.unchanged, 2);

    std::fs::remove_file(library.path().join("Дюна 1920x1080 (2021).mkv")).unwrap();
    let scan = scan_folder(&id, library.path()).unwrap();
    let outcome = store.apply_video_scan(&id, &scan).unwrap();
    assert_eq!(outcome.missing, 1);
    assert!(store.video_titles(TitleKind::Movie).unwrap().is_empty());
}

#[test]
#[ignore = "TIM-80 filesystem probe and SQLite timing for 10k synthetic files"]
fn local_video_catalog_ten_thousand_files() {
    use std::time::Instant;

    const SIZE: usize = 10_000;
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    for group in 0..100 {
        let folder = library.path().join(format!("Group {group}"));
        std::fs::create_dir(&folder).unwrap();
        for index in 0..100 {
            let movie = folder.join(format!("Fixture movie {} (2024).mkv", group * 100 + index));
            std::fs::write(movie, b"catalog fixture").unwrap();
        }
    }
    let store = crate::storage::Store::open(profile.path()).unwrap();
    let source = Source::local_folder(
        SourceId::stable(&["catalog-bench"]),
        library.path(),
        "Catalog bench",
    )
    .unwrap();
    let id = store.upsert_video_source(&source).unwrap();
    for (phase, expected_added, expected_unchanged) in [("first", SIZE, 0), ("repeat", 0, SIZE)] {
        let start = Instant::now();
        let mut scan = scan_folder(&id, library.path()).unwrap();
        cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
        let filesystem = start.elapsed();
        assert_eq!(scan.files.len(), SIZE);
        let start = Instant::now();
        let outcome = store.apply_video_scan(&id, &scan).unwrap();
        let persistence = start.elapsed();
        assert_eq!(outcome.added, expected_added);
        assert_eq!(outcome.unchanged, expected_unchanged);
        eprintln!(
            "video-catalog {SIZE} {phase}: filesystem {filesystem:?}, SQLite {persistence:?}"
        );
    }
}
