use super::*;
use crate::{
    appearance::Appearance,
    music::{
        independent::{CatalogDetail, CatalogHit},
        library::native_watch::Availability,
    },
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    ui::workspace::Route,
};
use gpui::{InputEvent as _, KeyUpEvent, Keystroke, TestAppContext, px, size};

#[test]
fn narrow_guest_can_follow_exact_edition_by_keyboard_without_audio_or_network() {
    const NAME: &str = "ui::native_library::tests::narrow_guest_can_follow_exact_edition_by_keyboard_without_audio_or_network";
    const CHILD: &str = "MEDIADEKA_TEST_NATIVE_WATCH_FOCUS";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([NAME, "--exact", "--nocapture"])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let store = Store::open_default().unwrap();
    let mut context = TestAppContext::single();
    let w = context.open_window(size(px(800.), px(400.)), |window, cx| {
        crate::ui::theme::install(cx);
        MainView::new(window, cx, false, Some(true), Appearance::default())
    });
    let mbid = "12345678-1234-1234-1234-123456789abc";
    let link = WatchKind::Edition.link(mbid).unwrap();
    let focus = w
        .update(&mut context, |v, window, cx| {
            let intent = v.state.begin(Intent::Startup);
            assert!(v.state.finish(
                &intent,
                Screen::Home(HomeView {
                    session: ActiveSession::Guest,
                    content: HomeContent::Independent,
                    accounts: Vec::new(),
                    switch_issue: None
                })
            ));
            let detail = CatalogDetail {
                item: CatalogHit::new(link.clone(), "Fixture edition".into()),
                related: Vec::new(),
                partial: false,
            };
            v.set_public_detail_for_focus_test(None, cx);
            v.navigate(Route::PublicMusic { link: link.clone() }, window, cx);
            v.set_public_detail_for_focus_test(Some(Ok(detail)), cx);
            v.native_library.store = Some(store.clone());
            v.native_library.snapshot = Some(Snapshot::read(&store, Some(mbid)).unwrap());
            v.native_library.stop.store(true, Ordering::Release);
            let focus = cx.focus_handle().tab_index(34).tab_stop(true);
            v.native_library.follow_focus = Some(focus.clone());
            cx.notify();
            focus
        })
        .unwrap();
    context.run_until_parked();
    w.update(&mut context, |v, window, cx| {
        assert!(matches!(v.workspace.routes.current(), Route::PublicMusic { link: current } if current.same_address(&link)));
        window.focus(&focus, cx);
        window.draw(cx).clear(cx);
        assert!(focus.is_focused(window));
        let enter = Keystroke::parse("enter").unwrap();
        window.dispatch_keystroke(enter.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: enter }.to_platform_input(), cx);
    })
    .unwrap();
    context.run_until_parked();
    let watches = store.native_watches().unwrap();
    assert_eq!(watches.len(), 1);
    assert_eq!(watches[0].kind, WatchKind::Edition);
    assert_eq!(watches[0].mbid, link.id);
    let release = store.native_watch_releases().unwrap().remove(0);
    assert_eq!(
        (release.availability, release.present, release.total),
        (Availability::Unverified, 0, None)
    );
    assert!(store.accounts().unwrap().is_empty());
    assert!(store.native_watch_local_paths(mbid).unwrap().is_empty());
    w.update(&mut context, |v, window, cx| {
        let snapshot = v.native_library.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.watches.len(), 1);
        assert!(v.native_library.read.is_none() && v.native_library.write.is_none());
        window.focus(&focus, cx);
        window.draw(cx).clear(cx);
        assert!(focus.is_focused(window));
        let enter = Keystroke::parse("enter").unwrap();
        window.dispatch_keystroke(enter.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: enter }.to_platform_input(), cx);
    })
    .unwrap();
    context.run_until_parked();
    assert!(store.native_watches().unwrap().is_empty());
}
