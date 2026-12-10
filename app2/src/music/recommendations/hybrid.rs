use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    Mode,
    ranking::RankPolicy,
    taste::{self, Candidate, TasteProfile},
};
use crate::{music::normalized, playback::QueueEntry, playlist::PlaylistTrack};

#[derive(Clone, Debug, Default)]
pub(crate) struct Evidence {
    pub genres: Vec<String>,
    pub listenbrainz: Option<f32>,
    pub acoustic: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Basis {
    Taste(taste::Reason),
    History(u32),
    Requested,
    PreferredArtist,
    NativePlaylist,
    LocalLibrary,
    NotInRecentHistory,
    ListenBrainz,
    AcousticSimilarity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pool {
    Familiar,
    Genre,
    Explore,
    Cold,
}

pub(crate) struct Pick {
    pub entry: QueueEntry,
    pub reasons: Vec<Basis>,
    pub pool: Pool,
    pub score: f32,
}

pub(super) struct Rated {
    pub index: usize,
    pub group: usize,
    pool: Pool,
    score: f32,
    reasons: Vec<Basis>,
    artists: Vec<String>,
    tie: u64,
    native: bool,
    familiar: bool,
    unobserved: bool,
}

pub(super) struct Observed {
    pub likes: bool,
    pub starts: u32,
    pub latest: Option<i64>,
    pub skip: Option<i64>,
    pub requested: bool,
    pub preferred_artist: bool,
}

pub(super) struct Context<'a> {
    pub profile: &'a TasteProfile,
    pub now: i64,
    pub seed: u64,
    pub policy: RankPolicy,
    pub recent_artists: &'a HashMap<String, u32>,
}

impl Context<'_> {
    pub(super) fn rate(
        &self,
        index: usize,
        group: usize,
        entry: &QueueEntry,
        recording: String,
        facts: Option<&Evidence>,
        observed: &Observed,
    ) -> Rated {
        let credits = track_credits(&entry.track);
        let candidate = Candidate {
            id: recording.clone(),
            recording,
            title: entry.track.title.clone(),
            artist: entry.track.artist.clone(),
            artists: credits,
            genres: facts.map(|f| f.genres.clone()).unwrap_or_default(),
        };
        let known_recording = observed.starts > 0
            || observed.likes
            || observed.skip.is_some()
            || matches!(self.policy, RankPolicy::LocalWave(_)) && observed.requested;
        let evaluation = taste::evaluate(
            self.profile,
            &candidate,
            &candidate.recording,
            known_recording,
        );
        let mut reasons: Vec<_> = evaluation.reasons.into_iter().map(Basis::Taste).collect();
        let confidence = self.profile.confidence.clamp(0.0, 1.0);
        let mut score = evaluation.score.clamp(-2.0, 2.0) * confidence;
        if observed.likes {
            if !reasons.contains(&Basis::Taste(taste::Reason::LikedRecording)) {
                reasons.push(Basis::Taste(taste::Reason::LikedRecording));
            }
        }
        if observed.starts > 0 {
            reasons.push(Basis::History(observed.starts));
        }
        if observed.requested {
            reasons.push(Basis::Requested);
            score += 1.25;
        } else if observed.preferred_artist {
            reasons.push(Basis::PreferredArtist);
            score += 0.6;
        }
        let familiar = observed.starts > 0 || observed.likes;
        let unobserved = !known_recording;
        let familiar_strength = 3.0 + 0.1 * observed.starts.min(5) as f32;
        match self.policy {
            RankPolicy::Mode(Mode::Familiar) if familiar => score += familiar_strength,
            RankPolicy::Mode(Mode::Discoveries) if unobserved => {
                score += 3.0;
                reasons.push(Basis::NotInRecentHistory);
            }
            RankPolicy::LocalWave(balance) => {
                let weight = balance.weight();
                if familiar {
                    score += familiar_strength * (1.0 - weight);
                } else if unobserved && weight > 0.0 {
                    score += 3.0 * weight;
                    reasons.push(Basis::NotInRecentHistory);
                }
            }
            _ => {}
        }
        if let Some(at) = observed.latest {
            let days = self.now.saturating_sub(at).max(0) as f32 / 86_400.0;
            let recency = match self.policy {
                RankPolicy::Mode(Mode::Familiar) => 0.12,
                RankPolicy::Mode(Mode::Discoveries) => -0.5,
                RankPolicy::LocalWave(balance) => 0.12 - 0.62 * balance.weight(),
            };
            score += recency / (1.0 + days / 7.0);
        }
        if let Some(at) = observed.skip {
            let hours = self.now.saturating_sub(at).max(0) as f32 / 3600.0;
            score -= 4.0 / (1.0 + hours / 24.0);
        }
        for (value, reason) in [
            (facts.and_then(|f| f.listenbrainz), Basis::ListenBrainz),
            (facts.and_then(|f| f.acoustic), Basis::AcousticSimilarity),
        ] {
            if let Some(weight) = value.filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0) {
                score += 0.35 * weight;
                reasons.push(reason);
            }
        }
        let native = !entry.recommendations.is_empty();
        reasons.push(if native {
            Basis::NativePlaylist
        } else {
            Basis::LocalLibrary
        });
        let pool = if familiar || observed.requested || observed.preferred_artist {
            Pool::Familiar
        } else if evaluation.genre_match {
            Pool::Genre
        } else if self.profile.signal_mass > 0.0 {
            Pool::Explore
        } else {
            Pool::Cold
        };
        if pool == Pool::Cold {
            reasons.push(Basis::Taste(taste::Reason::ColdStart));
        }
        let artists = credit_keys(&candidate.artist, &candidate.artists);
        let plays_today = artists
            .iter()
            .filter_map(|artist| self.recent_artists.get(artist))
            .max()
            .copied()
            .unwrap_or(0);
        score -= 0.18 * plays_today.saturating_sub(2).min(8) as f32;
        let tie = candidate
            .id
            .bytes()
            .fold(self.seed ^ 0xcbf29ce484222325, |h, byte| {
                (h ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        Rated {
            index,
            group,
            pool,
            score,
            reasons,
            artists,
            tie,
            native,
            familiar,
            unobserved,
        }
    }
}

pub(super) fn track_credits(track: &PlaylistTrack) -> Vec<String> {
    if track.artist_credits.is_empty() {
        track.artists.clone()
    } else {
        track
            .artist_credits
            .iter()
            .map(|artist| artist.name.clone())
            .collect()
    }
}

fn credit_keys(display_artist: &str, credits: &[String]) -> Vec<String> {
    let mut keys: Vec<_> = if credits.is_empty() {
        vec![normalized(display_artist)]
    } else {
        credits.iter().map(|name| normalized(name)).collect()
    };
    keys.retain(|key| !key.is_empty());
    keys.sort();
    keys.dedup();
    keys
}

pub(super) fn track_artist_keys(track: &PlaylistTrack) -> Vec<String> {
    credit_keys(&track.artist, &track_credits(track))
}

pub(super) fn select(
    mut rows: Vec<Rated>,
    limit: usize,
    policy: RankPolicy,
    queued_credits: &[Vec<String>],
) -> Vec<(usize, usize, Pool, f32, Vec<Basis>)> {
    let mut result = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    for artist in queued_credits.iter().flatten() {
        *counts.entry(artist.clone()).or_default() += 1;
    }
    let mut recent = queued_credits.last().cloned().unwrap_or_default();
    let mut used = HashSet::<usize>::new();
    while result.len() < limit && !rows.is_empty() {
        let slot = result.len();
        let discovery_slot = policy.favors_discovery(slot);
        let adjusted = |r: &Rated| {
            let fatigue = r
                .artists
                .iter()
                .map(|a| counts.get(a).copied().unwrap_or(0))
                .max()
                .unwrap_or(0);
            let adjacent = r.artists.iter().any(|a| recent.contains(a));
            let local_turn = slot % 5 == 3 && !r.native;
            let preferred = match policy {
                RankPolicy::Mode(_) => {
                    discovery_slot && matches!(r.pool, Pool::Genre | Pool::Explore)
                }
                RankPolicy::LocalWave(_) if discovery_slot => r.unobserved,
                RankPolicy::LocalWave(_) => r.familiar,
            };
            r.score + if local_turn { 0.4 } else { 0.0 }
                - 0.55 * fatigue.min(8) as f32
                - if adjacent { 0.85 } else { 0.0 }
                + if preferred { 0.9 } else { 0.0 }
        };
        let Some((at, selected_score)) = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !used.contains(&row.group))
            .map(|(i, row)| (i, adjusted(row)))
            .max_by(|(i, a), (j, b)| {
                let left = &rows[*i];
                let right = &rows[*j];
                a.total_cmp(b)
                    .then_with(|| left.native.cmp(&right.native))
                    .then_with(|| {
                        if left.native {
                            right.index.cmp(&left.index)
                        } else {
                            left.tie.cmp(&right.tie)
                        }
                    })
                    .then_with(|| right.index.cmp(&left.index))
            })
        else {
            break;
        };
        let row = rows.swap_remove(at);
        used.insert(row.group);
        for artist in &row.artists {
            *counts.entry(artist.clone()).or_default() += 1;
        }
        recent = row.artists;
        result.push((row.index, row.group, row.pool, selected_score, row.reasons));
    }
    result
}
