use super::*;

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn event(kind: TasteEventKind, recording: &str, artist: &str) -> TasteEvent {
    TasteEvent {
        kind,
        recording: recording.to_owned(),
        title: recording.to_owned(),
        artist: artist.to_owned(),
        artists: Vec::new(),
        genres: Vec::new(),
        at: NOW,
        listened_ms: None,
        duration_ms: None,
    }
}

fn play(recording: &str, artist: &str) -> TasteEvent {
    event(TasteEventKind::Play, recording, artist)
}

fn like(recording: &str, artist: &str) -> TasteEvent {
    event(TasteEventKind::Like, recording, artist)
}

fn skip(recording: &str, artist: &str) -> TasteEvent {
    event(TasteEventKind::Skip, recording, artist)
}

fn hide(recording: &str, artist: &str) -> TasteEvent {
    event(TasteEventKind::Hide, recording, artist)
}

fn days_ago(event: TasteEvent, days: i64) -> TasteEvent {
    TasteEvent {
        at: NOW - days * DAY,
        ..event
    }
}

fn minutes_ago(event: TasteEvent, minutes: i64) -> TasteEvent {
    TasteEvent {
        at: NOW - minutes * 60,
        ..event
    }
}

fn with_genres(mut event: TasteEvent, genres: &[&str]) -> TasteEvent {
    event.genres = genres.iter().map(|genre| (*genre).to_owned()).collect();
    event
}

fn candidate(id: &str, artist: &str) -> Candidate {
    Candidate {
        id: id.to_owned(),
        recording: id.to_owned(),
        title: id.to_owned(),
        artist: artist.to_owned(),
        artists: Vec::new(),
        genres: Vec::new(),
    }
}

fn genre_candidate(id: &str, artist: &str, genres: &[&str]) -> Candidate {
    Candidate {
        genres: genres.iter().map(|genre| (*genre).to_owned()).collect(),
        ..candidate(id, artist)
    }
}

fn ids(recommendations: &[Recommendation]) -> Vec<&str> {
    recommendations
        .iter()
        .map(|recommendation| recommendation.id.as_str())
        .collect()
}

#[test]
fn empty_input_builds_an_empty_profile_and_a_stable_fallback() {
    let profile = TasteProfile::build(&[], NOW);
    assert!(profile.is_empty());
    assert_eq!(profile.signal_mass, 0.0);
    assert_eq!(profile.confidence, 0.0);
    assert!(profile.top_artists(10).is_empty());
    assert!(profile.top_genres(10).is_empty());

    let pool = vec![candidate("b", "B"), candidate("a", "A")];
    assert!(recommend(&profile, &pool, Shelf::Discovery, 10).is_empty());
    let fallback = cold_start(&pool, 10);
    assert_eq!(ids(&fallback), ["a", "b"]);
    assert!(
        fallback
            .iter()
            .all(|recommendation| recommendation.reasons == [Reason::ColdStart])
    );
}

#[test]
fn any_input_order_produces_the_same_profile_and_recommendations() {
    let events = vec![
        with_genres(play("one", "Alpha"), &["Rock"]),
        with_genres(play("two", "Beta"), &["Jazz"]),
        like("three", "Alpha"),
        skip("four", "Beta"),
    ];
    let first = TasteProfile::build(&events, NOW);
    let reordered = vec![
        events[2].clone(),
        events[0].clone(),
        events[3].clone(),
        events[1].clone(),
    ];
    let second = TasteProfile::build(&reordered, NOW);
    assert_eq!(first, second);

    let pool = vec![
        genre_candidate("new-alpha", "Alpha", &["Rock"]),
        genre_candidate("new-beta", "Beta", &["Jazz"]),
    ];
    assert_eq!(
        recommend(&first, &pool, Shelf::Genre, 10),
        recommend(&second, &pool, Shelf::Genre, 10)
    );
}

#[test]
fn recent_plays_outrank_older_plays() {
    let events = vec![
        days_ago(play("a1", "A"), 60),
        days_ago(play("a2", "A"), 65),
        play("b1", "B"),
    ];
    let profile = TasteProfile::build(&events, NOW);
    assert_eq!(profile.top_artists(1)[0].name, "B");
    assert!(profile.artist("a").unwrap().score < profile.artist("b").unwrap().score);
}

#[test]
fn likes_outweigh_plays_and_skips_reduce_affinity() {
    let liked = TasteProfile::build(&[like("liked", "A"), play("b1", "B"), play("b2", "B")], NOW);
    assert_eq!(liked.top_artists(1)[0].name, "A");
    assert_eq!(liked.artist("a").unwrap().likes, 1);

    let skipped = TasteProfile::build(
        &[
            like("liked", "A"),
            skip("s1", "A"),
            skip("s2", "A"),
            skip("s3", "A"),
            play("b1", "B"),
            play("b2", "B"),
        ],
        NOW,
    );
    assert_eq!(skipped.top_artists(1)[0].name, "B");
    assert!(skipped.artist("a").unwrap().score < 0.0);
}

#[test]
fn multi_artist_events_split_artist_and_genre_affinity() {
    let mut collaborative = with_genres(play("collab", "A"), &["Rock", "Pop"]);
    collaborative.artists = vec!["A".to_owned(), "B".to_owned()];
    let profile = TasteProfile::build(&[collaborative, play("solo", "A")], NOW);

    let alpha = profile.artist("a").unwrap().score;
    let beta = profile.artist("b").unwrap().score;
    assert!(alpha > beta);
    assert!((alpha - 0.428_571_4).abs() < 0.000_1);
    assert!((beta - 0.2).abs() < 0.000_1);
    assert!((profile.genre("rock").unwrap().score - 0.2).abs() < 0.000_1);
    assert!((profile.genre("pop").unwrap().score - 0.2).abs() < 0.000_1);
}

#[test]
fn similar_artists_come_from_co_listening_and_explain_their_source() {
    let events = vec![
        minutes_ago(play("a1", "Alpha"), 20),
        minutes_ago(play("b1", "Beta"), 10),
        play("a2", "Alpha"),
    ];
    let profile = TasteProfile::build(&events, NOW);
    let pool = vec![
        candidate("new-beta", "Beta"),
        candidate("b1", "Beta"),
        candidate("new-gamma", "Gamma"),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::SimilarArtists, 10);
    assert_eq!(ids(&recommendations), ["new-beta"]);
    assert!(
        recommendations[0]
            .reasons
            .contains(&Reason::SimilarArtist("Alpha".to_owned()))
    );
    assert!(recommendations[0].reasons.contains(&Reason::Discovery));
}

#[test]
fn genre_shelf_matches_candidate_genres_without_a_known_artist() {
    let profile = TasteProfile::build(&[with_genres(play("a1", "Alpha"), &["Rock"])], NOW);
    let pool = vec![
        genre_candidate("rock", "Gamma", &["Rock"]),
        genre_candidate("jazz", "Delta", &["Jazz"]),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Genre, 10);
    assert_eq!(ids(&recommendations), ["rock"]);
    assert!(
        recommendations[0]
            .reasons
            .contains(&Reason::Genre("Rock".to_owned()))
    );
    assert!(profile.confidence < MIN_DISCOVERY_CONFIDENCE);
}

#[test]
fn repeat_shelf_returns_played_and_liked_recordings_only() {
    let events = vec![
        play("r1", "A"),
        play("r1", "A"),
        play("r1", "A"),
        like("r2", "A"),
    ];
    let profile = TasteProfile::build(&events, NOW);
    let pool = vec![
        candidate("r1", "A"),
        candidate("r2", "A"),
        candidate("r3", "A"),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Repeat, 10);
    assert_eq!(ids(&recommendations), ["r1", "r2"]);
    assert!(recommendations[0].reasons.contains(&Reason::Repeat(3)));
    assert!(recommendations[1].reasons.contains(&Reason::LikedRecording));
}

#[test]
fn discovery_needs_enough_signal_and_excludes_known_recordings() {
    let events = (0..10)
        .map(|index| play(&format!("r{index}"), if index % 2 == 0 { "A" } else { "B" }))
        .collect::<Vec<_>>();
    let profile = TasteProfile::build(&events, NOW);
    assert!(profile.confidence > MIN_DISCOVERY_CONFIDENCE);

    let pool = vec![
        candidate("new-a", "A"),
        candidate("new-c", "C"),
        candidate("r0", "A"),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Discovery, 10);
    assert_eq!(ids(&recommendations), ["new-a"]);
    assert!(recommendations[0].reasons.contains(&Reason::Discovery));
}

#[test]
fn sparse_signal_is_reported_without_panicking() {
    let profile = TasteProfile::build(&[play("r1", "A")], NOW);
    assert!(!profile.is_empty());
    assert!(profile.confidence > 0.0);
    assert!(profile.confidence < 0.1);
    assert_eq!(profile.artist("a").unwrap().plays, 1);

    let pool = vec![candidate("r1", "A"), candidate("r2", "A")];
    assert!(recommend(&profile, &pool, Shelf::Discovery, 10).is_empty());
    assert_eq!(ids(&recommend(&profile, &pool, Shelf::Repeat, 10)), ["r1"]);
}

#[test]
fn hidden_recordings_and_penalized_artists_are_excluded() {
    let events = vec![play("r1", "A"), hide("r1", "A"), play("c1", "C")];
    let profile = TasteProfile::build(&events, NOW);
    assert!(profile.recording("r1").unwrap().hidden);
    assert!(profile.artist("a").unwrap().score < 0.0);

    let pool = vec![
        candidate("r1", "A"),
        candidate("r2", "A"),
        candidate("c2", "C"),
    ];
    for shelf in [
        Shelf::SimilarArtists,
        Shelf::Genre,
        Shelf::Repeat,
        Shelf::Discovery,
    ] {
        let recommendations = recommend(&profile, &pool, shelf, 10);
        assert!(
            recommendations
                .iter()
                .all(|recommendation| recommendation.id != "r1" && recommendation.id != "r2")
        );
    }
}

#[test]
fn equal_scores_are_ordered_by_candidate_id() {
    let profile = TasteProfile::build(&[with_genres(play("seed", "Alpha"), &["Rock"])], NOW);
    let pool = vec![
        genre_candidate("b", "Alpha", &["Rock"]),
        genre_candidate("a", "Alpha", &["Rock"]),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Genre, 10);
    assert_eq!(ids(&recommendations), ["a", "b"]);
}

#[test]
fn a_short_play_is_weak_and_does_not_count_as_a_repeat() {
    let mut short = play("r1", "A");
    short.listened_ms = Some(10_000);
    short.duration_ms = Some(240_000);
    let profile = TasteProfile::build(&[short], NOW);
    let recording = profile.recording("r1").unwrap();
    assert_eq!(recording.plays, 0);
    assert!(profile.artist("a").unwrap().score < 0.05);
    assert!(recommend(&profile, &[candidate("r1", "A")], Shelf::Repeat, 10).is_empty());
}

#[test]
fn cold_start_uses_the_recording_key_when_the_candidate_has_no_id() {
    let mut pool = vec![candidate("", "A")];
    pool[0].recording = "recording-a".to_owned();
    pool[0].title = "Title A".to_owned();
    let fallback = cold_start(&pool, 10);
    assert_eq!(fallback.len(), 1);
    assert_eq!(fallback[0].id, "recording-a");
}

#[test]
fn skip_and_hide_do_not_lower_genre_affinity() {
    let mixed = vec![
        with_genres(play("good", "A"), &["Rock"]),
        with_genres(skip("skipped", "B"), &["Rock"]),
        with_genres(hide("hidden", "C"), &["Rock"]),
    ];
    let profile = TasteProfile::build(&mixed, NOW);
    let rock = profile.genre("rock").unwrap();
    assert!(rock.score > 0.0);
    assert_eq!(rock.events, 1);

    let negative_only = vec![
        with_genres(skip("skipped", "B"), &["Rock"]),
        with_genres(hide("hidden", "C"), &["Rock"]),
    ];
    let profile = TasteProfile::build(&negative_only, NOW);
    assert!(profile.genre("rock").is_none());
}

#[test]
fn genre_shelf_excludes_known_recordings() {
    let profile = TasteProfile::build(&[with_genres(play("known", "Alpha"), &["Rock"])], NOW);
    let pool = vec![
        genre_candidate("known", "Alpha", &["Rock"]),
        genre_candidate("new", "Gamma", &["Rock"]),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Genre, 10);
    assert_eq!(ids(&recommendations), ["new"]);
}

#[test]
fn duplicate_ids_keep_the_best_score_when_not_adjacent() {
    let events = vec![
        with_genres(play("a1", "A"), &["Rock"]),
        with_genres(play("a2", "A"), &["Rock"]),
        with_genres(play("a3", "A"), &["Rock"]),
        with_genres(play("b1", "B"), &["Rock"]),
    ];
    let profile = TasteProfile::build(&events, NOW);
    let pool = vec![
        genre_candidate("dup", "B", &["Rock"]),
        genre_candidate("other", "A", &["Rock"]),
        genre_candidate("dup", "A", &["Rock"]),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Genre, 10);
    assert_eq!(ids(&recommendations), ["dup", "other"]);
    assert!(
        recommendations[0]
            .reasons
            .contains(&Reason::KnownArtist("A".to_owned()))
    );
}

#[test]
fn a_negative_artist_is_excluded_even_with_a_positive_genre() {
    let events = vec![
        with_genres(play("good", "Good"), &["Rock"]),
        with_genres(play("bad-play", "Bad"), &["Rock"]),
        with_genres(skip("bad-skip", "Bad"), &["Rock"]),
    ];
    let profile = TasteProfile::build(&events, NOW);
    assert!(profile.artist("bad").unwrap().score < 0.0);
    assert!(profile.genre("rock").unwrap().score > 0.0);

    let pool = vec![
        genre_candidate("good-new", "Good", &["Rock"]),
        genre_candidate("bad-new", "Bad", &["Rock"]),
    ];
    let recommendations = recommend(&profile, &pool, Shelf::Genre, 10);
    assert_eq!(ids(&recommendations), ["good-new"]);
}

#[test]
fn equal_time_and_key_events_are_permutation_invariant() {
    let play_upper = play("same", "Artist");
    let like_event = like("same", "Artist");
    let mut play_lower = play("same", "artist");
    play_lower.listened_ms = Some(10);
    play_lower.duration_ms = Some(100);
    let events = vec![play_upper, like_event, play_lower];
    let expected = TasteProfile::build(&events, NOW);
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let reordered = order
            .iter()
            .map(|&index| events[index].clone())
            .collect::<Vec<_>>();
        assert_eq!(TasteProfile::build(&reordered, NOW), expected);
    }
}

#[test]
fn prefer_artist_raises_affinity_without_a_play() {
    let profile = TasteProfile::build(
        &[
            play("p", "A"),
            event(TasteEventKind::PreferArtist, "pref", "B"),
        ],
        NOW,
    );
    assert!(profile.artist("b").unwrap().score > profile.artist("a").unwrap().score);
    assert_eq!(profile.artist("b").unwrap().plays, 0);
}

#[test]
fn zero_limit_returns_empty_results() {
    let profile = TasteProfile::build(&[play("r", "A")], NOW);
    let pool = vec![candidate("r", "A")];
    assert!(recommend(&profile, &pool, Shelf::Repeat, 0).is_empty());
    assert!(cold_start(&pool, 0).is_empty());
}

#[test]
fn zero_duration_is_treated_as_an_unknown_short_play() {
    let mut broken = play("r", "A");
    broken.listened_ms = Some(10);
    broken.duration_ms = Some(0);
    let profile = TasteProfile::build(&[broken], NOW);
    assert_eq!(profile.recording("r").unwrap().plays, 0);
    assert!(profile.artist("a").unwrap().score < 0.05);
}

#[test]
fn a_skipped_recording_is_not_a_discovery_candidate() {
    let mut events = (0..10)
        .map(|index| play(&format!("r{index}"), if index % 2 == 0 { "A" } else { "B" }))
        .collect::<Vec<_>>();
    events.push(skip("skipped", "C"));
    events.push(play("c1", "C"));
    events.push(play("c2", "C"));
    let profile = TasteProfile::build(&events, NOW);
    assert_eq!(profile.recording("skipped").unwrap().skips, 1);
    assert!(profile.artist("c").unwrap().score > 0.0);

    let pool = vec![candidate("skipped", "C"), candidate("new-c", "C")];
    let recommendations = recommend(&profile, &pool, Shelf::Discovery, 10);
    assert!(!ids(&recommendations).contains(&"skipped"));
}

#[test]
fn tim_142_offline_ranking_baseline() {
    let mut events = vec![
        with_genres(like("a-like", "Alpha"), &["Rock"]),
        with_genres(minutes_ago(play("a-play", "Alpha"), 1), &["Rock"]),
        with_genres(play("a-play", "Alpha"), &["Rock"]),
        with_genres(play("b-play", "Beta"), &["Jazz"]),
    ];
    let pool = [
        candidate("z-unrelated", "Unknown"),
        genre_candidate("d-new", "Delta", &["Rock"]),
        genre_candidate("c-new", "Gamma", &["Rock"]),
        genre_candidate("b-new", "Beta", &["Jazz"]),
        genre_candidate("a-second", "Alpha", &["Rock"]),
        genre_candidate("a-play", "Alpha", &["Rock"]),
        genre_candidate("a-new", "Alpha", &["Rock"]),
        genre_candidate("a-like", "Alpha", &["Rock"]),
        genre_candidate("a-hidden", "Alpha", &["Rock"]),
    ];
    let before_feedback = TasteProfile::build(&events, NOW);
    let genre_before = recommend(&before_feedback, &pool, Shelf::Genre, pool.len());
    assert!(ids(&genre_before).contains(&"a-hidden"));
    assert!(ids(&genre_before).contains(&"d-new"));

    events.extend([hide("a-hidden", "Alpha"), skip("d-skip", "Delta")]);
    let profile = TasteProfile::build(&events, NOW);
    let genre_after = recommend(&profile, &pool, Shelf::Genre, pool.len());
    assert_eq!(ids(&genre_after), ["a-new", "a-second", "b-new", "c-new"]);

    for (shelf, expected) in [
        (Shelf::SimilarArtists, &["a-new", "a-second", "b-new"][..]),
        (Shelf::Genre, &["a-new", "a-second", "b-new"][..]),
        (Shelf::Repeat, &["a-play", "a-like"][..]),
        (Shelf::Discovery, &["a-new", "a-second", "b-new"][..]),
    ] {
        let recommendations = recommend(&profile, &pool, shelf, 3);
        assert_eq!(ids(&recommendations), expected);
        assert!(recommendations.iter().all(|item| !item.reasons.is_empty()));
    }

    events.push(days_ago(
        event(TasteEventKind::PreferArtist, "prefer-gamma", "Gamma"),
        1,
    ));
    let preferred = TasteProfile::build(&events, NOW);
    assert_eq!(
        ids(&recommend(&preferred, &pool, Shelf::Discovery, 3)),
        ["c-new", "a-new", "a-second"]
    );

    let empty = TasteProfile::build(&[], NOW);
    assert!(recommend(&empty, &pool, Shelf::Discovery, 3).is_empty());
    let eligible = pool
        .into_iter()
        .filter(|item| !matches!(item.id.as_str(), "a-hidden" | "d-new"))
        .collect::<Vec<_>>();
    let fallback = cold_start(&eligible, 3);
    assert_eq!(ids(&fallback), ["a-like", "a-new", "a-play"]);
    assert!(
        fallback
            .iter()
            .all(|item| item.reasons == [Reason::ColdStart])
    );
    assert!(cold_start(&[], 3).is_empty());
}
