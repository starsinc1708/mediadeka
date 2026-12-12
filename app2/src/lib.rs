mod acquisition;
mod appearance;
mod integrations;
mod localization;
mod media_session;
mod model;
mod music;
mod playback;
pub mod playlist;
mod profile;
pub mod providers;
mod runtime;
mod shared_listening;
mod soloist;
mod state;
mod storage;
mod telemetry;
mod transfer;
mod ui;
mod updates;
pub mod video;
mod visual;

#[cfg(all(windows, feature = "capture"))]
pub fn seed_soloist_startup_capture(profile: &std::path::Path) -> gpui::Result<()> {
    soloist::seed_soloist_startup_capture(profile)?;
    Ok(())
}

#[cfg(all(feature = "capture", windows))]
pub use ui::{seed_local_search_capture, seed_video_folder_capture};

pub use ui::{application, open_main_window, run_desktop};

pub fn run_profile_backup_cli() -> Option<i32> {
    storage::run_backup_cli()
}

#[cfg(target_os = "macos")]
#[doc(hidden)]
pub fn install_macos_soundcloud_browser(cx: &mut gpui::App) {
    ui::soundcloud_browser::install(cx);
}

#[cfg(target_os = "linux")]
#[doc(hidden)]
pub fn run_linux_soundcloud_browser_helper() -> Result<(), String> {
    providers::run_linux_soundcloud_browser_helper()
}

#[cfg(feature = "capture")]
pub use appearance::GlassPalette;
#[cfg(all(windows, feature = "capture"))]
pub use ui::EQ_PLOT_INSET;
#[cfg(all(windows, feature = "capture", feature = "embedded-dxbc"))]
pub use ui::d3d11_fallback_sample_for_capture;
#[cfg(all(feature = "capture", windows))]
pub use ui::open_capture_window_for_native_resize;
#[cfg(feature = "capture")]
pub use ui::{
    CaptureLayout, MainView, SilentPlayerCaptureProbe, open_capture_window,
    open_capture_window_visible, open_silent_player_capture, seed_playlist_capture,
    seed_playlist_capture_silence, seed_playlist_source_capture, silent_player_capture_probe,
    write_capture_silence,
};
#[cfg(feature = "capture")]
pub use visual::{
    PatternId, PatternSelection, QualityChoice, SurfaceAppearance, VisualFlags, VisualSettings,
};
