use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, FrameEvent, FrameTimingCollector, WindowHandle};
use mediadeka::MainView;
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(12);
const POLL: Duration = Duration::from_millis(8);

pub(super) fn run(output: PathBuf) -> gpui::Result<()> {
    let profile = output.join("startup-profile");
    fs::create_dir_all(&profile)?;
    let profile = profile.canonicalize()?;
    let existing_profile = profile.join("mediadeka.sqlite3").is_file();
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile) };
    let mut collector = FrameTimingCollector::new();
    gpui::set_trace_enabled(true);
    let began = Instant::now();
    mediadeka::application().run(move |cx| {
        let window = mediadeka::open_main_window(cx).unwrap_or_else(|error| crate::fail(error));
        cx.activate(true);
        cx.spawn(async move |cx| {
            let result = observe(window, began, &mut collector, cx).await;
            let raw = AnyWindowHandle::from(window);
            let _ = raw.update(cx, |_, window, _| window.remove_window());
            match result.and_then(|(first_present, ready, first_screen)| {
                write_result(
                    &output,
                    existing_profile,
                    first_present,
                    ready,
                    first_screen,
                )
            }) {
                Ok(()) => {}
                Err(error) => crate::fail(error),
            }
        })
        .detach();
    });
    Ok(())
}

async fn observe(
    window: WindowHandle<MainView>,
    began: Instant,
    collector: &mut FrameTimingCollector,
    cx: &mut AsyncApp,
) -> gpui::Result<(Duration, Duration, Duration)> {
    let raw = AnyWindowHandle::from(window);
    let timer = cx.background_executor().clone();
    let mut presents = Vec::new();
    while began.elapsed() < TIMEOUT {
        for event in collector.collect_unseen() {
            if let FrameEvent::Present(frame) = event
                && frame.window_id == raw.window_id()
                && frame.present_end >= began
            {
                presents.push(frame.present_end);
            }
        }
        let timing = window.update(cx, |view, _, _| view.startup_screen_timing_for_capture())?;
        if let Some((ready, screen_draw)) = timing
            && let Some(&first) = presents.iter().min()
            && let Some(&first_screen) = presents.iter().filter(|&&ts| ts >= screen_draw).min()
        {
            return Ok((first - began, ready - began, first_screen - began));
        }
        timer.timer(POLL).await;
    }
    Err(io::Error::other("Нет первого Present или локального кадра запуска.").into())
}

fn write_result(
    output: &Path,
    existing_profile: bool,
    first_present: Duration,
    ready: Duration,
    first_screen: Duration,
) -> gpui::Result<()> {
    let process = std::process::id();
    let sample = json!({
        "pid": process,
        "existing_profile": existing_profile,
        "first_gpui_present_ms": first_present.as_secs_f64() * 1000.,
        "local_data_ready_ms": ready.as_secs_f64() * 1000.,
        "first_local_screen_present_ms": first_screen.as_secs_f64() * 1000.,
    });
    fs::write(
        output.join(format!("startup-{process}.json")),
        serde_json::to_vec_pretty(&sample)?,
    )?;
    println!("{sample}");
    Ok(())
}
