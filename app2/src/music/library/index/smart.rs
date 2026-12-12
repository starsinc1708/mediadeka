use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    music::{ObjectKind, likes::LikeIdentity, normalized},
    playback::{can_resolve, is_opensubsonic_track},
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
    storage::{
        PlaylistOriginal, SmartHistory, SmartLike, SmartPlaylistFacts, SmartPlaylistRules,
        SmartSource, Store, StoreError, cache::TrackAvailability,
        library_projection::LibraryProjection,
    },
};

use super::{
    Entry, EntryAction, EntryKey, LIBRARY_PAGE_SIZE, LibraryGeneration, LibraryIndex, LibraryRow,
    LibrarySort, MatchLinks, RankedProjection, Scope,
};

pub(crate) struct SmartProjection {
    index: Arc<LibraryIndex>,
    projection: Mutex<LibraryProjection>,
    expires: Option<i64>,
    offline: Option<(Store, SmartSource)>,
    source_unavailable: bool,
}

pub(super) struct SmartRanks {
    compiled: Arc<SmartProjection>,
    rows: Vec<usize>,
    rank_by_row: Vec<usize>,
}

impl SmartRanks {
    pub(super) fn rows(&self, range: Range<usize>) -> &[usize] {
        self.rows
            .get(range.start..range.end.min(self.rows.len()))
            .unwrap_or_default()
    }

    pub(super) fn anchor_rank(
        &self,
        provider: &str,
        profile: &str,
        id: &str,
    ) -> Result<Option<usize>, StoreError> {
        let row = self
            .compiled
            .projection
            .lock()
            .map_err(|_| StoreError::InvalidData)?
            .member_row_id(provider, profile, id)?;
        Ok(row
            .and_then(|row| self.rank_by_row.get(row).copied())
            .filter(|&rank| rank != usize::MAX))
    }
}

impl SmartProjection {
    pub(crate) fn compile(
        store: &Store,
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
        changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
        rules: &SmartPlaylistRules,
    ) -> Result<Arc<Self>, StoreError> {
        let facts = SmartPlaylistFacts::read(store, rules)?;
        let source_unavailable = rules.source.provider().is_some_and(|provider| {
            facts
                .active_profiles
                .get(&provider)
                .is_none_or(|active| !rules.source.matches_account(Some(provider), Some(active)))
        });
        let mut index = smart_index(batches, matches, changes, &facts);
        let cached = store.cached_recording_retention(rules.source.account())?;
        if rules.offline_only {
            for row in &mut index.rows {
                for member in &mut row.members {
                    member.offline = Some(offline_availability(member.entry(), &cached));
                }
            }
        } else {
            index.apply_downloads(&cached.into_keys().collect());
        }
        let expires = apply_rules(&mut index, rules, &facts, matches);
        let projection = Mutex::new(index.library_projection(None)?);
        Ok(Arc::new(Self {
            index: Arc::new(index),
            projection,
            expires,
            offline: rules
                .offline_only
                .then(|| (store.clone(), rules.source.clone())),
            source_unavailable,
        }))
    }

    pub(crate) fn is_fresh(&self) -> bool {
        self.expires.is_none_or(|expires| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok());
            now.is_some_and(|now| now < expires)
        })
    }

    pub(crate) fn rank(
        self: &Arc<Self>,
        text: &str,
        sort: LibrarySort,
    ) -> Result<LibraryGeneration, StoreError> {
        let downloaded = self.offline.is_some();
        let (summary, rows) = {
            let mut projection = self
                .projection
                .lock()
                .map_err(|_| StoreError::InvalidData)?;
            let summary = projection.rank(
                std::iter::empty(),
                normalized(text).split_whitespace(),
                downloaded,
                sort.projection_key(),
            )?;
            (summary, projection.ordered_row_ids()?)
        };
        let mut rank_by_row = vec![usize::MAX; self.index.rows.len()];
        for (rank, &row) in rows.iter().enumerate() {
            rank_by_row[row] = rank;
        }
        LibraryGeneration::from_ranked(
            self.index.clone(),
            RankedProjection::Smart(SmartRanks {
                compiled: self.clone(),
                rows,
                rank_by_row,
            }),
            &[],
            None,
            downloaded,
            summary,
        )
    }
}

impl LibraryGeneration {
    #[cfg(test)]
    pub(crate) fn new_smart(
        store: &Store,
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
        changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
        rules: &SmartPlaylistRules,
        text: &str,
        sort: LibrarySort,
    ) -> Result<Self, StoreError> {
        SmartProjection::compile(store, batches, matches, changes, rules)?.rank(text, sort)
    }

    pub(crate) fn compiled_smart(&self) -> Option<&Arc<SmartProjection>> {
        match &self.projection {
            RankedProjection::Standalone(_) => None,
            RankedProjection::Smart(ranks) => Some(&ranks.compiled),
        }
    }

    pub(crate) fn smart_source_unavailable(&self) -> bool {
        self.compiled_smart()
            .is_some_and(|compiled| compiled.source_unavailable)
    }

    pub(crate) fn next_smart_refresh_at(&self) -> Option<i64> {
        self.compiled_smart()?.expires
    }

    pub(crate) fn freezable_smart_files(
        &self,
        store: &Store,
        cancelled: &AtomicBool,
    ) -> Result<Vec<PlaylistOriginal>, StoreError> {
        if self.compiled_smart().is_none() {
            return Err(StoreError::InvalidData);
        }
        let original = store.playlist_original_checker();
        let mut files = Vec::new();
        for start in (0..self.total).step_by(LIBRARY_PAGE_SIZE) {
            if cancelled.load(Ordering::Acquire) {
                return Err(StoreError::ImportCancelled);
            }
            let end = start.saturating_add(LIBRARY_PAGE_SIZE).min(self.total);
            for (_, row) in self.ranked_rows(start..end)? {
                let entry = row.playback_entry(&self.scopes, self.only_downloaded);
                if entry.key.0 == Scope::Local
                    && let EntryAction::Track(PlaylistKey::Local(_), track) = &entry.action
                    && let Some(Media::File(path)) = &track.media
                    && let Some(original) = original(path)
                {
                    files.push(original);
                }
            }
        }
        Ok(files)
    }

    pub(super) fn smart_offline_store(&self) -> Option<(&Store, &SmartSource)> {
        let (store, source) = self.compiled_smart()?.offline.as_ref()?;
        Some((store, source))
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
                Scope::Local => entry
                    .identity()
                    .is_none_or(|identity| active_identity(&identity, facts)),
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

fn release_year(entry: &Entry, facts: &SmartPlaylistFacts) -> Option<u32> {
    let Scope::Provider { provider, profile } = &entry.key.0 else {
        return None;
    };
    let EntryAction::Track(_, track) = &entry.action else {
        return None;
    };
    let identity = known_identity(entry, facts)?;
    if identity.provider != Some(*provider) || identity.profile.as_ref() != Some(profile) {
        return None;
    }
    let years = facts.release_years.get(provider)?;
    identity
        .reference()
        .and_then(|reference| years.get(&reference).copied())
        .or_else(|| {
            let album = track.album_ref.as_ref()?;
            if album.provider != *provider || album.kind != ObjectKind::Album {
                return None;
            }
            years.get(album).copied()
        })
}

fn source_matches(entry: &Entry, source: &SmartSource) -> bool {
    match source {
        SmartSource::Any => true,
        SmartSource::Local => entry.key.0 == Scope::Local,
        SmartSource::Provider(provider) => entry.key.0.provider() == Some(*provider),
        SmartSource::Account { .. } => match &entry.key.0 {
            Scope::Provider { provider, profile } => {
                source.matches_account(Some(*provider), Some(profile))
                    && entry.identity().is_some_and(|identity| {
                        source.matches_account(identity.provider, identity.profile.as_deref())
                    })
            }
            Scope::Local => false,
        },
    }
}

fn fact_entry(entry: &Entry, source: &SmartSource) -> bool {
    !matches!(source, SmartSource::Account { .. }) || source_matches(entry, source)
}

fn representative(entry: &Entry, source: &SmartSource, artist: Option<&str>) -> bool {
    source_matches(entry, source)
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

fn like_matches(row: &LibraryRow, rules: &SmartPlaylistRules, facts: &SmartPlaylistFacts) -> bool {
    let states = || {
        row.entries()
            .filter(|entry| fact_entry(entry, &rules.source))
            .map(|entry| {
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
    match rules.liked {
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
    source: &SmartSource,
) -> (std::vec::IntoIter<usize>, HashMap<usize, Starts>) {
    let mut identities = HashMap::<_, Starts>::new();
    for (identity, &started) in &facts.latest_starts {
        if active_identity(identity, facts)
            && source.matches_account(identity.provider, identity.profile.as_deref())
        {
            identities.entry(identity).or_default().latest = Some(started);
        }
    }
    for (identity, &started) in &facts.next_start {
        if active_identity(identity, facts)
            && source.matches_account(identity.provider, identity.profile.as_deref())
        {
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

fn offline_availability(entry: &Entry, cached: &HashMap<LikeIdentity, bool>) -> TrackAvailability {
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
    let mut history = (rules.history != SmartHistory::Any)
        .then(|| history_aliases(index, facts, matches, &rules.source));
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
            member.selectable = representative(member.entry(), &rules.source, artist.as_deref())
                && (!rules.offline_only || member.downloaded())
                && rules
                    .release_year
                    .is_none_or(|year| release_year(member.entry(), facts) == Some(year));
        }
        if rules.offline_only {
            row.downloaded = row.members.iter().any(|member| member.selectable);
        }
        if !row.members.iter().any(|member| member.selectable) || !like_matches(row, rules, facts) {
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
                    .filter(|entry| fact_entry(entry, &rules.source))
                    .all(|entry| known_identity(entry, facts).is_some())
        }
    });
    next
}

#[cfg(test)]
mod tests;
