use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use crate::{
    music::{likes::LikeIdentity, normalized},
    playback::{can_resolve, is_opensubsonic_track},
    playlist::Media,
    providers::ProviderId,
    storage::{
        SmartHistory, SmartLike, SmartPlaylistFacts, SmartPlaylistRules, SmartSource, Store,
        StoreError, cache::TrackAvailability,
    },
};

use super::{
    Entry, EntryAction, EntryKey, LibraryGeneration, LibraryIndex, LibraryRow, LibrarySort,
    MatchLinks, Scope,
};

impl LibraryGeneration {
    pub(crate) fn new_smart(
        store: &Store,
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
        changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
        rules: &SmartPlaylistRules,
        text: &str,
        sort: LibrarySort,
    ) -> Result<Self, StoreError> {
        let facts = SmartPlaylistFacts::read(store, rules)?;
        let mut index = smart_index(batches, matches, changes, &facts);
        if rules.offline_only {
            let cached = store.cached_recording_retention()?;
            for row in &mut index.rows {
                for member in &mut row.members {
                    member.offline = Some(offline_availability(member.entry(), &cached));
                }
            }
        } else {
            index.apply_downloads(&store.cached_recordings()?);
        }
        let next = apply_rules(&mut index, rules, &facts, matches);
        let mut generation = Self::new(index, &[], None, text, rules.offline_only, sort)?;
        generation.smart_offline = rules.offline_only.then(|| store.clone());
        generation.next_smart_refresh_at = next;
        Ok(generation)
    }

    pub(crate) fn next_smart_refresh_at(&self) -> Option<i64> {
        self.next_smart_refresh_at
    }
}

fn active_identity(identity: &LikeIdentity, facts: &SmartPlaylistFacts) -> bool {
    match (identity.provider, identity.profile.as_ref()) {
        (provider, None) => !provider.is_some_and(ProviderId::is_profile_scoped),
        (Some(provider), Some(profile)) => facts.active_profiles.get(&provider) == Some(profile),
        _ => false,
    }
}

fn active_links(matches: &MatchLinks, facts: &SmartPlaylistFacts) -> MatchLinks {
    MatchLinks {
        native: matches.native.clone(),
        choices: matches
            .choices
            .iter()
            .filter(|(left, right)| active_identity(left, facts) && active_identity(right, facts))
            .cloned()
            .collect(),
    }
}

fn smart_index(
    batches: impl IntoIterator<Item = Arc<[Entry]>>,
    matches: &MatchLinks,
    changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
    facts: &SmartPlaylistFacts,
) -> LibraryIndex {
    LibraryIndex::build_filtered(batches, &active_links(matches, facts), changes, |entry| {
        matches!(&entry.action, EntryAction::Track(_, _))
            && match &entry.key.0 {
                Scope::Local => entry.identity().is_none_or(|identity| {
                    identity.profile.is_none() || active_identity(&identity, facts)
                }),
                Scope::Provider { provider, profile } => {
                    facts.active_profiles.get(provider) == Some(profile)
                }
            }
    })
}

fn known_identity(entry: &Entry, facts: &SmartPlaylistFacts) -> Option<LikeIdentity> {
    let EntryAction::Track(_, track) = &entry.action else {
        return None;
    };
    entry.identity().filter(|identity| {
        active_identity(identity, facts)
            && (identity.provider.is_some() || matches!(track.media, Some(Media::File(_))))
    })
}

fn representative(entry: &Entry, source: SmartSource, artist: Option<&str>) -> bool {
    let source_matches = match source {
        SmartSource::Any => true,
        SmartSource::Local => entry.key.0 == Scope::Local,
        SmartSource::Provider(provider) => entry.key.0.provider() == Some(provider),
    };
    source_matches
        && artist.is_none_or(|artist| {
            let EntryAction::Track(_, track) = &entry.action else {
                return false;
            };
            if track.artists.is_empty() && track.artist_credits.is_empty() {
                return normalized(&track.artist) == artist;
            }
            track
                .artists
                .iter()
                .map(String::as_str)
                .chain(
                    track
                        .artist_credits
                        .iter()
                        .map(|credit| credit.name.as_str()),
                )
                .any(|name| normalized(name) == artist)
        })
}

fn like_matches(row: &LibraryRow, rule: SmartLike, facts: &SmartPlaylistFacts) -> bool {
    let states = || {
        row.entries().map(|entry| {
            let identity = known_identity(entry, facts)?;
            if entry.key.0 == Scope::Local {
                let liked = facts.local_likes.contains(&identity);
                return (identity.provider.is_none() || liked).then_some(liked);
            }
            facts
                .remote_likes
                .get(&identity)
                .copied()
                .or(entry.liked.then_some(true))
        })
    };
    match rule {
        SmartLike::Any => true,
        SmartLike::Liked => states().any(|state| state == Some(true)),
        SmartLike::NotLiked => states().all(|state| state == Some(false)),
    }
}

#[derive(Clone, Copy, Default)]
struct Starts {
    latest: Option<i64>,
    future: Option<i64>,
}

impl Starts {
    fn merge(&mut self, other: Self) {
        self.latest = self.latest.max(other.latest);
        self.future = earliest(self.future, other.future);
    }
}

fn earliest(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    left.into_iter().chain(right).min()
}

fn history_aliases(
    index: &LibraryIndex,
    facts: &SmartPlaylistFacts,
    matches: &MatchLinks,
) -> (std::vec::IntoIter<usize>, HashMap<usize, Starts>) {
    let mut identities = HashMap::<_, Starts>::new();
    for (identity, &started) in &facts.latest_starts {
        if active_identity(identity, facts) {
            identities.entry(identity).or_default().latest = Some(started);
        }
    }
    for (identity, &started) in &facts.next_start {
        if active_identity(identity, facts) {
            identities.entry(identity).or_default().future = Some(started);
        }
    }
    let (keys, starts): (Vec<_>, Vec<_>) = identities.into_iter().unzip();
    let members = index
        .rows
        .iter()
        .flat_map(LibraryRow::entries)
        .map(|entry| {
            let identity = known_identity(entry, facts);
            (
                identity.as_ref().and_then(LikeIdentity::reference),
                identity,
            )
        });
    let history = keys
        .into_iter()
        .map(|identity| (identity.reference(), Some((*identity).clone())));
    let mut groups = active_links(matches, facts)
        .groups(history.chain(members))
        .into_iter();
    let mut known = HashMap::<_, Starts>::new();
    for (starts, group) in starts.into_iter().zip(groups.by_ref()) {
        known.entry(group).or_default().merge(starts);
    }
    (groups, known)
}

fn offline_availability(
    entry: &Entry,
    cached: &HashMap<LikeIdentity, bool>,
) -> TrackAvailability {
    let EntryAction::Track(playlist, track) = &entry.action else {
        return TrackAvailability::Missing;
    };
    if let Some(Media::File(path)) = &track.media {
        return if path.is_absolute() && path.to_str().is_some() && path.is_file() {
            TrackAvailability::Original
        } else {
            TrackAvailability::Missing
        };
    }
    if !is_opensubsonic_track(playlist, track) && can_resolve(playlist, track) {
        match entry.identity().and_then(|identity| cached.get(&identity)) {
            Some(true) => return TrackAvailability::Download,
            Some(false) => return TrackAvailability::Cache,
            None => {}
        }
    }
    TrackAvailability::Missing
}

fn apply_rules(
    index: &mut LibraryIndex,
    rules: &SmartPlaylistRules,
    facts: &SmartPlaylistFacts,
    matches: &MatchLinks,
) -> Option<i64> {
    let mut history =
        (rules.history != SmartHistory::Any).then(|| history_aliases(index, facts, matches));
    let artist = rules.artist.as_deref().map(normalized);
    let mut next = None;
    index.rows.retain_mut(|row| {
        let starts = history.as_mut().map(|(groups, known)| {
            let mut starts = Starts::default();
            for group in groups.by_ref().take(row.members.len()) {
                if let Some(&entry) = known.get(&group) {
                    starts.merge(entry);
                }
            }
            starts
        });
        for member in &mut row.members {
            member.selectable = representative(member.entry(), rules.source, artist.as_deref())
                && (!rules.offline_only || member.downloaded());
        }
        if rules.offline_only {
            row.downloaded = row.members.iter().any(|member| member.selectable);
        }
        if !row.members.iter().any(|member| member.selectable)
            || !like_matches(row, rules.liked, facts)
        {
            return false;
        }
        let Some(starts) = starts else {
            return true;
        };
        let (period, played) = match rules.history {
            SmartHistory::PlayedWithin(period) => (period, true),
            SmartHistory::NoRecordWithin(period) => (period, false),
            SmartHistory::Any => return true,
        };
        let latest = starts
            .latest
            .filter(|&started| started >= facts.now.saturating_sub(period.seconds()));
        next = earliest(next, starts.future);
        if let Some(started) = latest {
            next = earliest(next, started.checked_add(period.seconds() + 1));
        }
        if played {
            latest.is_some()
        } else {
            latest.is_none()
                && row
                    .entries()
                    .all(|entry| known_identity(entry, facts).is_some())
        }
    });
    next
}

#[cfg(test)]
mod tests;
