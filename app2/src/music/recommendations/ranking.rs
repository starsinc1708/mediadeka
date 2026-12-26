use std::collections::{HashMap, HashSet};

use super::{
    hybrid,
    signals::{self, Signal, Snapshot, allowed},
};

use crate::{
    music::{
        ObjectKind, library::Scope, likes::LikeIdentity, matching::MatchLinks, normalized, region,
    },
    playback::QueueEntry,
    storage::{Store, StoreError},
};

pub(super) const MIX_LENGTH: usize = 20;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Familiar,
    Discoveries,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DiscoveryBalance(u8);

impl DiscoveryBalance {
    pub(crate) const MAX: u8 = 100;

    pub(crate) fn new(level: u8) -> Self {
        Self(level.min(Self::MAX))
    }

    pub(crate) fn level(self) -> u8 {
        self.0
    }

    pub(super) fn weight(self) -> f32 {
        f32::from(self.0) / f32::from(Self::MAX)
    }

    fn prefers_discovery(self, slot: usize) -> bool {
        let level = usize::from(self.0);
        let max = usize::from(Self::MAX);
        (slot + 1) * level / max != slot * level / max
    }
}

impl Default for DiscoveryBalance {
    fn default() -> Self {
        Self(20)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RankPolicy {
    Mode(Mode),
    LocalWave(DiscoveryBalance),
}

impl RankPolicy {
    pub(super) fn favors_discovery(self, slot: usize) -> bool {
        match self {
            Self::Mode(Mode::Familiar) => slot % 5 == 4,
            Self::Mode(Mode::Discoveries) => slot % 3 != 2,
            Self::LocalWave(balance) => balance.prefers_discovery(slot),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Reaction {
    MoreLikeThis,
    Hide,
}

pub(crate) fn set_reaction(
    store: &Store,
    entry: &QueueEntry,
    reaction: Reaction,
) -> Result<(), StoreError> {
    if entry.recommendations.is_empty() && entry.library_file().is_none() {
        return Err(StoreError::InvalidData);
    }
    let identity =
        LikeIdentity::from_track(&entry.playlist, &entry.track).ok_or(StoreError::InvalidData)?;
    let artist = (reaction == Reaction::MoreLikeThis && entry.library_file().is_some())
        .then(|| normalized(&entry.track.artist));
    let hidden_track =
        (reaction == Reaction::Hide).then(|| (entry.track.title.trim(), entry.track.artist.trim()));
    store.write_recommendation_reaction(
        &identity,
        reaction,
        artist.as_deref().filter(|credit| !credit.is_empty()),
        hidden_track,
    )
}

#[derive(Default)]
struct Recording<'a> {
    liked: bool,
    starts: u32,
    latest: Option<i64>,
    skip: Option<i64>,
    excluded: bool,
    reaction: Option<(Reaction, Option<&'a str>)>,
}

pub(crate) struct Ranking {
    policy: RankPolicy,
    scope: Option<Scope>,
    now: i64,
    links: MatchLinks,
    snapshot: Snapshot,
}

impl Ranking {
    pub(crate) fn load(store: &Store, mode: Mode) -> Result<Self, StoreError> {
        Self::load_scoped(store, mode, None, chrono::Utc::now().timestamp())
    }

    pub(super) fn set_policy(&mut self, policy: RankPolicy) {
        self.policy = policy;
    }

    pub(crate) fn load_scoped(
        store: &Store,
        mode: Mode,
        scope: Option<Scope>,
        now: i64,
    ) -> Result<Self, StoreError> {
        Self::load_with_policy(store, RankPolicy::Mode(mode), scope, now)
    }

    pub(super) fn load_with_policy(
        store: &Store,
        policy: RankPolicy,
        scope: Option<Scope>,
        now: i64,
    ) -> Result<Self, StoreError> {
        let region = region();
        Ok(Self {
            links: MatchLinks::load(store, &region, ObjectKind::Track)?,
            snapshot: Snapshot::load(store, scope.as_ref(), now)?,
            scope,
            policy,
            now,
        })
    }

    #[cfg(all(test, windows))]
    pub(super) fn unranked(store: &Store) -> Result<Self, StoreError> {
        Ok(Self::without_signals(MatchLinks::load(
            store,
            &region(),
            ObjectKind::Track,
        )?))
    }

    #[cfg(test)]
    pub(super) fn without_signals(links: MatchLinks) -> Self {
        Self {
            policy: RankPolicy::Mode(Mode::default()),
            links,
            scope: None,
            now: 0,
            snapshot: Snapshot::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn entries(
        &self,
        candidates: &[QueueEntry],
        excluded: &[QueueEntry],
    ) -> Vec<QueueEntry> {
        self.picks_for_day(candidates, excluded, MIX_LENGTH)
            .into_iter()
            .map(|pick| pick.entry)
            .collect()
    }

    pub(super) fn picks_for_day(
        &self,
        candidates: &[QueueEntry],
        excluded: &[QueueEntry],
        limit: usize,
    ) -> Vec<hybrid::Pick> {
        self.picks(
            candidates,
            excluded,
            limit,
            self.now.div_euclid(86_400) as u64,
            &HashMap::new(),
        )
    }

    pub(crate) fn picks(
        &self,
        candidates: &[QueueEntry],
        excluded: &[QueueEntry],
        limit: usize,
        seed: u64,
        evidence: &HashMap<LikeIdentity, hybrid::Evidence>,
    ) -> Vec<hybrid::Pick> {
        if limit == 0 || candidates.is_empty() {
            return vec![];
        }
        let identities: Vec<_> = candidates
            .iter()
            .chain(excluded)
            .map(|entry| LikeIdentity::from_track(&entry.playlist, &entry.track))
            .collect();
        let mut groups = self.links.groups(
            identities
                .iter()
                .cloned()
                .chain(self.snapshot.signals.iter().map(|(id, _)| Some(id.clone())))
                .map(|id| (id.as_ref().and_then(LikeIdentity::reference), id)),
        );
        let mut editions = std::collections::BTreeMap::new();
        let mut exact = HashMap::new();
        for (i, entry) in candidates.iter().chain(excluded).enumerate() {
            let version = crate::music::identity::version_markers(&entry.track.title);
            let group = *editions.entry((groups[i], version)).or_insert(i);
            groups[i] = group;
            if let Some(id) = &identities[i] {
                exact.insert(id, group);
            }
        }
        for (group, (id, _)) in groups[identities.len()..]
            .iter_mut()
            .zip(&self.snapshot.signals)
        {
            if let Some(&known) = exact.get(id) {
                *group = known;
            }
        }
        let (candidate_groups, rest) = groups.split_at(candidates.len());
        let (excluded_groups, signal_groups) = rest.split_at(excluded.len());
        let mut state: Vec<_> = (0..groups.len()).map(|_| Recording::default()).collect();
        for &g in excluded_groups {
            state[g].excluded = true;
        }
        for (&g, (_, signal)) in signal_groups.iter().zip(&self.snapshot.signals) {
            let item = &mut state[g];
            match signal {
                Signal::Liked => item.liked = true,
                Signal::Started(at) => {
                    item.starts = item.starts.saturating_add(1);
                    item.latest = item.latest.max(Some(*at));
                }
                Signal::Skipped(at) => item.skip = item.skip.max(Some(*at)),
                Signal::Reaction(reaction, artist) => {
                    item.reaction = Some((*reaction, artist.as_deref()))
                }
            }
        }
        let preferred: HashSet<_> = state
            .iter()
            .filter_map(|s| match s.reaction {
                Some((Reaction::MoreLikeThis, artist)) => artist,
                _ => None,
            })
            .collect();
        let context = hybrid::Context {
            profile: &self.snapshot.profile,
            now: self.now,
            policy: self.policy,
            seed,
            recent_artists: &self.snapshot.recent_artists,
        };
        let within_scope = |idx: usize| {
            identities[idx]
                .as_ref()
                .is_some_and(|id| allowed(self.scope.as_ref(), id))
                && match self.scope.as_ref() {
                    None => true,
                    Some(Scope::Local) => candidates[idx].playlist.provider().is_none(),
                    Some(Scope::Provider { provider, profile }) => {
                        candidates[idx].playlist.connected_source()
                            == Some((*provider, Some(profile.as_str())))
                    }
                }
        };
        let rated = candidates
            .iter()
            .zip(candidate_groups)
            .enumerate()
            .filter_map(|(i, (entry, &g))| {
                let id = identities[i].as_ref()?;
                let s = &state[g];
                if s.excluded
                    || matches!(s.reaction, Some((Reaction::Hide, _)))
                    || !within_scope(i)
                    || !entry.is_playable()
                {
                    return None;
                }
                Some(context.rate(
                    i,
                    g,
                    entry,
                    signals::key(id),
                    evidence.get(id),
                    &hybrid::Observed {
                        likes: s.liked,
                        starts: s.starts,
                        latest: s.latest,
                        skip: s.skip,
                        requested: matches!(s.reaction, Some((Reaction::MoreLikeThis, _))),
                        preferred_artist:
                            preferred.contains(normalized(&entry.track.artist).as_str()),
                    },
                ))
            })
            .collect();
        let queued_credits: Vec<_> = excluded[excluded.len().saturating_sub(MIX_LENGTH)..]
            .iter()
            .map(|entry| hybrid::track_artist_keys(&entry.track))
            .collect();
        let mut positions = HashMap::new();
        let mut picks = Vec::new();
        for (index, group, reasons) in
            hybrid::select(rated, limit.min(128), self.policy, &queued_credits)
        {
            positions.insert(group, picks.len());
            picks.push(hybrid::Pick {
                entry: candidates[index].clone(),
                reasons,
            });
        }
        for (i, &g) in candidate_groups.iter().enumerate() {
            if let Some(&pos) = positions.get(&g)
                && within_scope(i)
            {
                let origins = &mut picks[pos].entry.recommendations;
                for o in &candidates[i].recommendations {
                    if !origins.contains(o) {
                        origins.push(o.clone());
                    }
                }
            }
        }
        picks
    }
}
