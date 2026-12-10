use std::{
    env, fs,
    io::{ErrorKind, Read, Write},
    net::TcpStream,
    path::Path,
    process::Command,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use crate::acquisition::{
    Action, JobState, accept, command, install_catalog, load_catalog, playable, preview, snapshot,
};

use super::{
    super::super::{PIECE, catalog_for, connection, padded_fixture, wait, wait_idle},
    bundled_helper,
};

const CHECKPOINT_PIECES: usize = 64;
const CHECKPOINT_BYTES: u64 = (CHECKPOINT_PIECES * PIECE) as u64;
const FRESH_OWNER: &str = "MEDIADEKA_TEST_NATIVE_RESUME_OWNER";
const FIXTURE_MARKER: &str = "owned-native-resume-fixture";

#[test]
#[ignore = "requires a paired native worker with checkpoint support, independent loopback seed, and native libmpv"]
fn verified_native_pieces_survive_restart_and_are_not_requested_again() {
    assert!(bundled_helper().is_file(), "missing paired native helper");
    if env::var_os(FRESH_OWNER).is_some() {
        let profile = env::current_dir().unwrap();
        assert_eq!(fs::read(profile.join(FIXTURE_MARKER)).unwrap(), b"private");
        let jobs = snapshot(&profile).unwrap();
        let [job] = jobs.as_slice() else {
            panic!("expected exactly one persisted native job");
        };
        assert_eq!(job.state, JobState::Paused);
        command(&profile, job.id, Action::Resume).unwrap();
        wait(&profile, job.id, JobState::Imported);
        wait_idle(&profile);
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    fs::write(profile.path().join(FIXTURE_MARKER), b"private").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (payload, torrent, hash) = padded_fixture();
    let expected = Arc::<[u8]>::from(payload);
    let (path, pin) = catalog_for(sources.path(), &listener, &torrent, &hash, &[&expected]);
    install_catalog(profile.path(), &preview(&path).unwrap(), &pin).unwrap();
    let reviewed = load_catalog(profile.path(), &pin).unwrap();
    let wire = Arc::clone(&expected);
    let (ready, checkpoint) = mpsc::channel();
    let (ended, disconnected) = mpsc::channel();
    let (restart, allow_restart) = mpsc::channel();
    let seed = thread::spawn(move || {
        let first = serve(
            connection(&listener),
            &wire,
            &hash,
            Phase::Checkpoint,
            Some(ready),
        );
        assert_eq!(first, CHECKPOINT_PIECES);
        ended.send(()).unwrap();
        allow_restart.recv_timeout(Duration::from_secs(30)).unwrap();
        let second = serve(connection(&listener), &wire, &hash, Phase::Remainder, None);
        assert!(second > 0);
    });

    let ids = accept(profile.path(), &reviewed, "tones", &pin, &[0], true).unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    wait_for_native_progress(&checkpoint, profile.path(), id);
    command(profile.path(), id, Action::Pause).unwrap();
    disconnected.recv_timeout(Duration::from_secs(12)).unwrap();
    wait_idle(profile.path());
    assert_eq!(snapshot(profile.path()).unwrap()[0].state, JobState::Paused);
    assert!(playable(profile.path(), id).is_err());

    restart.send(()).unwrap();
    let test = thread::current().name().unwrap().to_owned();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", &test, "--nocapture"])
        .env(FRESH_OWNER, "1")
        .current_dir(profile.path())
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed;"),
        "fresh owner failed: {} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    seed.join().unwrap();

    let playback_entry = playable(profile.path(), id).unwrap();
    assert_eq!(
        fs::read(playback_entry.library_file().unwrap()).unwrap(),
        &*expected
    );
    let jobs = snapshot(profile.path()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].received, expected.len() as u64);
    assert_eq!(jobs[0].quality.as_ref().unwrap().codec, "flac");
    assert_no_native_scratch(profile.path());
}

fn wait_for_native_progress(ready: &Receiver<()>, profile: &Path, id: i64) {
    ready.recv_timeout(Duration::from_secs(25)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let job = &snapshot(profile).unwrap()[0];
        assert_eq!(job.id, id);
        assert_eq!(job.state, JobState::Downloading);
        if job.received >= CHECKPOINT_BYTES {
            assert!(job.received < job.bytes);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "native worker never verified its 1 MiB checkpoint"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn assert_no_native_scratch(profile: &Path) {
    let stage = profile.join("torrent-acquisition/stage");
    let left = fs::read_dir(stage)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.starts_with("native-") || name.ends_with(".part") || name.ends_with(".pcm")
        })
        .collect::<Vec<_>>();
    assert!(
        left.is_empty(),
        "owned scratch remains after terminal state: {left:?}"
    );
}

#[derive(Clone, Copy)]
enum Phase {
    Checkpoint,
    Remainder,
}

fn serve(
    mut wire: TcpStream,
    payload: &[u8],
    hash: &str,
    phase: Phase,
    mut checkpoint: Option<Sender<()>>,
) -> usize {
    wire.set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    wire.set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut hello = [0; 68];
    wire.read_exact(&mut hello).unwrap();
    assert_eq!(&hello[..20], b"\x13BitTorrent protocol");
    assert_eq!(crate::acquisition::hex(&hello[28..48]), hash);
    assert!(
        hello[48..].starts_with(b"-LT"),
        "expected paired libtorrent worker"
    );
    hello[20..28].fill(0);
    hello[48..].copy_from_slice(b"-MD0001-localseed001");
    wire.write_all(&hello).unwrap();
    let total = payload.len().div_ceil(PIECE);
    let advertised = match phase {
        Phase::Checkpoint => CHECKPOINT_PIECES,
        Phase::Remainder => total,
    };
    let mut bitmap = vec![0; total.div_ceil(8)];
    for piece in 0..advertised {
        bitmap[piece / 8] |= 0x80 >> (piece % 8);
    }
    wire.write_all(&((bitmap.len() + 1) as u32).to_be_bytes())
        .unwrap();
    wire.write_all(&[5]).unwrap();
    wire.write_all(&bitmap).unwrap();
    wire.write_all(&[0, 0, 0, 1, 1]).unwrap();

    let mut served = 0;
    loop {
        let mut size = [0; 4];
        if let Err(error) = wire.read_exact(&mut size) {
            assert!(
                matches!(
                    error.kind(),
                    ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
                ),
                "native owned seed did not disconnect: {error}"
            );
            return served;
        }
        let length = u32::from_be_bytes(size) as usize;
        assert!(length <= 64 * 1024);
        if length == 0 {
            continue;
        }
        let mut message = vec![0; length];
        wire.read_exact(&mut message).unwrap();
        assert_ne!(
            message[0], 7,
            "the native fixture must not upload to the seed"
        );
        if message[0] != 6 {
            continue;
        }
        assert_eq!(length, 13);
        let piece = u32::from_be_bytes(message[1..5].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(message[5..9].try_into().unwrap()) as usize;
        let length = u32::from_be_bytes(message[9..13].try_into().unwrap()) as usize;
        assert!(piece < advertised);
        if matches!(phase, Phase::Remainder) {
            assert!(
                piece >= CHECKPOINT_PIECES,
                "restart re-requested verified piece {piece}"
            );
        }
        assert!(begin == 0 && length == PIECE.min(payload.len() - piece * PIECE));
        let offset = piece * PIECE + begin;
        wire.write_all(&((9 + length) as u32).to_be_bytes())
            .unwrap();
        wire.write_all(&[7]).unwrap();
        wire.write_all(&message[1..9]).unwrap();
        wire.write_all(&payload[offset..offset + length]).unwrap();
        served += 1;
        if served == CHECKPOINT_PIECES
            && let Some(checkpoint) = checkpoint.take()
        {
            checkpoint.send(()).unwrap();
        }
    }
}
