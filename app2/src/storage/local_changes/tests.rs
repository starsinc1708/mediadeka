use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    appearance::TrackColumn,
    model::ProviderId,
    storage::{CollectionDisplay, CollectionView, PanelState, PanelTab, PinnedKind},
    visual::{PatternId, PatternSelection},
};

const FIXTURE: &str = "MEDIADEKA_TEST_LOCAL_CHANGE_FIXTURE";
const UNRECOGNIZED: &str = r#"{"change":"future","value":null}"#;
const PANEL: PanelState = PanelState {
    open: true,
    tab: PanelTab::Lyrics,
    autoplay: true,
    width_dip: Some(412),
};

#[test]
fn an_apply_failure_is_quarantined_without_blocking_later_changes() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_route BEFORE INSERT ON workspace_route
             BEGIN SELECT RAISE(ABORT, 'reject route'); END;",
        )
        .unwrap();
    stage(&connection, &LocalChange::WorkspaceRoute("history".into())).unwrap();
    stage(
        &connection,
        &LocalChange::Panel(PanelChange {
            open: Some(true),
            ..Default::default()
        }),
    )
    .unwrap();
    drop(connection);

    store.recover_local_changes().unwrap();

    let connection = store.connect().unwrap();
    let pending: i64 = connection
        .query_row("SELECT COUNT(*) FROM local_change", [], |row| row.get(0))
        .unwrap();
    let reason: String = connection
        .query_row("SELECT reason FROM invalid_local_change", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(pending, 0);
    assert!(reason.contains("reject route"), "{reason}");
    assert!(store.panel_state().unwrap().open);
    assert_eq!(store.workspace_route().unwrap(), None);
    assert!(matches!(
        store.write_local_change(LocalChange::WorkspaceRoute("history".into())),
        Err(StoreError::LocalChangeRejected)
    ));
    connection
        .execute_batch("DROP TRIGGER reject_route")
        .unwrap();
    store
        .write_local_change(LocalChange::WorkspaceRoute("history".into()))
        .unwrap();
    assert_eq!(store.workspace_route().unwrap().as_deref(), Some("history"));
}

#[test]
fn temporary_apply_error_preserves_staged_change_for_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    for id in ["a", "b", "c"] {
        store
            .pin_object(&NewPin {
                id: identity(id),
                title: Some(id.into()),
                artwork: None,
                link: None,
            })
            .unwrap();
    }
    let mut connection = store.connect().unwrap();
    connection
        .create_scalar_function(
            "fixture_write_error",
            0,
            rusqlite::functions::FunctionFlags::default(),
            |_| -> rusqlite::Result<i64> {
                Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_WRITE),
                    None,
                ))
            },
        )
        .unwrap();
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_write BEFORE UPDATE OF position ON main.pinned_object
             BEGIN SELECT fixture_write_error(); END;",
        )
        .unwrap();
    let receipt = stage(&connection, &LocalChange::MovePin(identity("a"), false)).unwrap();
    for _ in 0..2 {
        let LocalChangeState::Pending(_) =
            resolve(&mut connection, LocalChangeReceipt(receipt.0.clone())).unwrap()
        else {
            panic!("temporary error must leave the movement pending");
        };
    }
    let counts: (i64, i64) = connection
        .query_row(
            "SELECT (SELECT COUNT(*) FROM local_change), (SELECT COUNT(*) FROM invalid_local_change)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(counts, (1, 0));
    assert_eq!(pins(&store), ["a", "b", "c"]);
    drop(connection);
    assert!(matches!(
        store.resume_local_change(receipt),
        Ok(LocalChangeState::Applied)
    ));
    store.recover_local_changes().unwrap();
    assert_eq!(pins(&store), ["b", "a", "c"]);
}

#[test]
fn staged_local_changes_survive_process_kill_and_replay_once() {
    match env::var(FIXTURE).as_deref() {
        Ok("recover") => {
            let store = Store::open_default().unwrap();
            assert_eq!(store.panel_state().unwrap(), PANEL);
            return;
        }
        Ok("stage") => stage_changes_then_hold(&PathBuf::from(
            env::var_os("MEDIADEKA_PROFILE_DIR").unwrap(),
        )),
        _ => {}
    }

    let profile = tempfile::tempdir().unwrap();
    let name = concat!(
        module_path!(),
        "::staged_local_changes_survive_process_kill_and_replay_once"
    );
    let subprocess = |phase: &str| {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .args(["--exact", name.split_once("::").unwrap().1])
            .env(FIXTURE, phase)
            .env("MEDIADEKA_PROFILE_DIR", profile.path());
        command
    };
    let mut child = subprocess("stage").spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let ready = profile.path().join("staged");
    while !ready.exists() && Instant::now() < deadline {
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(ready.exists(), "child did not finish staging");

    let store = Store::open(profile.path()).unwrap();
    assert_eq!(store.panel_state().unwrap(), PanelState::default());
    assert_eq!(pins(&store), ["a", "b", "c"]);
    let restart = subprocess("recover").output().unwrap();
    assert!(
        restart.status.success(),
        "{}{}",
        String::from_utf8_lossy(&restart.stdout),
        String::from_utf8_lossy(&restart.stderr)
    );
    assert_eq!(store.panel_state().unwrap(), PANEL);
    assert_eq!(pins(&store), ["b", "a", "c"]);
    assert_eq!(
        store.collection_display(CollectionKind::Albums).unwrap(),
        CollectionDisplay {
            view: CollectionView::List,
            card_edge: 176,
        }
    );
    assert_eq!(store.workspace_route().unwrap().as_deref(), Some("history"));
    let restored = store.appearance().unwrap().unwrap();
    assert_eq!(restored.palette, GlassPalette::Solar);
    assert_eq!(restored.visual, visual());
    assert_eq!(
        store.track_display().unwrap(),
        (TrackDensity::Compact, columns())
    );
    assert_eq!(
        store.like_defaults().unwrap(),
        [None, Some(ProviderId::Jellyfin)]
    );
    assert!(!store.sound_download_enabled(ProviderId::Jellyfin).unwrap());
    assert_eq!(store.listening_preferences().unwrap(), preferences());
    let quarantined = store
        .connect()
        .unwrap()
        .query_row("SELECT payload FROM invalid_local_change", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    assert_eq!(quarantined, UNRECOGNIZED);
    store.recover_local_changes().unwrap();
    assert_eq!(pins(&store), ["b", "a", "c"]);
}

fn stage_changes_then_hold(profile: &Path) -> ! {
    let store = Store::open(profile).unwrap();
    for id in ["a", "b", "c"] {
        store
            .pin_object(&NewPin {
                id: identity(id),
                title: Some(id.into()),
                artwork: None,
                link: None,
            })
            .unwrap();
    }
    let mut connection = store.connect().unwrap();
    stage(&connection, &LocalChange::MovePin(identity("a"), false)).unwrap();
    connection
        .execute(
            "INSERT INTO local_change (payload) VALUES (?1)",
            [UNRECOGNIZED],
        )
        .unwrap();
    for change in [
        LocalChange::Panel(PanelChange {
            open: Some(PANEL.open),
            tab: Some(PANEL.tab),
            ..Default::default()
        }),
        LocalChange::Panel(PanelChange {
            autoplay: Some(PANEL.autoplay),
            width_dip: PANEL.width_dip,
            ..Default::default()
        }),
        LocalChange::Collection(
            CollectionKind::Albums,
            CollectionDisplayChange::View(CollectionView::List),
        ),
        LocalChange::Collection(
            CollectionKind::Albums,
            CollectionDisplayChange::CardEdge(176),
        ),
        LocalChange::WorkspaceRoute("history".into()),
        LocalChange::Palette(GlassPalette::Solar),
        LocalChange::Visual(visual(), GlassPalette::Acid),
        LocalChange::TrackDensity(TrackDensity::Compact),
        LocalChange::TrackColumns(columns().hidden_columns()),
        LocalChange::LikeDefaults(vec![None, Some(ProviderId::Jellyfin)]),
        LocalChange::SoundDownload(ProviderId::Jellyfin, false),
        LocalChange::ListeningPreferences(preferences()),
    ] {
        stage(&connection, &change).unwrap();
    }
    let transaction = connection.transaction().unwrap();
    LocalChange::MovePin(identity("a"), false)
        .apply(&transaction)
        .unwrap();
    fs::write(profile.join("staged"), []).unwrap();
    loop {
        thread::park();
    }
}

fn preferences() -> Preferences {
    Preferences {
        discord_enabled: true,
        discord_application_id: "42".into(),
        ..Default::default()
    }
}

fn visual() -> VisualSettings {
    VisualSettings {
        pattern: PatternSelection::Fixed(PatternId::LiquidMetal),
        ..Default::default()
    }
}

fn columns() -> TrackColumnVisibility {
    TrackColumnVisibility::default().toggle(TrackColumn::Album)
}

fn identity(id: &str) -> PinId {
    PinId {
        kind: PinnedKind::Album,
        provider: Some(ProviderId::Spotify),
        profile: "test".into(),
        object_id: id.into(),
    }
}

fn pins(store: &Store) -> Vec<String> {
    store
        .pinned_objects()
        .unwrap()
        .into_iter()
        .map(|pin| pin.id.object_id)
        .collect()
}
