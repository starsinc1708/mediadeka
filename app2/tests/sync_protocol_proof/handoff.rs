#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Entry {
    occurrence: u64,
    recording_version: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Checkpoint {
    profile: &'static str,
    owner: &'static str,
    session: u64,
    sequence: u64,
    queue_revision: u64,
    queue: &'static [Entry],
    active: Entry,
    position_ms: u32,
}

#[derive(Clone, Copy)]
struct Confirmation {
    checkpoint: Checkpoint,
    receiver_revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refused {
    StaleConfirmation,
    SourceUnavailable,
    SenderNotReleased,
}

struct Receiver {
    profile: &'static str,
    offered_session: (&'static str, u64),
    checkpoint: Option<Checkpoint>,
    revision: u64,
    queue: &'static [Entry],
    started: Option<(Entry, u32)>,
}

impl Receiver {
    fn stage(&mut self, next: Checkpoint) -> bool {
        if next.profile != self.profile
            || (next.owner, next.session) != self.offered_session
            || self.started.is_some()
            || next.sequence == 0
            || next
                .queue
                .iter()
                .filter(|entry| entry.occurrence == next.active.occurrence)
                .copied()
                .ne(std::iter::once(next.active))
            || self.checkpoint.is_some_and(|known| {
                next.sequence <= known.sequence
                    || next.queue_revision < known.queue_revision
                    || (next.queue_revision == known.queue_revision && next.queue != known.queue)
            })
        {
            return false;
        }
        self.checkpoint = Some(next);
        true
    }

    fn confirm(
        &mut self,
        confirmation: Confirmation,
        resolved_recording_version: Option<&str>,
        release: Option<Checkpoint>,
    ) -> Result<(), Refused> {
        let checkpoint = confirmation.checkpoint;
        if self.checkpoint != Some(checkpoint) || confirmation.receiver_revision != self.revision {
            return Err(Refused::StaleConfirmation);
        }
        if resolved_recording_version != Some(checkpoint.active.recording_version) {
            return Err(Refused::SourceUnavailable);
        }
        if release != Some(checkpoint) {
            return Err(Refused::SenderNotReleased);
        }
        self.checkpoint = None;
        self.queue = checkpoint.queue;
        self.started = Some((checkpoint.active, checkpoint.position_ms));
        Ok(())
    }
}

const SINGLE: Entry = Entry {
    occurrence: 1,
    recording_version: "studio-explicit",
};
const REPEAT: Entry = Entry {
    occurrence: 2,
    ..SINGLE
};
const ORIGINAL: [Entry; 1] = [Entry {
    occurrence: 4,
    recording_version: "unrelated",
}];
const INCOMING: [Entry; 2] = [SINGLE, REPEAT];

fn fixture() -> (Receiver, Checkpoint) {
    (
        Receiver {
            profile: "fixture-profile",
            offered_session: ("sender-A", 42),
            checkpoint: None,
            revision: 1,
            queue: &ORIGINAL,
            started: None,
        },
        Checkpoint {
            profile: "fixture-profile",
            owner: "sender-A",
            session: 42,
            sequence: 2,
            queue_revision: 10,
            queue: &INCOMING,
            active: REPEAT,
            position_ms: 30_000,
        },
    )
}

#[test]
fn quiet_reconnect_orders_checkpoints_by_owner_and_sequence_not_playhead() {
    let (mut receiver, current) = fixture();
    assert!(receiver.stage(current));
    assert!(!receiver.stage(current));
    assert!(!receiver.stage(Checkpoint {
        sequence: 1,
        position_ms: 99_000,
        ..current
    }));
    assert!(!receiver.stage(Checkpoint {
        sequence: 3,
        queue_revision: 9,
        ..current
    }));
    assert!(!receiver.stage(Checkpoint {
        sequence: 3,
        queue: &[SINGLE],
        active: SINGLE,
        ..current
    }));
    assert!(!receiver.stage(Checkpoint {
        sequence: 3,
        active: Entry {
            recording_version: "studio-clean",
            ..REPEAT
        },
        ..current
    }));
    let backward_seek = Checkpoint {
        sequence: 3,
        position_ms: 12_000,
        ..current
    };
    for wrong_owner in [
        Checkpoint {
            profile: "other-profile",
            ..backward_seek
        },
        Checkpoint {
            owner: "sender-C",
            ..backward_seek
        },
        Checkpoint {
            session: 41,
            ..backward_seek
        },
    ] {
        assert!(!receiver.stage(wrong_owner));
    }
    assert!(receiver.stage(backward_seek));
    assert_eq!(receiver.checkpoint, Some(backward_seek));
    assert_eq!(receiver.queue, &ORIGINAL);
    assert_eq!(receiver.started, None);
}

#[test]
fn explicit_handoff_keeps_local_queue_until_source_and_sender_are_confirmed() {
    let (mut receiver, checkpoint) = fixture();
    assert!(receiver.stage(checkpoint));
    let stale = Confirmation {
        checkpoint,
        receiver_revision: receiver.revision,
    };
    receiver.revision += 1;
    assert_eq!(
        receiver.confirm(stale, Some("studio-explicit"), Some(checkpoint)),
        Err(Refused::StaleConfirmation)
    );
    let reviewed = Confirmation {
        receiver_revision: receiver.revision,
        ..stale
    };
    for source in [None, Some("studio-clean")] {
        assert_eq!(
            receiver.confirm(reviewed, source, Some(checkpoint)),
            Err(Refused::SourceUnavailable)
        );
    }
    assert_eq!(
        receiver.confirm(reviewed, Some("studio-explicit"), None),
        Err(Refused::SenderNotReleased)
    );
    let next = Checkpoint {
        sequence: 3,
        ..checkpoint
    };
    assert!(receiver.stage(next));
    assert_eq!(
        receiver.confirm(reviewed, Some("studio-explicit"), Some(checkpoint)),
        Err(Refused::StaleConfirmation)
    );
    let reviewed_next = Confirmation {
        checkpoint: next,
        ..reviewed
    };
    assert_eq!(
        receiver.confirm(reviewed_next, Some("studio-explicit"), Some(checkpoint)),
        Err(Refused::SenderNotReleased)
    );
    assert_eq!(receiver.queue, &ORIGINAL);
    assert_eq!(receiver.started, None);
    assert_eq!(
        receiver.confirm(reviewed_next, Some("studio-explicit"), Some(next)),
        Ok(())
    );
    assert_eq!(receiver.queue, &INCOMING);
    assert_eq!(receiver.started, Some((REPEAT, next.position_ms)));
    assert_eq!(
        receiver.confirm(reviewed_next, Some("studio-explicit"), Some(next)),
        Err(Refused::StaleConfirmation)
    );
    assert!(!receiver.stage(next));
}
