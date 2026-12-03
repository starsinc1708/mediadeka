use std::sync::{Arc, Barrier, Mutex};
use std::thread;

use super::*;

const LIBRARY: LibraryId = LibraryId([1; 32]);
const OTHER_LIBRARY: LibraryId = LibraryId([2; 32]);

fn song(id: &str) -> SongId {
    SongId::new(id.to_owned()).unwrap()
}

fn queue(room: &Room) -> Vec<(EntryId, &str)> {
    room.snapshot()
        .unwrap()
        .queue
        .iter()
        .map(|item| (item.id, item.song.as_str()))
        .collect()
}

fn verify(digest: &InviteDigest) -> bool {
    digest.0 == [3; 32]
}

fn invite(room: &mut Room, now_ms: u64) -> IssuedInvite {
    room.issue_invite(now_ms, InviteDigest([3; 32])).unwrap()
}

#[test]
fn joins_require_a_fresh_invite_and_do_not_consume_it_on_failed_verification() {
    let mut room = Room::new(LIBRARY);
    let invite_id = invite(&mut room, 10).id;
    let guest = MemberId(1);
    assert!(room.member_snapshot(guest).is_none());
    assert_eq!(
        room.join(guest, OTHER_LIBRARY, invite_id, 11, verify).err(),
        Some(RoomError::JoinDenied)
    );
    assert_eq!(
        room.join(guest, LIBRARY, invite_id, 11, |_| false).err(),
        Some(RoomError::JoinDenied)
    );
    let welcome = room.join(guest, LIBRARY, invite_id, 11, verify).unwrap();
    assert!(welcome.library == LIBRARY);
    assert_eq!(room.member_snapshot(guest), Some(&welcome.snapshot));
    assert_eq!(room.members().collect::<Vec<_>>(), vec![guest]);
    assert!(room.remove_member(guest));
    assert!(room.member_snapshot(guest).is_none());
    assert_eq!(
        room.join(MemberId(2), LIBRARY, invite_id, 12, verify).err(),
        Some(RoomError::JoinDenied)
    );
}

#[test]
fn expired_revoked_and_closed_invites_cannot_reveal_the_queue() {
    let mut room = Room::new(LIBRARY);
    let expired = invite(&mut room, 10);
    let revoked = invite(&mut room, 10);
    let pending = invite(&mut room, 10);
    let guest = MemberId(1);
    assert!(room.revoke_invite(revoked.id));
    assert_eq!(
        room.join(guest, LIBRARY, expired.id, expired.expires_at_ms, verify)
            .err(),
        Some(RoomError::JoinDenied)
    );
    assert_eq!(
        room.join(guest, LIBRARY, revoked.id, 12, verify).err(),
        Some(RoomError::JoinDenied)
    );
    assert!(room.member_snapshot(guest).is_none());
    assert!(room.join(guest, LIBRARY, pending.id, 12, verify).is_ok());
    let outstanding = invite(&mut room, 13).id;
    room.close();
    assert!(room.members().next().is_none());
    assert!(room.member_snapshot(guest).is_none());
    assert!(room.snapshot().is_none());
    assert_eq!(
        room.join(MemberId(2), LIBRARY, outstanding, 14, verify)
            .err(),
        Some(RoomError::JoinDenied)
    );
    assert_eq!(
        room.issue_invite(14, InviteDigest([3; 32])).err(),
        Some(RoomError::Closed)
    );
}

#[test]
fn simultaneous_joins_have_one_winner_at_the_serialized_actor_boundary() {
    let mut room = Room::new(LIBRARY);
    let invite_id = invite(&mut room, 10).id;
    let room = Arc::new(Mutex::new(room));
    let start = Arc::new(Barrier::new(2));
    let workers = [MemberId(1), MemberId(2)].map(|member| {
        let room = Arc::clone(&room);
        let start = Arc::clone(&start);
        thread::spawn(move || {
            start.wait();
            room.lock()
                .unwrap()
                .join(member, LIBRARY, invite_id, 12, verify)
                .is_ok()
        })
    });
    let [first, second] = workers.map(|worker| worker.join().unwrap());
    assert_ne!(first, second);
    assert_eq!(room.lock().unwrap().members().count(), 1);
}

#[test]
fn admission_limits_keep_existing_members_and_unredeemed_invites() {
    let mut room = Room::new(LIBRARY);
    for member in 1..=MAX_GUESTS as u64 {
        let issued = invite(&mut room, 10);
        assert!(
            room.join(MemberId(member), LIBRARY, issued.id, 11, verify)
                .is_ok()
        );
    }
    let extra = invite(&mut room, 12);
    let guest = MemberId(1 + MAX_GUESTS as u64);
    assert_eq!(
        room.join(guest, LIBRARY, extra.id, 13, verify).err(),
        Some(RoomError::JoinDenied)
    );
    assert!(room.remove_member(MemberId(1)));
    assert!(room.join(guest, LIBRARY, extra.id, 14, verify).is_ok());

    let issued: Vec<_> = (0..16).map(|_| invite(&mut room, 20)).collect();
    assert_eq!(
        room.issue_invite(21, InviteDigest([3; 32])).err(),
        Some(RoomError::InviteLimit)
    );
    let renewed = invite(&mut room, issued[0].expires_at_ms);
    assert!(renewed.id > issued[15].id);
}

#[test]
fn queue_edits_keep_occurrences_and_playback_generation_separate() {
    let mut room = Room::new(LIBRARY);
    assert_eq!(
        room.edit_queue(
            0,
            QueueEdit::Append(vec![song("repeat"), song("repeat"), song("last")])
        ),
        Ok(true)
    );
    assert_eq!(
        queue(&room),
        vec![
            (EntryId(1), "repeat"),
            (EntryId(2), "repeat"),
            (EntryId(3), "last")
        ]
    );

    let first = Timeline::Playing {
        entry: EntryId(1),
        position_ms: 0,
        effective_at_ms: 10,
    };
    assert_eq!(room.set_timeline(1, first), Ok(true));
    assert_eq!(
        room.edit_queue(2, QueueEdit::Remove(EntryId(1))),
        Err(RoomError::NotUpcoming)
    );
    let move_last = QueueEdit::MoveBefore {
        entry: EntryId(3),
        before: Some(EntryId(2)),
    };
    assert_eq!(room.edit_queue(2, move_last), Ok(true));
    assert_eq!(
        room.edit_queue(2, QueueEdit::ClearUpcoming),
        Err(RoomError::StaleRevision)
    );
    assert_eq!(
        queue(&room),
        vec![
            (EntryId(1), "repeat"),
            (EntryId(3), "last"),
            (EntryId(2), "repeat")
        ]
    );
    assert_eq!(room.snapshot().unwrap().generation, 2);

    assert_eq!(room.finish(2), Ok(true));
    assert_eq!(room.finish(2), Ok(false));
    for entry in [EntryId(3), EntryId(2)] {
        let snapshot = room.snapshot().unwrap();
        assert_eq!(
            snapshot.timeline,
            Timeline::Paused {
                entry,
                position_ms: 0,
            }
        );
        let revision = snapshot.revision;
        assert_eq!(room.finish(snapshot.generation), Ok(false));
        let playing = Timeline::Playing {
            entry,
            position_ms: 0,
            effective_at_ms: 100,
        };
        assert_eq!(room.set_timeline(revision, playing), Ok(true));
        assert_eq!(room.finish(revision + 1), Ok(true));
    }
    assert_eq!(room.snapshot().unwrap().timeline, Timeline::Idle);
    let move_first_to_end = QueueEdit::MoveBefore {
        entry: EntryId(1),
        before: None,
    };
    let revision = room.snapshot().unwrap().revision;
    assert_eq!(room.edit_queue(revision, move_first_to_end), Ok(true));
    assert_eq!(
        room.edit_queue(revision + 1, QueueEdit::Remove(EntryId(3))),
        Ok(true)
    );
    assert_eq!(
        queue(&room),
        vec![(EntryId(2), "repeat"), (EntryId(1), "repeat")]
    );
    let snapshot = room.snapshot().unwrap();
    let revision = snapshot.revision;
    assert_eq!(
        room.set_timeline(
            revision,
            Timeline::Paused {
                entry: EntryId(2),
                position_ms: 0
            },
        ),
        Ok(true)
    );
    assert_eq!(
        room.edit_queue(
            revision + 1,
            QueueEdit::InsertNext(vec![song("queued-next")])
        ),
        Ok(true)
    );
    assert_eq!(room.snapshot().unwrap().next(), Some(EntryId(4)));
    assert_eq!(
        queue(&room),
        vec![
            (EntryId(2), "repeat"),
            (EntryId(4), "queued-next"),
            (EntryId(1), "repeat")
        ]
    );
}

#[test]
fn invalid_catalog_keys_and_oversized_edits_leave_the_snapshot_intact() {
    assert_eq!(
        SongId::new("https://server.example/rest".into()),
        Err(RoomError::InvalidSongId)
    );
    assert_eq!(SongId::new("x".repeat(129)), Err(RoomError::InvalidSongId));
    let mut room = Room::new(LIBRARY);
    let original = room.snapshot().unwrap().clone();
    let tracks = vec![song("id"); MAX_QUEUE_ENTRIES + 1];
    assert_eq!(
        room.edit_queue(0, QueueEdit::Append(tracks)),
        Err(RoomError::QueueFull)
    );
    assert_eq!(
        room.set_timeline(
            0,
            Timeline::Paused {
                entry: EntryId(1),
                position_ms: 10
            }
        ),
        Err(RoomError::UnknownEntry)
    );
    assert_eq!(room.snapshot(), Some(&original));
    assert_eq!(
        room.edit_queue(0, QueueEdit::Append(vec![song("id")])),
        Ok(true)
    );
    assert_eq!(queue(&room), vec![(EntryId(1), "id")]);
}

#[test]
fn late_join_and_scrubbing_use_the_latest_host_anchor() {
    let mut room = Room::new(LIBRARY);
    room.edit_queue(0, QueueEdit::Append(vec![song("track")]))
        .unwrap();
    let playing = Timeline::Playing {
        entry: EntryId(1),
        position_ms: 9_000,
        effective_at_ms: 10_000,
    };
    room.set_timeline(1, playing).unwrap();
    assert_eq!(playing.position_at(9_800), Some(9_000));
    let issued = invite(&mut room, 10_000);
    let welcome = room
        .join(MemberId(1), LIBRARY, issued.id, 12_500, verify)
        .unwrap();
    let mut guest = Follower::new(welcome.snapshot).unwrap();
    let clock = ClockSample::measure(21_000, 12_100, 12_110, 21_210).unwrap();
    assert_eq!(clock.round_trip_ms(), 200);
    let host_tick = clock.host_tick(21_500).unwrap();
    assert_eq!(
        guest.snapshot().timeline.position_at(host_tick),
        Some(11_500)
    );
    let previous = guest.snapshot().clone();

    let paused = Timeline::Paused {
        entry: EntryId(1),
        position_ms: 3_000,
    };
    room.set_timeline(2, paused).unwrap();
    assert_eq!(guest.apply(room.snapshot().unwrap().clone()), Ok(true));
    assert_eq!(guest.snapshot().timeline.position_at(50_000), Some(3_000));
    assert_eq!(guest.apply(previous), Ok(false));
    let mut invalid = room.snapshot().unwrap().clone();
    invalid.revision += 1;
    invalid.timeline = playing;
    assert_eq!(guest.apply(invalid), Err(RoomError::InvalidSnapshot));
    room.edit_queue(3, QueueEdit::Append(vec![song("next")]))
        .unwrap();
    assert_eq!(guest.apply(room.snapshot().unwrap().clone()), Ok(true));
    let mut invalid = room.snapshot().unwrap().clone();
    invalid.revision = 5;
    invalid.generation = 4;
    invalid.timeline = playing;
    assert_eq!(guest.apply(invalid), Err(RoomError::InvalidSnapshot));
    assert_eq!(guest.snapshot().timeline, paused);
    assert_eq!(room.finish(2), Ok(false));
}

#[test]
fn clock_and_snapshot_validation_reject_inconsistent_inputs() {
    assert!(ClockSample::measure(10, 100, 102, 11).is_none());
    assert!(ClockSample::measure(10, 102, 100, 20).is_none());
    assert!(ClockSample::measure(10, 100, 101, 9).is_none());
    let ahead = ClockSample::measure(1, 21, 21, 1).unwrap();
    assert_eq!(ahead.round_trip_ms(), 0);
    assert_eq!(ahead.host_tick(15), Some(35));
    assert_eq!(ahead.host_tick(u64::MAX), None);

    let mut snapshot = Snapshot::empty();
    snapshot.revision = 1;
    let duplicate = QueueItem {
        id: EntryId(1),
        song: song("track"),
    };
    snapshot.queue = vec![duplicate.clone(), duplicate];
    assert_eq!(
        Follower::new(snapshot).err(),
        Some(RoomError::InvalidSnapshot)
    );
}
