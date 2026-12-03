mod access;
pub(crate) mod catalog;
pub(crate) mod executor;
mod timeline;
pub(crate) mod transport;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

pub(crate) use access::{InviteDigest, InviteId, IssuedInvite, MemberId, Welcome};
pub(crate) use timeline::{ClockSample, Timeline};

use access::Invites;

pub(crate) const MAX_QUEUE_ENTRIES: usize = 100;
pub(crate) const MAX_GUESTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LibraryId(pub(crate) [u8; 32]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SongId(String);

impl SongId {
    pub(crate) fn new(value: String) -> Result<Self, RoomError> {
        let valid = !value.is_empty()
            && value.len() <= 128
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        if valid {
            Ok(Self(value))
        } else {
            Err(RoomError::InvalidSongId)
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EntryId(pub(crate) u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueueItem {
    pub(crate) id: EntryId,
    pub(crate) song: SongId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) revision: u64,
    pub(crate) generation: u64,
    pub(crate) queue: Vec<QueueItem>,
    pub(crate) timeline: Timeline,
}

impl Snapshot {
    fn empty() -> Self {
        Self {
            revision: 0,
            generation: 0,
            queue: Vec::new(),
            timeline: Timeline::Idle,
        }
    }

    fn index(&self, id: EntryId) -> Option<usize> {
        self.queue.iter().position(|item| item.id == id)
    }

    fn upcoming_start(&self) -> usize {
        self.timeline
            .entry()
            .and_then(|entry| self.index(entry))
            .map_or(0, |index| index + 1)
    }

    pub(crate) fn next(&self) -> Option<EntryId> {
        self.queue.get(self.upcoming_start()).map(|item| item.id)
    }

    fn validate(&self) -> Result<(), RoomError> {
        if self.queue.len() > MAX_QUEUE_ENTRIES
            || (self.revision == 0 && !self.queue.is_empty())
            || self.generation > self.revision
            || self
                .timeline
                .entry()
                .is_some_and(|entry| self.generation == 0 || self.index(entry).is_none())
        {
            return Err(RoomError::InvalidSnapshot);
        }
        let mut ids = BTreeSet::new();
        if self
            .queue
            .iter()
            .any(|item| item.id.0 == 0 || !ids.insert(item.id))
        {
            return Err(RoomError::InvalidSnapshot);
        }
        Ok(())
    }
}

pub(crate) enum QueueEdit {
    Append(Vec<SongId>),
    InsertNext(Vec<SongId>),
    Remove(EntryId),
    MoveBefore {
        entry: EntryId,
        before: Option<EntryId>,
    },
    ClearUpcoming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomError {
    Closed,
    JoinDenied,
    InviteLimit,
    InvalidSongId,
    QueueFull,
    StaleRevision,
    UnknownEntry,
    NotUpcoming,
    InvalidSnapshot,
    CounterExhausted,
}

pub(crate) struct Room {
    library: LibraryId,
    invites: Invites,
    members: BTreeSet<MemberId>,
    snapshot: Option<Snapshot>,
    last_entry: u64,
}

impl Room {
    pub(crate) fn new(library: LibraryId) -> Self {
        Self {
            library,
            invites: Invites::default(),
            members: BTreeSet::new(),
            snapshot: Some(Snapshot::empty()),
            last_entry: 0,
        }
    }

    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    pub(crate) fn members(&self) -> impl Iterator<Item = MemberId> + '_ {
        self.members.iter().copied()
    }

    #[cfg(test)]
    pub(crate) fn member_snapshot(&self, member: MemberId) -> Option<&Snapshot> {
        if self.members.contains(&member) {
            self.snapshot()
        } else {
            None
        }
    }

    pub(crate) fn issue_invite(
        &mut self,
        now_ms: u64,
        digest: InviteDigest,
    ) -> Result<IssuedInvite, RoomError> {
        self.snapshot().ok_or(RoomError::Closed)?;
        self.invites.issue(now_ms, digest)
    }

    pub(crate) fn revoke_invite(&mut self, invite: InviteId) -> bool {
        self.invites.revoke(invite)
    }

    pub(crate) fn join(
        &mut self,
        member: MemberId,
        library: LibraryId,
        invite: InviteId,
        now_ms: u64,
        verify: impl FnOnce(&InviteDigest) -> bool,
    ) -> Result<Welcome, RoomError> {
        let snapshot = self.snapshot.as_ref().ok_or(RoomError::JoinDenied)?;
        if library != self.library
            || self.members.len() >= MAX_GUESTS
            || self.members.contains(&member)
            || !self.invites.redeem(invite, now_ms, verify)
        {
            return Err(RoomError::JoinDenied);
        }
        self.members.insert(member);
        Ok(Welcome {
            library: self.library,
            snapshot: snapshot.clone(),
        })
    }

    pub(crate) fn remove_member(&mut self, member: MemberId) -> bool {
        self.members.remove(&member)
    }

    pub(crate) fn close(&mut self) {
        self.invites.clear();
        self.members.clear();
        self.snapshot = None;
    }

    pub(crate) fn edit_queue(&mut self, expected: u64, edit: QueueEdit) -> Result<bool, RoomError> {
        let snapshot = self.snapshot.as_mut().ok_or(RoomError::Closed)?;
        let revision = next_revision(snapshot, expected)?;
        let upcoming = snapshot.upcoming_start();
        let add_at = if matches!(&edit, QueueEdit::InsertNext(_)) {
            upcoming
        } else {
            snapshot.queue.len()
        };
        let changed = match edit {
            QueueEdit::Append(songs) | QueueEdit::InsertNext(songs) if songs.is_empty() => false,
            QueueEdit::Append(songs) | QueueEdit::InsertNext(songs) => {
                if songs.len() > MAX_QUEUE_ENTRIES - snapshot.queue.len() {
                    return Err(RoomError::QueueFull);
                }
                let last_entry = self
                    .last_entry
                    .checked_add(songs.len() as u64)
                    .ok_or(RoomError::CounterExhausted)?;
                let ids = (self.last_entry + 1)..=last_entry;
                snapshot.queue.splice(
                    add_at..add_at,
                    ids.zip(songs).map(|(id, song)| QueueItem {
                        id: EntryId(id),
                        song,
                    }),
                );
                self.last_entry = last_entry;
                true
            }
            QueueEdit::Remove(entry) => {
                let index = upcoming_index(snapshot, upcoming, entry)?;
                snapshot.queue.remove(index);
                true
            }
            QueueEdit::MoveBefore { entry, before } => {
                let from = upcoming_index(snapshot, upcoming, entry)?;
                let to = before
                    .map(|entry| upcoming_index(snapshot, upcoming, entry))
                    .transpose()?
                    .unwrap_or(snapshot.queue.len());
                if from < to.saturating_sub(1) {
                    snapshot.queue[from..to].rotate_left(1);
                    true
                } else if from > to {
                    snapshot.queue[to..=from].rotate_right(1);
                    true
                } else {
                    false
                }
            }
            QueueEdit::ClearUpcoming => {
                let changed = upcoming < snapshot.queue.len();
                snapshot.queue.truncate(upcoming);
                changed
            }
        };
        if changed {
            snapshot.revision = revision;
        }
        Ok(changed)
    }

    pub(crate) fn set_timeline(
        &mut self,
        expected: u64,
        timeline: Timeline,
    ) -> Result<bool, RoomError> {
        let snapshot = self.snapshot.as_mut().ok_or(RoomError::Closed)?;
        let revision = next_revision(snapshot, expected)?;
        if timeline
            .entry()
            .is_some_and(|entry| snapshot.index(entry).is_none())
        {
            return Err(RoomError::UnknownEntry);
        }
        if snapshot.timeline == timeline {
            return Ok(false);
        }
        snapshot.generation = revision;
        snapshot.revision = revision;
        snapshot.timeline = timeline;
        Ok(true)
    }

    pub(crate) fn finish(&mut self, generation: u64) -> Result<bool, RoomError> {
        let snapshot = self.snapshot().ok_or(RoomError::Closed)?;
        if generation != snapshot.generation
            || !matches!(snapshot.timeline, Timeline::Playing { .. })
        {
            return Ok(false);
        }
        let timeline = match snapshot.next() {
            Some(entry) => Timeline::Paused {
                entry,
                position_ms: 0,
            },
            None => Timeline::Idle,
        };
        self.set_timeline(snapshot.revision, timeline)
    }
}

fn next_revision(snapshot: &Snapshot, expected: u64) -> Result<u64, RoomError> {
    if expected != snapshot.revision {
        return Err(RoomError::StaleRevision);
    }
    expected.checked_add(1).ok_or(RoomError::CounterExhausted)
}

fn upcoming_index(snapshot: &Snapshot, start: usize, entry: EntryId) -> Result<usize, RoomError> {
    let index = snapshot.index(entry).ok_or(RoomError::UnknownEntry)?;
    if index < start {
        return Err(RoomError::NotUpcoming);
    }
    Ok(index)
}

pub(crate) struct Follower {
    snapshot: Snapshot,
}

impl Follower {
    pub(crate) fn new(snapshot: Snapshot) -> Result<Self, RoomError> {
        snapshot.validate()?;
        Ok(Self { snapshot })
    }

    pub(crate) fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub(crate) fn apply(&mut self, snapshot: Snapshot) -> Result<bool, RoomError> {
        if snapshot.revision <= self.snapshot.revision {
            return Ok(false);
        }
        snapshot.validate()?;
        let valid_generation = if snapshot.generation == self.snapshot.generation {
            snapshot.timeline == self.snapshot.timeline
        } else {
            snapshot.generation > self.snapshot.revision
        };
        if !valid_generation {
            return Err(RoomError::InvalidSnapshot);
        }
        self.snapshot = snapshot;
        Ok(true)
    }
}
