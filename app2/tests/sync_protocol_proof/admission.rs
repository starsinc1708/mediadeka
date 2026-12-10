use super::{Change, Op, Outcome, Projection, operation};

#[derive(Clone, Copy)]
struct ReviewedRegistry {
    active: &'static [&'static str],
    revoked: &'static [&'static str],
}

fn apply_reviewed(
    projection: &mut Projection,
    registry: Option<ReviewedRegistry>,
    op: Op,
) -> Option<Outcome> {
    let registry = registry?;
    if !registry.active.contains(&op.stamp.author) || registry.revoked.contains(&op.stamp.author) {
        return None;
    }
    Some(projection.project(op, false))
}

#[derive(Clone, Copy)]
enum FixtureRule {
    Ambient,
    Jazz,
}

struct LocalFixture {
    rule: FixtureRule,
    local_path: &'static str,
    provider_credential: &'static str,
    target_credential: &'static str,
}

fn project_rules(local: &LocalFixture) -> Change {
    Change::Rules(match local.rule {
        FixtureRule::Ambient => "genre=ambient",
        FixtureRule::Jazz => "genre=jazz",
    })
}

#[test]
fn current_admission_and_narrow_projection_preserve_local_data_and_peer_progress() {
    let admitted = ReviewedRegistry {
        active: &["A", "B"],
        revoked: &[],
    };
    let updated = ReviewedRegistry {
        revoked: &["B"],
        ..admitted
    };
    let first = LocalFixture {
        rule: FixtureRule::Ambient,
        local_path: "fixture-local-path-a",
        provider_credential: "fixture-provider-a",
        target_credential: "fixture-target-a",
    };
    let second = LocalFixture {
        local_path: "fixture-local-path-b",
        provider_credential: "fixture-provider-b",
        target_credential: "fixture-target-b",
        ..first
    };
    assert_ne!(first.local_path, second.local_path);
    assert_ne!(first.provider_credential, second.provider_credential);
    assert_ne!(first.target_credential, second.target_credential);
    let create = operation("A", 1, 1, "A1", project_rules(&first));
    assert_eq!(create.change, Change::Rules("genre=ambient"));
    assert_eq!(create.change, project_rules(&second));
    let edit = operation(
        "A",
        2,
        3,
        "A2",
        project_rules(&LocalFixture {
            rule: FixtureRule::Jazz,
            ..second
        }),
    );
    assert_eq!(edit.change, Change::Rules("genre=jazz"));

    let mut device = Projection::new("fixture-space");
    assert_eq!(
        apply_reviewed(&mut device, Some(admitted), create),
        Some(Outcome::Applied)
    );
    let peer = operation("B", 1, 2, "B1", project_rules(&second));
    assert_eq!(
        apply_reviewed(&mut device, Some(admitted), peer),
        Some(Outcome::Applied)
    );
    let row_before = device.row;
    let cursors_before = device.cursors.clone();
    let receipts_before = device.receipts.clone();

    assert_eq!(apply_reviewed(&mut device, None, edit), None);
    assert_eq!(
        apply_reviewed(
            &mut device,
            Some(updated),
            operation("C", 1, 4, "C1", Change::Rules("genre=folk")),
        ),
        None
    );
    assert_eq!(
        apply_reviewed(
            &mut device,
            Some(updated),
            operation("B", 2, 4, "B2", Change::Rules("genre=folk")),
        ),
        None
    );
    assert_eq!(
        apply_reviewed(
            &mut device,
            Some(updated),
            Op {
                scope: "another-space",
                ..edit
            },
        ),
        Some(Outcome::WrongScope)
    );
    assert_eq!(device.row, row_before);
    assert_eq!(device.cursors, cursors_before);
    assert_eq!(device.receipts, receipts_before);

    assert_eq!(
        apply_reviewed(&mut device, Some(updated), edit),
        Some(Outcome::Applied)
    );
    assert_eq!(device.cursor("A"), 2);
    assert_eq!(device.cursor("B"), 1);
    assert_eq!(device.row, Some((edit.stamp, edit.change)));
}
