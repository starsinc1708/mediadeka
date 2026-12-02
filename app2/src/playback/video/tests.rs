use std::process::Command as Process;

use super::*;

#[test]
fn seek_keeps_checkpoint_until_the_latest_position_reply() {
    let key = [1; 32];
    let mut playback = ready();
    playback.event(Event::Position(3.)).unwrap();
    playback.update_checkpoint(key);

    assert_eq!(playback.seek(5200), Some(SeekAction::Seek(5200)));
    assert_eq!(playback.event(Event::Restarted).unwrap(), None);
    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);
    assert_eq!(playback.seek(6200), None);
    assert_eq!(playback.seek(8200), None);
    assert_eq!(
        playback.event(Event::Restarted).unwrap(),
        Some(SeekAction::ReadPosition)
    );
    assert_eq!(
        playback.event(Event::VideoPosition(Ok(6.))).unwrap(),
        Some(SeekAction::Seek(8200))
    );
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);

    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(8.2)).unwrap();
    playback.event(Event::Restarted).unwrap();
    playback.event(Event::VideoPosition(Ok(9.))).unwrap();
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 9000);
}

#[test]
#[ignore = "requires bundled libmpv and FFmpeg on PATH"]
fn sparse_video_keeps_old_checkpoint_until_mpv_confirms_seek() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = profile.path().join("sparse.mkv");
    generate_sparse_fixture(&fixture);
    let (_, key) = local_file(&fixture).unwrap();
    let store = Store::open(profile.path()).unwrap();
    let mpv = Mpv::open_video().unwrap();
    let mut video = SoftwareVideo::new(&mpv).unwrap();
    let mut playback = ready();
    mpv.video_command(&["loadfile", fixture.to_str().unwrap(), "replace"])
        .unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Restarted)
    });
    playback.seek(1000).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::VideoPosition(_))
    });
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);

    playback.seek(5200).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Seek)
    });
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint(key);
    let before = playback.snapshot.checkpoint.unwrap();
    store
        .save_video_position(&before.key, before.position_ms)
        .unwrap();
    assert_eq!(
        Store::open(profile.path())
            .unwrap()
            .video_position(&key)
            .unwrap(),
        3000
    );

    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::VideoPosition(_))
    });
    playback.update_checkpoint(key);
    let after = playback.snapshot.checkpoint.unwrap();
    store
        .save_video_position(&after.key, after.position_ms)
        .unwrap();
    assert_eq!(
        Store::open(profile.path())
            .unwrap()
            .video_position(&key)
            .unwrap(),
        6000
    );
}

fn until_event(
    mpv: &Mpv,
    video: &mut SoftwareVideo<'_>,
    playback: &mut Playback,
    reached: impl Fn(&Event) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        while let Some(event) = mpv.next_event() {
            let done = reached(&event);
            if let Some(action) = playback.event(event).unwrap() {
                action.send(mpv).unwrap();
            }
            if done {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for mpv video event"
        );
        video.frame(320, 180).unwrap();
        thread::sleep(VIDEO_TICK);
    }
}

fn ready() -> Playback {
    Playback {
        snapshot: Snapshot {
            status: Status::Ready,
            duration_ms: 12_000,
            ..Default::default()
        },
        loaded: true,
        ..Default::default()
    }
}

pub(crate) fn generate_sparse_fixture(path: &Path) {
    let encode = Process::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=1/3",
            "-t",
            "12",
            "-c:v",
            "ffv1",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        encode.status.success(),
        "{}",
        String::from_utf8_lossy(&encode.stderr)
    );
}
