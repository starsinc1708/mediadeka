use super::*;

#[test]
fn same_day_writers_preserve_snapshot_until_refresh_and_recover_after_clock_rollback() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let track = directory.path().join("fixture.wav");
    fs::write(&track, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
    store.create_local_playlist("Fixture", &[track]).unwrap();
    let key = Key {
        category: Category::RecentlyAdded,
        space: Space::Local,
        mode: Mode::Familiar,
    };
    let day = key.category.today();
    let cancelled = AtomicBool::new(false);
    let generate_at = |at, refresh| {
        generate(&store, key, day, at, refresh, &cancelled)
            .unwrap()
            .unwrap()
    };

    let barrier = std::sync::Barrier::new(2);
    let generate_together = |at| {
        barrier.wait();
        generate_at(at, false)
    };
    let (first, second) = std::thread::scope(|scope| {
        let early = scope.spawn(|| generate_together(10));
        let late = scope.spawn(|| generate_together(20));
        (early.join().unwrap(), late.join().unwrap())
    });
    assert_eq!(first.generated_at, second.generated_at);
    assert_eq!(generate_at(21, false).generated_at, first.generated_at);
    assert_eq!(generate_at(30, true).generated_at, 30);
    assert_eq!(generate_at(25, true).generated_at, 30);

    let other = Key {
        space: Space::All,
        ..key
    };
    assert!(load(&store, other, day, &cancelled).unwrap().is_none());
    let mut future = first;
    future.day = day + 1;
    let slot = directory.path().join("daily-mixes").join(key.slot());
    fs::write(&slot, serde_json::to_vec(&future).unwrap()).unwrap();
    assert!(load(&store, key, day, &cancelled).unwrap().is_none());
    assert_eq!(generate_at(5, false).generated_at, 5);
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    let persisted = load(&reopened, key, day, &cancelled).unwrap().unwrap();
    assert_eq!(
        (
            persisted.day,
            persisted.generated_at,
            persisted.tracks.len()
        ),
        (day, 5, 1)
    );
}
