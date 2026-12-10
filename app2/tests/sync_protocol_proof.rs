use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Stamp {
    lamport: u32,
    author: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Change {
    Rules(&'static str),
    Remove,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Op {
    id: &'static str,
    scope: &'static str,
    sequence: u32,
    stamp: Stamp,
    change: Change,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
    Applied,
    StaleChange,
    Duplicate,
    Conflict,
    Gap,
    ReviewRequired,
    WrongScope,
}

struct Projection {
    scope: &'static str,
    row: Option<(Stamp, Change)>,
    cursors: BTreeMap<&'static str, u32>,
    receipts: BTreeMap<&'static str, Op>,
}

impl Projection {
    fn new(scope: &'static str) -> Self {
        Self {
            scope,
            row: None,
            cursors: BTreeMap::new(),
            receipts: BTreeMap::new(),
        }
    }

    fn cursor(&self, author: &'static str) -> u32 {
        self.cursors.get(author).copied().unwrap_or_default()
    }

    fn project(&mut self, op: Op, reviewed: bool) -> Outcome {
        if op.scope != self.scope {
            return Outcome::WrongScope;
        }
        if let Some(known) = self.receipts.get(op.id) {
            return if *known == op {
                Outcome::Duplicate
            } else {
                Outcome::Conflict
            };
        }
        let author = op.stamp.author;
        match self.cursor(author).checked_add(1) {
            Some(next) if next == op.sequence => {}
            Some(next) if op.sequence > next => return Outcome::Gap,
            _ => return Outcome::Conflict,
        }
        let changes = self.row.is_none_or(|(stamp, _)| op.stamp > stamp);
        if changes && op.change == Change::Remove && !reviewed {
            return Outcome::ReviewRequired;
        }
        if changes {
            self.row = Some((op.stamp, op.change));
        }
        self.receipts.insert(op.id, op);
        self.cursors.insert(author, op.sequence);
        if changes {
            Outcome::Applied
        } else {
            Outcome::StaleChange
        }
    }
}

fn operation(
    author: &'static str,
    sequence: u32,
    lamport: u32,
    id: &'static str,
    change: Change,
) -> Op {
    Op {
        id,
        scope: "fixture-space",
        sequence,
        stamp: Stamp { author, lamport },
        change,
    }
}

#[test]
fn a_gap_or_unreviewed_removal_does_not_consume_the_following_operations() {
    let mut device = Projection::new("fixture-space");
    let create = operation("A", 1, 1, "A1", Change::Rules("genre=ambient"));
    let edit = operation("A", 2, 2, "A2", Change::Rules("genre=jazz"));
    let remove = operation("A", 3, 5, "A3", Change::Remove);
    let delayed = operation("B", 1, 4, "B1", Change::Rules("genre=classical"));
    let next = operation("A", 4, 6, "A4", Change::Rules("genre=folk"));

    assert_eq!(device.project(create, false), Outcome::Applied);
    assert_eq!(device.project(remove, true), Outcome::Gap);
    assert_eq!(device.cursor("A"), 1);
    assert_eq!(device.project(edit, false), Outcome::Applied);
    assert_eq!(device.project(remove, false), Outcome::ReviewRequired);
    assert_eq!(device.project(next, false), Outcome::Gap);
    assert_eq!(device.cursor("A"), 2);
    assert_eq!(device.row, Some((edit.stamp, edit.change)));

    assert_eq!(device.project(remove, true), Outcome::Applied);
    assert_eq!(device.project(delayed, false), Outcome::StaleChange);
    assert_eq!(device.cursor("B"), 1);
    assert_eq!(device.row, Some((remove.stamp, Change::Remove)));
    assert_eq!(device.project(remove, false), Outcome::Duplicate);
    assert_eq!(device.project(next, false), Outcome::Applied);
    assert_eq!(device.row, Some((next.stamp, next.change)));
}

#[test]
fn reordered_authors_converge_without_accepting_reused_sequencing_or_receipts() {
    let a = operation("A", 1, 2, "A1", Change::Rules("genre=ambient"));
    let b = operation("B", 1, 2, "B1", Change::Rules("genre=jazz"));
    let mut rows = Vec::new();
    for order in [[a, b], [b, a]] {
        let mut replica = Projection::new("fixture-space");
        assert_eq!(
            replica.project(
                Op {
                    scope: "another-space",
                    ..b
                },
                false
            ),
            Outcome::WrongScope
        );
        assert_eq!(replica.cursor("B"), 0);
        for op in order {
            assert!(matches!(
                replica.project(op, false),
                Outcome::Applied | Outcome::StaleChange
            ));
        }
        assert_eq!(replica.project(b, false), Outcome::Duplicate);
        assert_eq!(
            replica.project(
                Op {
                    change: Change::Remove,
                    ..b
                },
                true
            ),
            Outcome::Conflict
        );
        assert_eq!(
            replica.project(
                Op {
                    id: "other-receipt",
                    ..b
                },
                false
            ),
            Outcome::Conflict
        );
        assert_eq!(
            replica.project(Op { sequence: 2, ..b }, false),
            Outcome::Conflict
        );
        assert_eq!(replica.cursor("B"), 1);
        assert_eq!(replica.receipts.len(), 2);
        rows.push(replica.row);
    }
    assert_eq!(rows, [Some((b.stamp, b.change)); 2]);
}

#[path = "sync_protocol_proof/handoff.rs"]
mod handoff;

#[path = "sync_protocol_proof/admission.rs"]
mod admission;
