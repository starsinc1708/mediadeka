use std::{
    cell::Cell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use crate::{
    model::ObjectKind,
    music::{library::search_saved, likes::LikeIdentity},
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    storage::{FolderChange, Store},
};

fn chunk(payload: &mut Vec<u8>, id: &[u8; 4], bytes: &[u8]) {
    payload.extend_from_slice(id);
    payload.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    payload.extend_from_slice(bytes);
    if bytes.len() % 2 == 1 {
        payload.push(0);
    }
}

pub(super) fn write_wave(path: &Path, id: u16, title: &str) {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&8000u32.to_le_bytes());
    fmt.extend_from_slice(&16000u32.to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let mut info = b"INFO".to_vec();
    let mut name = title.as_bytes().to_vec();
    name.push(0);
    chunk(&mut info, b"INAM", &name);
    chunk(&mut info, b"IART", b"Fixture Artist\0");
    let mut pcm = [0u8; 64];
    pcm[32..34].copy_from_slice(&id.to_le_bytes());
    let mut riff = b"WAVE".to_vec();
    chunk(&mut riff, b"fmt ", &fmt);
    chunk(&mut riff, b"LIST", &info);
    chunk(&mut riff, b"data", &pcm);
    let mut file = Vec::new();
    chunk(&mut file, b"RIFF", &riff);
    fs::write(path, file).unwrap();
}

fn stage() -> PathBuf {
    let value = std::env::var_os("MEDIADEKA_NATIVE_QA_STAGE").expect("use runner.py");
    PathBuf::from(value)
}

fn profile() -> Store {
    let path = PathBuf::from(std::env::var_os("MEDIADEKA_PROFILE_DIR").expect("use runner.py"));
    assert!(path.starts_with(stage()));
    Store::open(path).unwrap()
}

fn snapshot_library() -> PathBuf {
    stage().join("media")
}

#[test]
#[ignore = "baseline fixture provisioned by isolated native library runner"]
fn seed_legacy() {
    let store = profile();
    assert!(store.use_guest(|| Some(())).unwrap());
    let root = snapshot_library();
    fs::create_dir(&root).unwrap();
    let file = root.join("source.wav");
    write_wave(&file, 42, "Saved Before Upgrade");
    let cancel = AtomicBool::new(false);
    let (id, _) = store.connect_local_folder(&root, &cancel, |_| {}).unwrap();
    let track = store.local_playlist(id).unwrap().unwrap().tracks.remove(0);
    let key = PlaylistKey::Local(id);
    store
        .set_local_like(
            &LikeIdentity::from_track(&key, &track).unwrap(),
            &track,
            true,
            &cancel,
        )
        .unwrap();
    store
        .record_history(&key, &track, SoundSource::LocalFile)
        .unwrap();
    verify_legacy();
}

#[test]
#[ignore = "baseline profile opened by exact baseline and candidate binaries"]
fn verify_legacy() {
    let store = profile();
    assert!(matches!(
        store.startup().unwrap(),
        crate::storage::Startup::Guest
    ));
    assert_eq!(
        store
            .connect()
            .unwrap()
            .query_row("SELECT count(*) FROM account", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let folders = store.connected_local_folders().unwrap();
    assert_eq!(folders.len(), 1);
    let tracks = store.local_playlist(folders[0].0).unwrap().unwrap().tracks;
    assert_eq!(tracks.len(), 1);
    let likes = store.local_liked_tracks().unwrap();
    let history = store.listening_history().unwrap();
    assert_eq!((likes.len(), history.len()), (1, 1));
    for track in [&tracks[0], &likes[0], &history[0].track] {
        assert_eq!(track.title, "Saved Before Upgrade");
        let Some(Media::File(ref file)) = track.media else {
            panic!("not locally playable")
        };
        assert_eq!(
            file.canonicalize().unwrap(),
            snapshot_library()
                .join("source.wav")
                .canonicalize()
                .unwrap()
        );
    }
}

fn input(root: &Path, i: u16) -> PathBuf {
    root.join(format!("d{:03}", i / 100))
        .join(format!("f{i:05}.wav"))
}

fn peak_rss_kib() -> Option<u64> {
    fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmHWM:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}

fn mark(label: &str, action: impl FnOnce()) {
    let marker = stage().join(format!("mark-{label}"));
    fs::write(&marker, b"").unwrap();
    let start = Instant::now();
    action();
    let duration = start.elapsed();
    fs::write(stage().join("mark-end"), b"").unwrap();
    eprintln!(
        "NATIVE_QA {}",
        serde_json::json!({"stage":label, "elapsed_us":duration.as_micros() as u64, "process_peak_rss_kib":peak_rss_kib()})
    );
}

#[test]
#[ignore = "10k real generated WAV files and isolated profile, run serially"]
fn scale_inventory() {
    let root = stage().join("media-scale");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    for i in 0u16..10_000 {
        let path = input(&root, i);
        if i % 100 == 0 {
            fs::create_dir(path.parent().unwrap()).unwrap();
        }
        write_wave(&path, i + 1, &format!("Recording {i:05}"));
    }
    let store = profile();
    let cancel = AtomicBool::new(false);
    let mut id = 0;
    mark("connect_10000", || {
        id = store
            .connect_local_folder(&root, &cancel, |_| {})
            .unwrap()
            .0;
    });
    let count = |store: &Store| {
        assert_eq!(
            store.local_playlist(id).unwrap().unwrap().tracks.len(),
            10_000
        )
    };
    count(&store);
    mark("warm_rescan_10000", || {
        store.rescan_local_folder(id, &root, &cancel).unwrap();
    });
    count(&store);
    for (n, label) in [(1u16, "edit_one"), (100, "edit_hundred")] {
        let mut delta = HashMap::new();
        for i in 0..n {
            let path = input(&root, i);
            write_wave(&path, i + 1, &format!("Updated {label} {i:05}"));
            delta.insert(path, FolderChange::Updated);
        }
        mark(label, || {
            store
                .apply_local_folder_changes(id, &root, &delta, &cancel)
                .unwrap();
        });
        let tracks = store.local_playlist(id).unwrap().unwrap().tracks;
        assert_eq!(tracks.len(), 10_000);
        assert_eq!(
            tracks
                .iter()
                .filter(|t| t.title.starts_with(&format!("Updated {label}")))
                .count(),
            usize::from(n)
        );
    }
    drop(store);
    count(&profile());
}

#[test]
#[ignore = "25k metadata records on the local saved-search path"]
fn scale_search() {
    let store = profile();
    store.use_guest(|| Some(())).unwrap();
    let con = store.connect().unwrap();
    con.execute("INSERT INTO local_playlist(name) VALUES('QA corpus')", [])
        .unwrap();
    con.execute("WITH RECURSIVE seq(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM seq WHERE id < 25000)
        INSERT INTO local_playlist_track(playlist_id,ordinal,path,title,artist,album,duration,added)
        SELECT ?1,id,printf('fixture/%05d.wav',id), CASE WHEN id=1 THEN 'Ёлка' ELSE printf('Recording %05d',id) END,
               printf('Unit %03d',id%127),printf('Album %03d',id%263),10,'2026-01-01' FROM seq",
        [con.last_insert_rowid()]).unwrap();
    assert_eq!(store.local_library_search_len().unwrap(), 25_000);
    let queries = [
        ("Recording 20437", true),
        ("елка", true),
        ("Unit 087", true),
        ("Recording", true),
        ("xylophonist", false),
    ];
    let cancel = AtomicBool::new(false);
    let mut samples = Vec::new();
    for i in 0..100 {
        let (query, expected) = queries[i % queries.len()];
        let start = Instant::now();
        let first = Cell::new(None);
        search_saved(ObjectKind::Track, query, &cancel, |items| {
            if first.get().is_none() {
                first.set(Some((start.elapsed(), items.len())));
            }
        })
        .unwrap();
        let (duration, rows) = first.get().expect("local result, including empty batch");
        assert_eq!(rows > 0, expected, "{query}");
        samples.push(duration);
    }
    samples.sort_unstable();
    let p95 = samples[94];
    eprintln!(
        "NATIVE_QA {}",
        serde_json::json!({"stage":"first_local_saved_search_batch","records":25000,"queries":samples.len(),"process_peak_rss_kib":peak_rss_kib(),
        "p95_us":p95.as_micros() as u64,"sorted_samples_us":samples.iter().map(|d| d.as_micros() as u64).collect::<Vec<_>>()})
    );
    assert!(
        p95 < Duration::from_millis(300),
        "p95 local saved search: {p95:?}"
    );
}
