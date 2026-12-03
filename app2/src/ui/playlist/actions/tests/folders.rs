use std::{
    fs, thread,
    time::{Duration, Instant},
};

use crate::{playlist::library::folders::WATCH_INTERVAL, state::Intent};

use super::*;

#[test]
fn connected_folder_picker_refreshes_the_open_playlist() {
    const FIXTURE_PROCESS: &str = "MEDIADEKA_TEST_CONNECTED_FOLDER_FIXTURE";
    if env::var_os(FIXTURE_PROCESS).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let name = concat!(
            module_path!(),
            "::connected_folder_picker_refreshes_the_open_playlist"
        );
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
            .env(FIXTURE_PROCESS, "1")
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        return;
    }

    let store = Store::open_default().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let mut context = TestAppContext::single();
    let window = context.add_window(|window, cx| {
        crate::ui::theme::install(cx);
        MainView::new(window, cx, false, Some(true), Appearance::default())
    });
    window
        .update(&mut context, |view, window, cx| {
            view.state.begin(Intent::Startup);
            view.start_local_folder_watch(store.clone(), cx);
            view.show_music_page(Page::Settings, window, cx);
            view.choose_playlist_paths(ImportPaths::ConnectedFolder, cx);
        })
        .unwrap();
    assert!(context.did_prompt_for_paths());
    context.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![folder.clone()])
    });
    context.run_until_parked();
    let id = store.connected_local_folders().unwrap()[0].0;
    window
        .update(&mut context, |view, window, cx| {
            assert!(view.workspace.routes.current() == &Route::Settings);
            assert_eq!(
                view.playlist.folder_notice.as_deref(),
                Some("Подключена папка «Music».")
            );
            view.show_playlist(Target::local(id, "Music".into()), window, cx);
        })
        .unwrap();
    context.run_until_parked();
    window
        .update(&mut context, |view, _, _| {
            assert_eq!(view.playlist_status_for_capture(), Some(Ok(0)));
        })
        .unwrap();

    fs::write(folder.join("New track.wav"), []).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        context.executor().advance_clock(WATCH_INTERVAL);
        context.run_until_parked();
        let rows = window
            .update(&mut context, |view, _, _| {
                view.playlist_status_for_capture()
            })
            .unwrap();
        if rows == Some(Ok(1)) {
            break;
        }
        assert!(Instant::now() < deadline, "Playlist stayed at {rows:?}");
        thread::sleep(WATCH_INTERVAL);
    }
}
