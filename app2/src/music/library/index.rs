use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::{
    music::{ObjectKind, ObjectRef, likes::LikeIdentity, normalized},
    playback::{QueueEntry, can_resolve},
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{HomeItem, ProviderId, collections::Collection},
    storage::{
        StoreError,
        cache::TrackAvailability,
        library_projection::{LibraryProjection, ProjectionMember, ProjectionSummary},
    },
};

use super::MatchLinks;

mod filters;
mod smart;
pub(crate) use filters::{
    TrackAdded, TrackEncoding, TrackEncodings, TrackFilters, TrackVersion, inspect_track_encodings,
};
pub(crate) use smart::SmartProjection;
#[cfg(test)]
mod sql_projection_tests;

pub(crate) const LIBRARY_PAGE_SIZE: usize = 128;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) enum Scope {
    Local,
    Provider {
        provider: ProviderId,
        profile: String,
    },
}

impl Scope {
    pub(crate) fn provider(&self) -> Option<ProviderId> {
        match self {
            Self::Local => None,
            Self::Provider { provider, .. } => Some(*provider),
        }
    }

    pub(crate) fn label(&self) -> &'static str {
        self.provider()
            .map_or("Mediadeka", ProviderId::display_name)
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LibraryGroup {
    Album { title: String, artist: String },
    Artist(String),
}

impl LibraryGroup {
    pub(crate) fn title(&self) -> &str {
        match self {
            Self::Album { title, .. } | Self::Artist(title) => title,
        }
    }

    pub(crate) fn contains(&self, track: &PlaylistTrack) -> bool {
        match self {
            Self::Album { title, artist } => {
                track.album.as_deref() == Some(title) && track.artist == *artist
            }
            Self::Artist(artist) => track.artist == *artist,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) enum EntryId {
    Source(String),
    LocalPlaylist(i64),
    LocalGroup(LibraryGroup),
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct EntryKey(pub Scope, pub EntryId);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum EntryAction {
    Track(PlaylistKey, PlaylistTrack),
    Object {
        profile: String,
        object: ObjectRef,
        item: HomeItem,
    },
    LocalPlaylist {
        id: i64,
        track_count: usize,
    },
    LocalGroup(LibraryGroup),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Entry {
    pub key: EntryKey,
    pub title: String,
    pub subtitle: String,
    pub artwork: Option<String>,
    pub year: Option<u32>,
    pub added: Option<i64>,
    pub downloaded: bool,
    pub liked: bool,
    pub action: EntryAction,
    tokens: String,
    title_sort: String,
    subtitle_sort: String,
    album_sort: String,
}

impl Entry {
    #[cfg(feature = "capture")]
    pub(crate) fn sample_file_for_capture(track: PlaylistTrack) -> Self {
        Self::track(Scope::Local, PlaylistKey::Local(0), track, false)
    }

    pub(super) fn track(scope: Scope, key: PlaylistKey, track: PlaylistTrack, liked: bool) -> Self {
        let downloaded = matches!(&track.media, Some(Media::File(path)) if path.is_file());
        let title_sort = normalized(&track.title);
        let subtitle_sort = normalized(&track.artist);
        let album = track.album.as_deref().map(normalized).unwrap_or_default();
        let tokens = format!("{title_sort} {subtitle_sort} {album}");
        Self {
            key: EntryKey(scope, EntryId::Source(track.id.clone())),
            title: track.title.clone(),
            subtitle: track.artist.clone(),
            artwork: track.artwork.clone(),
            year: None,
            added: track.added.as_deref().and_then(date),
            downloaded,
            liked,
            action: EntryAction::Track(key, track),
            title_sort,
            subtitle_sort,
            album_sort: album,
            tokens,
        }
    }

    pub(super) fn item(
        key: EntryKey,
        item: &HomeItem,
        added: Option<&str>,
        downloaded: bool,
        action: EntryAction,
    ) -> Self {
        let title_sort = normalized(&item.title);
        let subtitle_sort = normalized(&item.subtitle);
        Self {
            key,
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            artwork: item.artwork.clone(),
            year: None,
            added: added.and_then(date),
            downloaded,
            liked: false,
            action,
            tokens: format!("{title_sort} {subtitle_sort}"),
            album_sort: String::new(),
            title_sort,
            subtitle_sort,
        }
    }

    fn identity(&self) -> Option<LikeIdentity> {
        match &self.action {
            EntryAction::Track(key, track) => LikeIdentity::from_track(key, track),
            _ => None,
        }
    }

    pub(crate) fn object(&self) -> Option<ObjectRef> {
        match &self.action {
            EntryAction::Track(_, _) => {
                let identity = self.identity()?;
                Some(ObjectRef {
                    provider: identity.provider?,
                    kind: ObjectKind::Track,
                    id: identity.id,
                })
            }
            EntryAction::Object { object, .. } => Some(object.clone()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn matches_word(&self, word: &str) -> bool {
        self.tokens.contains(word)
    }

    pub(super) fn matches_query(&self, query: &crate::model::SearchQuery) -> bool {
        let text = match &self.action {
            EntryAction::Track(_, track) => format!(
                "{} {} {}",
                track.title,
                track.artist,
                track.album.as_deref().unwrap_or_default()
            ),
            _ => format!("{} {}", self.title, self.subtitle),
        };
        query.matches_index(&crate::model::index_text(&text))
    }
}

fn date(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .or_else(|| DateTime::parse_from_str(value, "%Y/%m/%d %H:%M:%S %z").ok())
        .map(|date| date.timestamp())
        .or_else(|| {
            Some(
                NaiveDate::parse_from_str(value, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)?
                    .and_utc()
                    .timestamp(),
            )
        })
}

pub(crate) fn source_entries(
    provider: ProviderId,
    profile: &str,
    collection: Collection,
) -> Vec<Entry> {
    let scope = Scope::Provider {
        provider,
        profile: profile.to_owned(),
    };
    let object = |item: HomeItem, added: Option<&str>, year| {
        let target = ObjectRef::from_item(provider, &item)?;
        let mut entry = Entry::item(
            EntryKey(scope.clone(), EntryId::Source(item.id.clone())),
            &item,
            added,
            false,
            EntryAction::Object {
                profile: profile.to_owned(),
                object: target,
                item: item.clone(),
            },
        );
        entry.year = year;
        Some(entry)
    };
    match collection {
        Collection::Liked(tracks) => tracks
            .into_iter()
            .map(|track| remote_liked_track(scope.clone(), provider, profile, track))
            .collect(),
        Collection::Albums(items) | Collection::Artists(items) => items
            .into_iter()
            .filter_map(|item| object(item.item, item.added.as_deref(), item.year))
            .collect(),
        Collection::Playlists(items) => items
            .into_iter()
            .filter_map(|item| object(item, None, None))
            .collect(),
    }
}

pub(super) fn remote_liked_track(
    scope: Scope,
    provider: ProviderId,
    profile: &str,
    track: PlaylistTrack,
) -> Entry {
    Entry::track(
        scope,
        PlaylistKey::Source {
            provider,
            profile: Some(profile.to_owned()),
            id: format!("track:{}", track.id),
        },
        track,
        true,
    )
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LibrarySort {
    #[default]
    Recent,
    Title,
    Artist,
    Album,
}

impl LibrarySort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Recent => crate::tr!("library.sort-date"),
            Self::Title => crate::tr!("library.sort-title"),
            Self::Artist => crate::tr!("library.sort-artist"),
            Self::Album => crate::tr!("library.sort-album"),
        }
    }
}

#[derive(Clone)]
struct Member {
    batch: Arc<[Entry]>,
    index: usize,
    cached: bool,
    selectable: bool,
    offline: Option<TrackAvailability>,
}

impl Member {
    fn entry(&self) -> &Entry {
        &self.batch[self.index]
    }

    fn downloaded(&self) -> bool {
        self.offline.map_or_else(
            || self.cached || self.entry().downloaded,
            |origin| {
                matches!(
                    origin,
                    TrackAvailability::Original
                        | TrackAvailability::Download
                        | TrackAvailability::Cache
                )
            },
        )
    }
}

#[derive(Clone)]
pub(crate) struct LibraryRow {
    members: Vec<Member>,
    pub downloaded: bool,
    pub added: Option<i64>,
}

impl LibraryRow {
    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.members.iter().map(Member::entry)
    }

    fn in_group(&self, group: &LibraryGroup) -> bool {
        self.entries().any(|entry| {
            entry.key.0 == Scope::Local
                && matches!(&entry.action, EntryAction::Track(_, track) if group.contains(track))
        })
    }

    pub(crate) fn entry(&self, scopes: &[Scope]) -> &Entry {
        self.representative(scopes).entry()
    }

    pub(crate) fn offline_availability(&self, scopes: &[Scope]) -> Option<TrackAvailability> {
        self.representative(scopes).offline
    }

    fn representative(&self, scopes: &[Scope]) -> &Member {
        let mut members = self.members.iter().filter(|member| {
            member.selectable && (scopes.is_empty() || scopes.contains(&member.entry().key.0))
        });
        members
            .clone()
            .find(|member| member.downloaded())
            .or_else(|| members.next())
            .unwrap_or(&self.members[0])
    }

    pub(crate) fn playback_entry(&self, scopes: &[Scope], only_downloaded: bool) -> &Entry {
        self.entry(if only_downloaded && self.downloaded {
            &[]
        } else {
            scopes
        })
    }

    pub(crate) fn scopes(&self) -> impl Iterator<Item = &Scope> {
        self.entries().enumerate().filter_map(|(index, entry)| {
            (!self
                .entries()
                .take(index)
                .any(|other| other.key.0 == entry.key.0))
            .then_some(&entry.key.0)
        })
    }
}

#[derive(Default)]
pub(crate) struct LibraryIndex {
    pub rows: Vec<LibraryRow>,
}

#[derive(Clone, Default)]
pub(crate) struct LibraryResults {
    #[cfg(test)]
    pub visible: Vec<usize>,
    pub scope_counts: BTreeMap<Scope, usize>,
    pub visible_providers: usize,
    pub unfiltered: usize,
    pub downloaded: usize,
    pub first_added: Option<i64>,
}

fn scope_fields(scope: &Scope) -> (&str, &str) {
    match scope {
        Scope::Local => ("", ""),
        Scope::Provider { provider, profile } => (provider.as_str(), profile),
    }
}

fn key_fields(key: &EntryKey) -> (&str, &str, Cow<'_, str>) {
    let (provider, profile) = scope_fields(&key.0);
    let id = match &key.1 {
        EntryId::Source(id) if provider.is_empty() => Cow::Owned(format!("track:{id}")),
        EntryId::Source(id) => Cow::Borrowed(id.as_str()),
        EntryId::LocalPlaylist(id) => Cow::Owned(format!("playlist:{id}")),
        EntryId::LocalGroup(LibraryGroup::Artist(artist)) => Cow::Owned(format!("artist:{artist}")),
        EntryId::LocalGroup(LibraryGroup::Album { title, artist }) => {
            Cow::Owned(format!("album:{}:{artist}{title}", artist.len()))
        }
    };
    (provider, profile, id)
}

impl LibrarySort {
    fn projection_key(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
        }
    }
}

enum RankedProjection {
    Standalone(Mutex<LibraryProjection>),
    Smart(smart::SmartRanks),
}

pub(crate) struct LibraryGeneration {
    index: Arc<LibraryIndex>,
    projection: RankedProjection,
    pub scopes: Vec<Scope>,
    pub group: Option<LibraryGroup>,
    pub only_downloaded: bool,
    pub total: usize,
    pub results: LibraryResults,
}

impl LibraryGeneration {
    pub(crate) fn new(
        index: LibraryIndex,
        scopes: &[Scope],
        group: Option<&LibraryGroup>,
        text: &str,
        downloaded: bool,
        sort: LibrarySort,
    ) -> Result<Self, StoreError> {
        let mut projection = index.library_projection(group)?;
        let summary = projection.rank(
            scopes.iter().map(scope_fields),
            normalized(text).split_whitespace(),
            downloaded,
            sort.projection_key(),
        )?;
        Self::from_ranked(
            Arc::new(index),
            RankedProjection::Standalone(Mutex::new(projection)),
            scopes,
            group,
            downloaded,
            summary,
        )
    }

    fn from_ranked(
        index: Arc<LibraryIndex>,
        projection: RankedProjection,
        scopes: &[Scope],
        group: Option<&LibraryGroup>,
        downloaded: bool,
        summary: ProjectionSummary,
    ) -> Result<Self, StoreError> {
        let mut scope_counts = BTreeMap::new();
        for ((provider, profile), count) in summary.counts {
            let scope = if provider.is_empty() {
                Scope::Local
            } else {
                let provider = ProviderId::ALL
                    .into_iter()
                    .find(|value| value.as_str() == provider)
                    .ok_or(StoreError::InvalidData)?;
                Scope::Provider { provider, profile }
            };
            scope_counts.insert(scope, count);
        }
        Ok(Self {
            index,
            projection,
            scopes: scopes.to_vec(),
            group: group.cloned(),
            only_downloaded: downloaded,
            total: summary.total,
            results: LibraryResults {
                #[cfg(test)]
                visible: Vec::new(),
                scope_counts,
                visible_providers: summary.visible_providers,
                unfiltered: summary.unfiltered,
                downloaded: summary.downloaded,
                first_added: summary.first_added,
            },
        })
    }

    fn ranked_rows(
        &self,
        range: Range<usize>,
    ) -> Result<impl Iterator<Item = (usize, &LibraryRow)> + '_, StoreError> {
        let start = range.start;
        let (sql, cached) = match &self.projection {
            RankedProjection::Standalone(projection) => (
                projection
                    .lock()
                    .map_err(|_| StoreError::InvalidData)?
                    .page(range)?,
                &[][..],
            ),
            RankedProjection::Smart(ranks) => (Vec::new(), ranks.rows(range)),
        };
        let rows = sql.into_iter().map(|(rank, row, _)| (rank, row)).chain(
            cached
                .iter()
                .enumerate()
                .map(move |(offset, &row)| (start + offset, row)),
        );
        Ok(rows.map(move |(rank, row)| (rank, &self.index.rows[row])))
    }

    pub(crate) fn window(&self, range: Range<usize>) -> Result<Vec<LibraryRow>, StoreError> {
        Ok(self
            .ranked_rows(range)?
            .map(|(_, row)| row.clone())
            .collect())
    }

    pub(crate) fn anchor_rank(&self, key: &EntryKey) -> Result<Option<usize>, StoreError> {
        let (provider, profile, id) = key_fields(key);
        match &self.projection {
            RankedProjection::Standalone(projection) => Ok(projection
                .lock()
                .map_err(|_| StoreError::InvalidData)?
                .anchor_rank(provider, profile, &id)?),
            RankedProjection::Smart(ranks) => ranks.anchor_rank(provider, profile, &id),
        }
    }

    pub(crate) fn smart_offline(&self) -> bool {
        self.smart_offline_store().is_some()
    }

    pub(crate) fn track_queue(
        &self,
        selected: Option<usize>,
        cancelled: &AtomicBool,
    ) -> Result<Option<(Vec<QueueEntry>, usize)>, StoreError> {
        let mut entries = Vec::new();
        let mut current = None;
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let ordinary_library = matches!(&self.projection, RankedProjection::Standalone(_));
        let cached = self
            .smart_offline_store()
            .map(|(store, source)| store.cached_recording_retention(source.account()))
            .transpose()?;
        for start in (0..self.total).step_by(LIBRARY_PAGE_SIZE) {
            if cancelled.load(Ordering::Acquire) {
                return Ok(None);
            }
            let end = start.saturating_add(LIBRARY_PAGE_SIZE).min(self.total);
            for (rank, row) in self.ranked_rows(start..end)? {
                let entry = row.playback_entry(&self.scopes, self.only_downloaded);
                let EntryAction::Track(playlist, track) = &entry.action else {
                    continue;
                };
                if !can_resolve(playlist, track)
                    || (ordinary_library
                        && matches!(&track.media, Some(Media::File(path)) if !path.is_file()))
                {
                    continue;
                }
                if let Some(cached) = &cached {
                    let still_available = match &track.media {
                        Some(Media::File(path)) => path.is_file(),
                        _ => entry
                            .identity()
                            .is_some_and(|identity| cached.contains_key(&identity)),
                    };
                    if !still_available {
                        continue;
                    }
                }
                if selected.is_none_or(|selected| selected == rank) {
                    current.get_or_insert(entries.len());
                }
                entries.push(QueueEntry {
                    playlist: playlist.clone(),
                    playlist_revision: None,
                    index: rank,
                    track: track.clone(),
                    recommendations: Vec::new(),
                });
            }
        }
        Ok(current.map(|index| (entries, index)))
    }

    pub(crate) fn local_group_tracks(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Vec<(PlaylistKey, PlaylistTrack)>, StoreError> {
        let mut tracks = Vec::new();
        for start in (0..self.total).step_by(LIBRARY_PAGE_SIZE) {
            if cancelled.load(Ordering::Acquire) {
                return Ok(Vec::new());
            }
            let end = start.saturating_add(LIBRARY_PAGE_SIZE).min(self.total);
            tracks.extend(self.ranked_rows(start..end)?.filter_map(|(_, row)| {
                let entry = row.entry(&self.scopes);
                match &entry.action {
                    EntryAction::Track(key @ PlaylistKey::Local(_), track) if entry.downloaded => {
                        Some((key.clone(), track.clone()))
                    }
                    _ => None,
                }
            }));
        }
        Ok(tracks)
    }
}

impl LibraryIndex {
    fn library_projection(
        &self,
        group: Option<&LibraryGroup>,
    ) -> rusqlite::Result<LibraryProjection> {
        LibraryProjection::new(
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, row)| group.is_none_or(|group| row.in_group(group)))
                .map(|(index, row)| {
                    let members = row.members.iter().map(|member| {
                        let entry = member.entry();
                        let (provider, profile, entry_id) = key_fields(&entry.key);
                        ProjectionMember {
                            provider,
                            profile,
                            entry_id,
                            tokens: &entry.tokens,
                            title_sort: &entry.title_sort,
                            artist_sort: &entry.subtitle_sort,
                            album_sort: &entry.album_sort,
                            downloaded: member.downloaded(),
                            selectable: member.selectable,
                        }
                    });
                    (index, row.added, row.downloaded, members)
                }),
        )
    }
    #[cfg(test)]
    pub(crate) fn build(
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
    ) -> Self {
        Self::build_with_changes(batches, matches, &BTreeMap::new())
    }

    pub(crate) fn build_with_changes(
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
        changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
    ) -> Self {
        Self::build_filtered(batches, matches, changes, |_| true)
    }

    fn build_filtered(
        batches: impl IntoIterator<Item = Arc<[Entry]>>,
        matches: &MatchLinks,
        changes: &BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
        include: impl Fn(&Entry) -> bool,
    ) -> Self {
        let mut members = Vec::new();
        let mut keys = HashSet::new();
        for batch in batches {
            for (index, entry) in batch.iter().enumerate() {
                if !keys.insert(entry.key.clone()) {
                    continue;
                }
                let (batch, index) = match changes.get(&entry.key) {
                    Some(None) => continue,
                    // Keep the server's metadata/date for a track already present.
                    Some(Some(replacement)) if entry.key.0 == Scope::Local => {
                        (replacement.clone(), 0)
                    }
                    _ => (batch.clone(), index),
                };
                if include(&batch[index]) {
                    members.push(Member {
                        batch,
                        index,
                        cached: false,
                        selectable: true,
                        offline: None,
                    });
                }
            }
        }
        for (key, entries) in changes {
            if !keys.contains(key)
                && let Some(entries) = entries
                && include(&entries[0])
            {
                members.push(Member {
                    batch: entries.clone(),
                    index: 0,
                    cached: false,
                    selectable: true,
                    offline: None,
                });
            }
        }
        let matching = matches.groups(members.iter().map(|member| {
            let entry = member.entry();
            (entry.object(), entry.identity())
        }));
        let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (group, member) in matching.into_iter().zip(members) {
            let version = match &member.entry().action {
                EntryAction::Track(_, track) => {
                    crate::music::identity::version_markers(&track.title)
                }
                EntryAction::Object { object, .. } if object.kind == ObjectKind::Album => {
                    crate::music::identity::version_markers(&member.entry().title)
                }
                _ => Default::default(),
            };
            groups.entry((group, version)).or_default().push(member);
        }
        let rows = groups
            .into_values()
            .map(|members| LibraryRow {
                downloaded: members.iter().any(Member::downloaded),
                added: members
                    .iter()
                    .filter_map(|member| member.entry().added)
                    .min(),
                members,
            })
            .collect();
        Self { rows }
    }

    pub(crate) fn apply_downloads(&mut self, cache: &HashSet<LikeIdentity>) {
        for row in &mut self.rows {
            for member in &mut row.members {
                member.cached = !cache.is_empty()
                    && member
                        .entry()
                        .identity()
                        .is_some_and(|identity| cache.contains(&identity));
            }
            row.downloaded = row.members.iter().any(Member::downloaded);
        }
    }

    #[cfg(test)]
    pub(crate) fn project(
        &self,
        scopes: &[Scope],
        group: Option<&LibraryGroup>,
        query: &str,
        downloaded: bool,
        sort: LibrarySort,
    ) -> LibraryResults {
        let query = normalized(query);
        let words: Vec<_> = query.split_whitespace().collect();
        let mut result = LibraryResults::default();
        let mut providers = std::collections::HashSet::new();
        for (index, row) in self.rows.iter().enumerate() {
            if downloaded && !row.downloaded {
                continue;
            }
            if !words
                .iter()
                .all(|word| row.entries().any(|entry| entry.matches_word(word)))
            {
                continue;
            }
            if group.is_some_and(|group| !row.in_group(group)) {
                continue;
            }
            result.unfiltered += 1;
            for source in row.scopes() {
                *result.scope_counts.entry(source.clone()).or_default() += 1;
            }
            if !scopes.is_empty() && !row.scopes().any(|source| scopes.contains(source)) {
                continue;
            }
            result.visible.push(index);
            result.downloaded += usize::from(row.downloaded);
            providers.extend(row.scopes().filter_map(Scope::provider));
            result.first_added = result.first_added.into_iter().chain(row.added).min();
        }
        result.visible_providers = providers.len();
        result.visible.sort_by(|&a, &b| {
            let left = &self.rows[a];
            let right = &self.rows[b];
            let a = left.entry(scopes);
            let b = right.entry(scopes);
            let order = match sort {
                LibrarySort::Recent => right.added.cmp(&left.added),
                LibrarySort::Title => std::cmp::Ordering::Equal,
                LibrarySort::Artist => a.subtitle_sort.cmp(&b.subtitle_sort),
                LibrarySort::Album => a.album_sort.cmp(&b.album_sort),
            };
            order.then_with(|| a.title_sort.cmp(&b.title_sort))
        });
        result
    }
}
