#![cfg(all(windows, feature = "capture"))]

mod loopback;

use std::{
    cell::RefCell,
    env, fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use gpui::{Context, TestAppContext, Window, WindowHandle, px, size};

use super::{MainView, settings::OriginalRequest, workspace::Route};
use crate::{
    acquisition::{OpenDownload, list_open_downloads},
    appearance::Appearance,
    model::{ObjectKind, musicbrainz_query},
    music::independent::{CatalogDetail, CatalogHit, seed_q1_detail},
    playback::{QueueEntry, SoundSource, SoundStarted, Status},
    playlist::PlaylistKey,
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{ProfilePreferenceChange, Store, import_receipt::ImportReceipt},
};

struct Session {
    cx: TestAppContext,
    window: WindowHandle<MainView>,
    events: Rc<RefCell<Vec<SoundStarted>>>,
}

impl Session {
    fn new() -> Self {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(1000.), px(640.)), |window, cx| {
            super::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        window
            .update(&mut cx, |view, _, cx| {
                let startup = view.state.begin(Intent::Startup);
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        content: HomeContent::Independent,
                        accounts: Vec::new(),
                        switch_issue: None,
                    })
                ));
                cx.subscribe(&view.player, move |_, _, event: &SoundStarted, _| {
                    eprintln!(
                        "Q1 SoundStarted generation={} source={:?} file={:?}",
                        event.generation,
                        event.source,
                        event.entry.library_file()
                    );
                    log.borrow_mut().push(event.clone());
                })
                .detach();
            })
            .unwrap();
        Self { cx, window, events }
    }

    fn update<T>(
        &mut self,
        f: impl FnOnce(&mut MainView, &mut Window, &mut Context<MainView>) -> T,
    ) -> T {
        self.window.update(&mut self.cx, f).unwrap()
    }

    fn wait<T>(&mut self, phase: &str, mut ready: impl FnMut(&mut Self) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            self.cx.executor().advance_clock(Duration::from_millis(150));
            self.cx.run_until_parked();
            if let Some(value) = ready(self) {
                return value;
            }
            self.update(|view, _, cx| {
                let player = view.player.read(cx);
                let status = player.playback_status();
                assert!(
                    !matches!(status, Status::Failed(_)) && Instant::now() < deadline,
                    "phase={phase} player={status:?} notice={:?} jobs={:?}",
                    view.open_download_notice(),
                    jobs()
                        .iter()
                        .map(|j| (&j.id, &j.state, &j.reason))
                        .collect::<Vec<_>>()
                );
            });
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn search(&mut self, title: &str, index: u8) -> OriginalRequest {
        let query = format!("mbid:recording:10000000-1111-4222-8333-{index:012}");
        let link = musicbrainz_query(ObjectKind::Track, &query)
            .unwrap()
            .unwrap();
        let mut item = CatalogHit::new(link.clone(), title.into());
        item.artists.push("Quartz".into());
        item.album = Some("Orbit".into());
        seed_q1_detail(CatalogDetail {
            item,
            related: Vec::new(),
            partial: false,
        });
        self.update(|view, window, cx| {
            view.type_search_query_for_capture(&query, window, cx);
            view.submit_global_search(window, cx);
            assert!(matches!(view.workspace.routes.current(), Route::PublicMusic {link: current} if current.same_address(&link)));
        });
        let request = self.wait("catalog", |session| {
            session.update(|view, _, _| view.q1_original())
        });
        assert_eq!(request.title(), title);
        assert_eq!(request.query().artist.as_deref(), Some("Quartz"));
        assert_eq!(request.query().album.as_deref(), Some("Orbit"));
        eprintln!("Q1 search {query} -> {title}");
        request
    }

    fn listen(&mut self, request: OriginalRequest) {
        self.update(|view, window, cx| view.listen_original(request, window, cx));
    }

    fn play_local(&mut self, path: &Path) {
        let (id, track) = Store::open_default()
            .unwrap()
            .local_library_track(path.to_str().unwrap())
            .unwrap()
            .unwrap();
        let entry = QueueEntry {
            playlist: PlaylistKey::Local(id),
            playlist_revision: None,
            index: 0,
            track,
            recommendations: Vec::new(),
        };
        self.update(|view, _, cx| {
            view.player.update(cx, |bar, cx| {
                bar.command(cx, |playback| playback.play(vec![entry], 0));
            });
        });
    }

    fn settled(&mut self) {
        let until = Instant::now() + Duration::from_secs(1);
        self.wait("poll", |_| (Instant::now() >= until).then_some(()));
    }

    fn revision(&mut self) -> (u64, u64) {
        self.update(|view, _, cx| {
            let player = view.player.read(cx);
            (player.playback_generation(), player.queue_revision())
        })
    }

    fn playing(&mut self, count: usize, path: &Path) {
        self.wait("sound", |session| {
            let events = session.events.borrow();
            assert!(events.len() <= count);
            let event = events.get(count - 1)?;
            assert_eq!(event.source, SoundSource::LocalFile);
            assert_eq!(event.entry.library_file().map(Path::new), Some(path));
            let generation = event.generation;
            drop(events);
            session.update(|view, _, cx| {
                let player = view.player.read(cx);
                assert_eq!(player.playback_generation(), generation);
                assert_eq!(player.queue_len(), 1);
                assert_eq!(
                    player.current_entry()?.library_file().map(Path::new),
                    Some(path)
                );
                assert_eq!(player.current_sound_source(), Some(SoundSource::LocalFile));
                (player.playback_status() == &Status::Playing && player.position() > 0.1)
                    .then_some(())
            })
        });
    }

    fn finished(
        &mut self,
        title: &str,
        count: usize,
        pending: Option<OpenDownload>,
    ) -> ImportReceipt {
        let job = self.wait("import", |_| {
            let items = jobs();
            assert!(items.len() <= count);
            if items.len() != count {
                return None;
            }
            let job = items.into_iter().find(|job| job.name.contains(title))?;
            assert!(
                !matches!(job.state.as_str(), "failed" | "cancelled"),
                "{:?}",
                job.reason
            );
            (job.state == "finished" && job.imported).then_some(job)
        });
        if let Some(active) = pending {
            assert_eq!(job.id, active.id);
            assert_eq!(job.attempt_id, active.attempt_id);
            assert!(job.revision > active.revision);
        }
        assert_eq!(job.downloaded_bytes, 480_044);
        let store = Store::open(Store::profile_directory().unwrap()).unwrap();
        assert_eq!(job.manifest_revision, job.attempt_id);
        let mut receipts = store
            .import_receipts(&job.id, job.manifest_revision)
            .unwrap();
        assert_eq!(receipts.len(), 1);
        let receipt = receipts.pop().unwrap();
        assert!(
            receipt.verified() && receipt.verify_bytes(&AtomicBool::new(false)),
            "{receipt:?}"
        );
        assert!(fs::read(&receipt.path).unwrap() == loopback::wav(title));
        let (_, track) = store
            .local_library_track(receipt.path.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(track.title, title);
        assert_eq!(track.artist, "Quartz");
        assert_eq!(track.album.as_deref(), Some("Orbit"));
        eprintln!(
            "Q1 finished job={} attempt={} {receipt:?}",
            job.id, job.attempt_id
        );
        receipt
    }
}

fn jobs() -> Vec<OpenDownload> {
    list_open_downloads().unwrap()
}

fn completed_jobs() -> Vec<(String, i64, i64)> {
    let mut ids = jobs()
        .into_iter()
        .map(|job| {
            assert!(job.imported && job.state == "finished");
            (job.id, job.attempt_id, job.revision)
        })
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids.len(), 3);
    ids
}

fn pending(count: usize) -> OpenDownload {
    let items = jobs();
    assert_eq!(items.len(), count);
    let mut active = items.into_iter().filter(|item| !item.imported);
    let job = active.next().unwrap();
    assert!(active.next().is_none());
    assert_eq!(job.state, "downloading");
    assert!(
        Store::open_default()
            .unwrap()
            .import_receipts(&job.id, job.manifest_revision)
            .unwrap()
            .is_empty()
    );
    job
}

fn profile() -> String {
    assert_eq!(env::var("MEDIADEKA_NATIVE_E2E").unwrap(), "1");
    assert_eq!(env::var("MEDIADEKA_LOCALIZATION_CAPTURE").unwrap(), "1");
    let mode = env::var("MEDIADEKA_Q1_PROFILE").unwrap();
    let dir = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert_eq!(dir, env::current_dir().unwrap().join("profile"));
    fs::create_dir(&dir).unwrap();
    match mode.as_str() {
        "clean" => (),
        "upgrade" => Store::versioned_fixture(&dir, 80)
            .unwrap()
            .save_profile_preference(ProfilePreferenceChange::DisplayName("Q1 legacy".into()))
            .unwrap(),
        _ => panic!("unexpected profile"),
    }
    let store = Store::open_default().unwrap();
    assert_eq!(
        store.profile_preferences().unwrap().display_name,
        if mode == "upgrade" { "Q1 legacy" } else { "" }
    );
    assert!(jobs().is_empty());
    mode
}

#[test]
#[ignore = "scripts/Test-MvpAcceptance.ps1 supplies an isolated profile, native pools and libmpv"]
fn search_to_playback() {
    let mode = profile();
    let server = loopback::start();
    let mut ui = Session::new();
    let empty = ui.revision();
    let birch = ui.search("Birch", 1);
    ui.update(|view, window, cx| view.open_original_acquisition(birch, window, cx));
    let b = ui.finished("Birch", 1, None);
    ui.settled();
    assert_eq!(ui.revision(), empty);
    assert!(ui.events.borrow().is_empty());

    let amber = ui.search("Amber", 2);
    ui.listen(amber.clone());
    assert_eq!(
        ui.wait("range retry", |_| server.waiting.try_recv().ok()),
        "Amber"
    );
    let retry = pending(2);
    assert_eq!(ui.revision(), empty);
    assert!(ui.events.borrow().is_empty());
    server.release.send(()).unwrap();
    let a = ui.finished("Amber", 2, Some(retry));
    assert_ne!(a.track_id, b.track_id);
    ui.playing(1, &a.path);
    let first = ui.revision();
    ui.settled();
    assert_eq!(ui.revision(), first);
    ui.playing(1, &a.path);

    let cedar = ui.search("Cedar", 3);
    ui.listen(cedar);
    assert_eq!(
        ui.wait("late download", |_| server.waiting.try_recv().ok()),
        "Cedar"
    );
    let delayed = pending(3);
    ui.play_local(&b.path);
    ui.playing(2, &b.path);
    let manual = ui.revision();
    assert_ne!(manual.0, first.0);
    server.release.send(()).unwrap();
    server.task.join().unwrap();
    let late = ui.finished("Cedar", 3, Some(delayed));
    assert_ne!(late.track_id, b.track_id);
    assert_ne!(late.track_id, a.track_id);
    ui.settled();
    assert_eq!(ui.revision(), manual);
    ui.playing(2, &b.path);

    let before_offline = completed_jobs();
    ui.listen(amber);
    ui.playing(3, &a.path);
    assert_ne!(ui.revision().0, manual.0);
    ui.settled();
    ui.playing(3, &a.path);
    assert_eq!(completed_jobs(), before_offline);
    eprintln!("Q1 completed {mode}");
}
