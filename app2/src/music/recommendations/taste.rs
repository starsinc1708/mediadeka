use std::collections::{BTreeMap, BTreeSet};

use crate::music::normalized;

const HALF_LIFE_SECONDS: f32 = 30.0 * 86_400.0;
const MIN_RECENCY: f32 = 0.02;
const PLAY_WEIGHT: f32 = 1.0;
const LIKE_WEIGHT: f32 = 3.0;
const PREFER_WEIGHT: f32 = 2.5;
const SKIP_WEIGHT: f32 = -1.2;
const HIDE_WEIGHT: f32 = -4.0;
const SESSION_GAP_SECONDS: i64 = 30 * 60;
const SIMILAR_WEIGHT: f32 = 0.6;
const GENRE_WEIGHT: f32 = 0.5;
const REPEAT_WEIGHT: f32 = 0.4;
const DISCOVERY_WEIGHT: f32 = 0.25;
const HIDDEN_PENALTY: f32 = 2.0;
const CONFIDENCE_SCALE: f32 = 8.0;
const MIN_DISCOVERY_CONFIDENCE: f32 = 0.15;
const AFFINITY_SCALE: f32 = 2.0;
const PROFILE_LIMIT: usize = 50;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TasteEventKind {
    Started,
    Play,
    Like,
    Skip,
    Hide,
    PreferArtist,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TasteEvent {
    pub kind: TasteEventKind,
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub genres: Vec<String>,
    pub at: i64,
    pub listened_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl TasteEvent {
    fn recording_key(&self) -> String {
        recording_key(&self.recording, &self.title, &self.artist)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct EventSortKey {
    at: i64,
    recording: String,
    kind: u8,
    title: String,
    artist: String,
    artists: Vec<String>,
    genres: Vec<String>,
    listened_ms: Option<u64>,
    duration_ms: Option<u64>,
}

fn event_sort_key(event: &TasteEvent) -> EventSortKey {
    let mut artists = event.artists.clone();
    artists.sort();
    let mut genres = event.genres.clone();
    genres.sort();
    EventSortKey {
        at: event.at,
        recording: event.recording_key(),
        kind: kind_rank(event.kind),
        title: event.title.clone(),
        artist: event.artist.clone(),
        artists,
        genres,
        listened_ms: event.listened_ms,
        duration_ms: event.duration_ms,
    }
}

fn kind_rank(kind: TasteEventKind) -> u8 {
    match kind {
        TasteEventKind::Started => 5,
        TasteEventKind::Play => 0,
        TasteEventKind::Like => 1,
        TasteEventKind::Skip => 2,
        TasteEventKind::Hide => 3,
        TasteEventKind::PreferArtist => 4,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArtistAffinity {
    pub key: String,
    pub name: String,
    pub score: f32,
    pub plays: u32,
    pub likes: u32,
    pub skips: u32,
    pub last_seen: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GenreAffinity {
    pub key: String,
    pub name: String,
    pub score: f32,
    pub events: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RecordingAffinity {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub score: f32,
    pub plays: u32,
    pub skips: u32,
    pub liked: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SimilarArtist {
    pub artist: String,
    pub name: String,
    pub weight: f32,
    listening_evidence: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TasteProfile {
    pub artists: Vec<ArtistAffinity>,
    pub genres: Vec<GenreAffinity>,
    pub recordings: Vec<RecordingAffinity>,
    pub similar: BTreeMap<String, Vec<SimilarArtist>>,
    pub signal_mass: f32,
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub id: String,
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub genres: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, serde::Deserialize)]
pub(crate) enum Reason {
    ColdStart,
    LikedArtist(String),
    KnownArtist(String),
    SimilarArtist(String),
    Genre(String),
    LikedRecording,
    Repeat(u32),
    Discovery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Shelf {
    SimilarArtists,
    Genre,
    Repeat,
    Discovery,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Recommendation {
    pub id: String,
    pub score: f32,
    pub reasons: Vec<Reason>,
}

impl TasteProfile {
    pub(crate) fn build(events: &[TasteEvent], now: i64) -> Self {
        let mut ordered = events.iter().collect::<Vec<_>>();
        ordered.sort_by_cached_key(|event| event_sort_key(event));

        let mut artists = BTreeMap::<String, ArtistAggregate>::new();
        let mut genres = BTreeMap::<String, GenreAggregate>::new();
        let mut recordings = BTreeMap::<String, RecordingAggregate>::new();
        let mut signal_mass = 0.0;
        for event in &ordered {
            let (weight, completed) = event_weight(event, now);
            if weight > 0.0 {
                signal_mass += weight;
            }
            let credits = credit_map(&event.artist, &event.artists);
            let genre_names = genre_map(&event.genres);
            let key = event.recording_key();
            let credit_share = share(credits.len());
            let genre_share = share(genre_names.len());
            for (artist_key, name) in &credits {
                let artist = artists.entry(artist_key.clone()).or_default();
                if artist.name.is_empty() {
                    artist.name.clone_from(name);
                }
                artist.score += weight * credit_share;
                artist.last_seen = artist.last_seen.max(event.at);
                match event.kind {
                    TasteEventKind::Play if completed => artist.plays += 1,
                    TasteEventKind::Like => artist.likes += 1,
                    TasteEventKind::Skip | TasteEventKind::Hide => artist.skips += 1,
                    TasteEventKind::Started
                    | TasteEventKind::Play
                    | TasteEventKind::PreferArtist => {}
                }
            }
            if weight > 0.0 {
                for (genre_key, name) in &genre_names {
                    let genre = genres.entry(genre_key.clone()).or_default();
                    if genre.name.is_empty() {
                        genre.name.clone_from(name);
                    }
                    genre.score += weight * genre_share;
                    genre.events += 1;
                }
            }
            if key.is_empty() {
                continue;
            }
            let recording = recordings.entry(key).or_default();
            if recording.title.is_empty() && !event.title.trim().is_empty() {
                recording.title = event.title.trim().to_owned();
            }
            if recording.artist.is_empty() && !event.artist.trim().is_empty() {
                recording.artist = event.artist.trim().to_owned();
            }
            recording.score += weight;
            match event.kind {
                TasteEventKind::Play if completed => recording.plays += 1,
                TasteEventKind::Like => recording.liked = true,
                TasteEventKind::Skip => recording.skips += 1,
                TasteEventKind::Hide => recording.hidden = true,
                TasteEventKind::Started | TasteEventKind::Play | TasteEventKind::PreferArtist => {}
            }
        }

        let mut artists = artists
            .into_iter()
            .map(|(key, artist)| ArtistAffinity {
                key,
                name: artist.name,
                score: affinity(artist.score),
                plays: artist.plays,
                likes: artist.likes,
                skips: artist.skips,
                last_seen: artist.last_seen,
            })
            .collect::<Vec<_>>();
        artists.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.key.cmp(&right.key))
        });
        let positive_artists = artists.iter().filter(|artist| artist.score > 0.0).count();
        artists.truncate(PROFILE_LIMIT);

        let mut genres = genres
            .into_iter()
            .map(|(key, genre)| GenreAffinity {
                key,
                name: genre.name,
                score: affinity(genre.score),
                events: genre.events,
            })
            .collect::<Vec<_>>();
        genres.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.key.cmp(&right.key))
        });
        genres.truncate(PROFILE_LIMIT);

        let mut recordings = recordings
            .into_iter()
            .map(|(key, recording)| RecordingAffinity {
                key,
                title: recording.title,
                artist: recording.artist,
                score: affinity(recording.score),
                plays: recording.plays,
                skips: recording.skips,
                liked: recording.liked,
                hidden: recording.hidden,
            })
            .collect::<Vec<_>>();
        recordings.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.key.cmp(&right.key))
        });
        recordings.truncate(PROFILE_LIMIT);

        let similar = build_similar(&ordered, now, &artists);
        let diversity = positive_artists as f32 / (positive_artists as f32 + 3.0);
        let confidence = (signal_mass / (signal_mass + CONFIDENCE_SCALE)) * (0.5 + 0.5 * diversity);
        Self {
            artists,
            genres,
            recordings,
            similar,
            signal_mass,
            confidence,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.artists.iter().all(|artist| artist.score <= 0.0)
            && self.genres.iter().all(|genre| genre.score <= 0.0)
            && self
                .recordings
                .iter()
                .all(|recording| recording.score <= 0.0 || recording.hidden)
    }

    pub(crate) fn artist(&self, key: &str) -> Option<&ArtistAffinity> {
        self.artists.iter().find(|artist| artist.key == key)
    }

    pub(crate) fn genre(&self, key: &str) -> Option<&GenreAffinity> {
        self.genres.iter().find(|genre| genre.key == key)
    }

    pub(crate) fn recording(&self, key: &str) -> Option<&RecordingAffinity> {
        self.recordings
            .iter()
            .find(|recording| recording.key == key)
    }

    pub(crate) fn top_artists(&self, limit: usize) -> Vec<&ArtistAffinity> {
        self.artists
            .iter()
            .filter(|artist| artist.score > 0.0)
            .take(limit)
            .collect()
    }

    pub(crate) fn top_genres(&self, limit: usize) -> Vec<&GenreAffinity> {
        self.genres
            .iter()
            .filter(|genre| genre.score > 0.0)
            .take(limit)
            .collect()
    }
}

pub(crate) fn recommend(
    profile: &TasteProfile,
    pool: &[Candidate],
    shelf: Shelf,
    limit: usize,
) -> Vec<Recommendation> {
    if limit == 0 || profile.is_empty() {
        return Vec::new();
    }
    let mut recommendations = pool
        .iter()
        .filter_map(|candidate| {
            let key = recording_key(&candidate.recording, &candidate.title, &candidate.artist);
            let id = recommendation_id(candidate, &key)?;
            let evaluation = evaluate(profile, candidate, &key, false);
            let selected = match shelf {
                Shelf::SimilarArtists => evaluation.similar_artist && !evaluation.known_recording,
                Shelf::Genre => evaluation.genre_match && !evaluation.known_recording,
                Shelf::Repeat => evaluation.repeat,
                Shelf::Discovery => evaluation.discovery,
            };
            if !selected
                || evaluation.hidden
                || evaluation.negative_artist
                || evaluation.score <= 0.0
            {
                return None;
            }
            let mut reasons = evaluation.reasons;
            reasons.sort();
            reasons.dedup();
            Some(Recommendation {
                id,
                score: evaluation.score,
                reasons,
            })
        })
        .collect::<Vec<_>>();
    recommendations.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.id.cmp(&right.id))
            .then_with(|| left.reasons.cmp(&right.reasons))
    });
    let mut seen = BTreeSet::new();
    recommendations.retain(|recommendation| seen.insert(recommendation.id.clone()));
    recommendations.truncate(limit);
    recommendations
}

pub(crate) fn cold_start(pool: &[Candidate], limit: usize) -> Vec<Recommendation> {
    if limit == 0 {
        return Vec::new();
    }
    let mut recommendations = pool
        .iter()
        .filter_map(|candidate| {
            let key = recording_key(&candidate.recording, &candidate.title, &candidate.artist);
            Some(Recommendation {
                id: recommendation_id(candidate, &key)?,
                score: 0.0,
                reasons: vec![Reason::ColdStart],
            })
        })
        .collect::<Vec<_>>();
    recommendations.sort_by(|left, right| left.id.cmp(&right.id));
    let mut seen = BTreeSet::new();
    recommendations.retain(|recommendation| seen.insert(recommendation.id.clone()));
    recommendations.truncate(limit);
    recommendations
}

#[derive(Default)]
struct ArtistAggregate {
    name: String,
    score: f32,
    plays: u32,
    likes: u32,
    skips: u32,
    last_seen: i64,
}

#[derive(Default)]
struct GenreAggregate {
    name: String,
    score: f32,
    events: u32,
}

#[derive(Default)]
struct RecordingAggregate {
    title: String,
    artist: String,
    score: f32,
    plays: u32,
    skips: u32,
    liked: bool,
    hidden: bool,
}

#[derive(Default)]
pub(super) struct Evaluation {
    pub(super) score: f32,
    pub(super) reasons: Vec<Reason>,
    pub(super) known_artist: bool,
    pub(super) negative_artist: bool,
    pub(super) similar_artist: bool,
    pub(super) genre_match: bool,
    pub(super) repeat: bool,
    pub(super) discovery: bool,
    pub(super) hidden: bool,
    pub(super) known_recording: bool,
}

pub(super) fn evaluate(
    profile: &TasteProfile,
    candidate: &Candidate,
    key: &str,
    observed_recording: bool,
) -> Evaluation {
    let credits = credit_map(&candidate.artist, &candidate.artists);
    let genres = genre_map(&candidate.genres);
    let mut evaluation = Evaluation::default();
    let credit_share = share(credits.len());
    for (artist_key, name) in &credits {
        if let Some(artist) = profile.artist(artist_key) {
            evaluation.score += artist.score * credit_share;
            if artist.score > 0.0 {
                evaluation.known_artist = true;
                if artist.likes > 0 {
                    evaluation.reasons.push(Reason::LikedArtist(name.clone()));
                } else {
                    evaluation.reasons.push(Reason::KnownArtist(name.clone()));
                }
            } else if artist.score < 0.0 {
                evaluation.negative_artist = true;
            }
        }
        if let Some(relations) = profile.similar.get(artist_key) {
            for relation in relations {
                evaluation.score += relation.weight * credit_share * SIMILAR_WEIGHT;
                evaluation.similar_artist = true;
                if relation.listening_evidence {
                    evaluation
                        .reasons
                        .push(Reason::SimilarArtist(relation.name.clone()));
                }
            }
        }
    }
    let genre_share = share(genres.len());
    for (genre_key, name) in &genres {
        if let Some(genre) = profile.genre(genre_key) {
            evaluation.score += genre.score * genre_share * GENRE_WEIGHT;
            if genre.score > 0.0 {
                evaluation.genre_match = true;
                evaluation.reasons.push(Reason::Genre(name.clone()));
            }
        }
    }
    if !key.is_empty()
        && let Some(recording) = profile.recording(key)
    {
        evaluation.known_recording = recording.plays > 0 || recording.skips > 0 || recording.liked;
        if recording.hidden {
            evaluation.hidden = true;
            evaluation.score -= HIDDEN_PENALTY;
        } else if recording.score < 0.0 {
            evaluation.score += recording.score * 0.5;
        }
        if recording.liked {
            evaluation.repeat = true;
            evaluation.score += 0.5;
            evaluation.reasons.push(Reason::LikedRecording);
        }
        if recording.plays > 0 {
            evaluation.repeat = true;
            evaluation.score += REPEAT_WEIGHT * recording.plays.min(5) as f32;
            evaluation.reasons.push(Reason::Repeat(recording.plays));
        }
    }
    if !observed_recording
        && !evaluation.known_recording
        && !evaluation.hidden
        && profile.confidence >= MIN_DISCOVERY_CONFIDENCE
        && (evaluation.known_artist || evaluation.similar_artist || evaluation.genre_match)
    {
        evaluation.discovery = true;
        evaluation.score += DISCOVERY_WEIGHT;
        evaluation.reasons.push(Reason::Discovery);
    }
    evaluation
}

#[derive(Clone, Copy, Default)]
struct PairEvidence {
    weight: f32,
    freshest: f32,
    listening_evidence: bool,
}

fn build_similar(
    events: &[&TasteEvent],
    now: i64,
    artists: &[ArtistAffinity],
) -> BTreeMap<String, Vec<SimilarArtist>> {
    let mut names = BTreeMap::<String, String>::new();
    let mut links = BTreeMap::<(String, String), PairEvidence>::new();
    let sessions = events
        .iter()
        .copied()
        .filter(|event| {
            matches!(
                event.kind,
                TasteEventKind::Play | TasteEventKind::Like | TasteEventKind::PreferArtist
            )
        })
        .collect::<Vec<_>>();
    for pair in sessions.windows(2) {
        let left = pair[0];
        let right = pair[1];
        if right.at.saturating_sub(left.at) > SESSION_GAP_SECONDS
            || left.recording_key() == right.recording_key()
        {
            continue;
        }
        let left_credits = credit_map(&left.artist, &left.artists);
        let right_credits = credit_map(&right.artist, &right.artists);
        if left_credits.is_empty() || right_credits.is_empty() {
            continue;
        }
        let freshness = recency(left.at, now).min(recency(right.at, now));
        let weight = freshness / (left_credits.len() * right_credits.len()) as f32;
        let listened = left.kind == TasteEventKind::Play && right.kind == TasteEventKind::Play;
        for (left_key, left_name) in &left_credits {
            for (right_key, right_name) in &right_credits {
                if left_key == right_key {
                    continue;
                }
                names
                    .entry(left_key.clone())
                    .or_insert_with(|| left_name.clone());
                names
                    .entry(right_key.clone())
                    .or_insert_with(|| right_name.clone());
                let evidence = links.entry(ordered_pair(left_key, right_key)).or_default();
                evidence.weight += weight;
                evidence.freshest = evidence.freshest.max(freshness);
                evidence.listening_evidence |= listened;
            }
        }
    }

    let mut grouped = BTreeMap::<String, Vec<(String, PairEvidence)>>::new();
    for ((left, right), evidence) in links {
        grouped
            .entry(left.clone())
            .or_default()
            .push((right.clone(), evidence));
        grouped.entry(right).or_default().push((left, evidence));
    }
    let mut normalized = BTreeMap::<String, Vec<(String, f32, bool)>>::new();
    for (source, mut targets) in grouped {
        let max = targets
            .iter()
            .map(|(_, evidence)| evidence.weight)
            .fold(0.0, f32::max)
            .max(f32::EPSILON);
        targets.sort_by(|left, right| left.0.cmp(&right.0));
        for (target, evidence) in targets {
            normalized.entry(target).or_default().push((
                source.clone(),
                (evidence.weight / max) * evidence.freshest,
                evidence.listening_evidence,
            ));
        }
    }
    let scores = artists
        .iter()
        .map(|artist| (artist.key.as_str(), artist.score))
        .collect::<BTreeMap<_, _>>();
    let mut similar = BTreeMap::<String, Vec<SimilarArtist>>::new();
    for (target, relations) in normalized {
        let mut relations = relations
            .into_iter()
            .filter_map(|(source, weight, listening_evidence)| {
                let source_score = *scores.get(source.as_str())?;
                if source_score <= 0.0 {
                    return None;
                }
                let name = names.get(&source)?.clone();
                Some(SimilarArtist {
                    artist: source,
                    name,
                    weight: (weight * source_score).clamp(0.0, 1.0),
                    listening_evidence,
                })
            })
            .collect::<Vec<_>>();
        if relations.is_empty() {
            continue;
        }
        relations.sort_by(|left, right| {
            right
                .weight
                .total_cmp(&left.weight)
                .then_with(|| left.artist.cmp(&right.artist))
        });
        relations.truncate(PROFILE_LIMIT);
        similar.insert(target, relations);
    }
    similar
}

fn event_weight(event: &TasteEvent, now: i64) -> (f32, bool) {
    let decay = recency(event.at, now);
    match event.kind {
        TasteEventKind::Started => (0.25 * decay, false),
        TasteEventKind::Play => {
            let (weight, completed) = play_weight(event);
            (weight * decay, completed)
        }
        TasteEventKind::Like => (LIKE_WEIGHT * decay, true),
        TasteEventKind::PreferArtist => (PREFER_WEIGHT * decay, true),
        TasteEventKind::Skip => (SKIP_WEIGHT * decay, false),
        TasteEventKind::Hide => (HIDE_WEIGHT * decay, false),
    }
}

fn play_weight(event: &TasteEvent) -> (f32, bool) {
    match (event.listened_ms, event.duration_ms) {
        (_, Some(0)) => (PLAY_WEIGHT * 0.1, false),
        (Some(listened), Some(duration)) => {
            let completion = (listened as f32 / duration as f32).clamp(0.0, 1.0);
            if completion >= 0.5 {
                (PLAY_WEIGHT * completion, true)
            } else {
                (PLAY_WEIGHT * 0.1, false)
            }
        }
        (None, _) | (_, None) => (PLAY_WEIGHT, true),
    }
}

fn recency(at: i64, now: i64) -> f32 {
    let age = now.saturating_sub(at).max(0) as f32;
    0.5_f32
        .powf(age / HALF_LIFE_SECONDS)
        .clamp(MIN_RECENCY, 1.0)
}

fn affinity(score: f32) -> f32 {
    if score > 0.0 {
        score / (score + AFFINITY_SCALE)
    } else if score < 0.0 {
        score / (-score + AFFINITY_SCALE)
    } else {
        0.0
    }
}

fn share(count: usize) -> f32 {
    if count == 0 { 0.0 } else { 1.0 / count as f32 }
}

fn recording_key(recording: &str, title: &str, artist: &str) -> String {
    let recording = recording.trim();
    if !recording.is_empty() {
        return recording.to_owned();
    }
    let title = normalized(title);
    let artist = normalized(artist);
    if title.is_empty() && artist.is_empty() {
        String::new()
    } else {
        format!("{artist}|{title}")
    }
}

fn recommendation_id(candidate: &Candidate, key: &str) -> Option<String> {
    let id = candidate.id.trim();
    if !id.is_empty() {
        Some(id.to_owned())
    } else if !key.is_empty() {
        Some(key.to_owned())
    } else {
        None
    }
}

fn credit_map(primary: &str, artists: &[String]) -> Vec<(String, String)> {
    let mut credits = BTreeMap::<String, String>::new();
    let names = if artists.is_empty() {
        vec![primary]
    } else {
        artists.iter().map(String::as_str).collect()
    };
    for name in names {
        let key = normalized(name);
        if !key.is_empty() {
            credits.entry(key).or_insert_with(|| name.trim().to_owned());
        }
    }
    credits.into_iter().collect()
}

fn genre_map(genres: &[String]) -> Vec<(String, String)> {
    let mut values = BTreeMap::<String, String>::new();
    for name in genres {
        let key = normalized(name);
        if !key.is_empty() {
            values.entry(key).or_insert_with(|| name.trim().to_owned());
        }
    }
    values.into_iter().collect()
}

fn ordered_pair(left: &str, right: &str) -> (String, String) {
    if left < right {
        (left.to_owned(), right.to_owned())
    } else {
        (right.to_owned(), left.to_owned())
    }
}

#[cfg(test)]
mod tests;
