use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{Bounds, Context, Div, Pixels, Window};

use super::{PlayerBar, PositionChanged};

use crate::{
    playback::QueueEntry,
    playlist::PlaylistKey,
    storage::{MiniPlayerMode, Store},
    ui::{MainView, SilentPlayerCaptureProbe},
};

#[derive(Default)]
pub(super) struct LayoutProbe {
    zones: Rc<Cell<[Bounds<Pixels>; 3]>>,
    body: Rc<Cell<Bounds<Pixels>>>,
    play: Rc<Cell<Bounds<Pixels>>>,
    repeat: Rc<Cell<Bounds<Pixels>>>,
}

impl LayoutProbe {
    pub(super) fn record(&self, row: Div) -> Div {
        let bounds = self.zones.clone();
        row.on_children_prepainted(move |children, _, _| {
            if let [track, transport, tools] = children.as_slice() {
                bounds.set([*track, *transport, *tools]);
            }
        })
    }

    pub(super) fn record_transport(&self, row: Div) -> Div {
        let play_bounds = self.play.clone();
        let repeat_bounds = self.repeat.clone();
        row.on_children_prepainted(move |children, _, _| {
            if let [_, _, play, _, repeat] = children.as_slice() {
                play_bounds.set(*play);
                repeat_bounds.set(*repeat);
            }
        })
    }
}

impl PlayerBar {
    pub(in crate::ui) fn silent_capture_probe(&self) -> SilentPlayerCaptureProbe {
        let (volume_bounds, volume) = self.volume_for_capture();
        SilentPlayerCaptureProbe {
            play_bounds: self.layout_probe.play.get(),
            pause_attempts: self.playback.silent_pause_attempts(),
            volume_bounds,
            volume,
            volume_commands: self.playback.silent_volume_commands().to_vec(),
        }
    }

    fn volume_for_capture(&self) -> (Bounds<Pixels>, f64) {
        (
            self.volume_drag.bounds_for_capture(),
            self.playback.volume(),
        )
    }

    pub(in crate::ui) fn set_silent_capture(&mut self, playing: bool, cx: &mut Context<Self>) {
        self.playback.silent_capture_state(playing);
        self.sync_progress(cx);
        cx.notify();
    }

    pub(in crate::ui) fn record_body_for_capture(&self, wrapper: Div) -> Div {
        let bounds = self.layout_probe.body.clone();
        wrapper.on_children_prepainted(move |children, _, _| {
            if let [body] = children.as_slice() {
                bounds.set(*body);
            }
        })
    }

    pub(in crate::ui) fn sample_fluid_cover_for_capture(
        &mut self,
        time: Duration,
        cx: &mut Context<Self>,
    ) {
        self.fluid_cover.sample(time);
        cx.notify();
    }
}

impl MainView {
    pub fn player_repeat_bounds_for_capture(&self, cx: &gpui::App) -> Bounds<Pixels> {
        self.player.read(cx).layout_probe.repeat.get()
    }

    pub fn player_layout_for_capture(
        &self,
        cx: &gpui::App,
    ) -> (
        Bounds<Pixels>,
        [Bounds<Pixels>; 3],
        Bounds<Pixels>,
        Option<f64>,
    ) {
        let player = self.player.read(cx);
        let (seek, preview) = player.progress.read(cx).seek_for_capture();
        (
            player.layout_probe.body.get(),
            player.layout_probe.zones.get(),
            seek,
            preview,
        )
    }

    pub fn player_volume_for_capture(&self, cx: &gpui::App) -> (Bounds<Pixels>, f64) {
        self.player.read(cx).volume_for_capture()
    }

    pub fn fluid_track_labels_for_capture(&self, cx: &gpui::App) -> Vec<(String, String, f32)> {
        self.player.read(cx).fluid_cover.labels_for_capture()
    }

    pub fn observe_player_ticks_for_capture(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn() -> (usize, usize) + use<> {
        let observers = Rc::new(Cell::new(0));
        let ticks = Rc::new(Cell::new(0));
        let observed = observers.clone();
        let transport = cx.observe(&self.player, move |_, _, _| {
            observed.set(observed.get() + 1);
        });
        let positions = ticks.clone();
        let position = cx.subscribe(&self.player, move |_, _, _: &PositionChanged, _| {
            positions.set(positions.get() + 1);
        });
        move || {
            let _hold_subscriptions = (&transport, &position);
            (ticks.get(), observers.get())
        }
    }

    pub fn sound_state_for_capture(&self, cx: &gpui::App) -> Option<serde_json::Value> {
        let playback = &self.player.read(cx).playback;
        let source = playback.loaded_sound_source()?;
        let mode = playback.playback_mode();
        let quality = playback.audio_quality();
        if quality.is_none() && !matches!(mode, Some(crate::playback::PlaybackMode::External(_))) {
            return None;
        }
        let details = playback.sound_details();
        Some(serde_json::json!({
            "source": source.label(),
            "audio_output": playback.observed_audio_output(),
            "quality": quality.map(|quality| quality.label()),
            "codec": quality.map(|quality| &quality.codec),
            "bitrate_bps": quality.and_then(|quality| quality.bitrate_bps),
            "sample_rate_hz": quality.map(|quality| quality.sample_rate_hz),
            "playback_mode": mode,
            "capabilities": playback.playback_capabilities(),
            "position": playback.position(),
            "duration": playback.duration(),
            "time_to_sound_ms": details.time_to_sound_ms,
            "reason": details.reason,
        }))
    }

    pub fn reset_player_probe_focus_for_capture(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
    }

    pub fn play_local_with_artwork_for_capture(
        &mut self,
        id: i64,
        artwork: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        self.play_local_cover_fixture(id, [None, Some(artwork)], cx)
    }

    pub fn play_fluid_glass_transition_fixture_for_capture(
        &mut self,
        id: i64,
        first_artwork: &str,
        second_artwork: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        self.play_local_cover_fixture(id, [Some(first_artwork), Some(second_artwork)], cx)
    }

    fn play_local_cover_fixture(
        &mut self,
        id: i64,
        artworks: [Option<&str>; 2],
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        let source = Store::open_default()?
            .local_playlist(id)?
            .ok_or_else(|| std::io::Error::other("Нет локального плейлиста для проверки."))?;
        let entries = source
            .tracks
            .into_iter()
            .enumerate()
            .map(|(index, mut track)| {
                if let Some(Some(artwork)) = artworks.get(index) {
                    track.artwork = Some((*artwork).to_owned());
                }
                QueueEntry {
                    playlist: PlaylistKey::Local(id),
                    playlist_revision: None,
                    recommendations: Vec::new(),
                    index,
                    track,
                }
            })
            .collect();
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.play(entries, 0));
        });
        Ok(())
    }

    pub fn restore_mini_player_for_capture(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let geometry = Store::open_default()
            .and_then(|store| store.mini_player_geometry())
            .map_err(|error| error.to_string())?;
        self.mini_player.restore(geometry);
        cx.notify();
        Ok(())
    }

    pub fn open_mini_player_for_capture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyWindowHandle> {
        self.show_mini_player(window, cx);
        self.mini_player_window().map(gpui::AnyWindowHandle::from)
    }

    #[cfg(windows)]
    pub fn mini_player_border_for_capture(&self, cx: &gpui::App) -> Option<i32> {
        self.mini_player_window()?
            .read(cx)
            .ok()
            .map(|mini| mini.border_status)
    }

    pub fn mini_player_state_for_capture(
        &self,
        cx: &mut gpui::App,
    ) -> Option<(&'static str, Bounds<Pixels>)> {
        self.mini_player_window()?
            .update(cx, |mini, window, _| {
                (
                    mini_mode_name(mini.mode()),
                    window.window_bounds().get_bounds(),
                )
            })
            .ok()
    }

    pub fn cycle_mini_player_mode_for_capture(&self, cx: &mut Context<Self>) {
        let Some(mini) = self.mini_player_window() else {
            return;
        };
        cx.defer(move |cx| {
            let _ = mini.update(cx, |mini, window, cx| mini.cycle_mode(window, cx));
        });
    }

    pub fn toggle_mini_player_pin_for_capture(&self, cx: &mut Context<Self>) {
        let Some(mini) = self.mini_player_window() else {
            return;
        };
        cx.defer(move |cx| {
            let _ = mini.update(cx, |mini, window, cx| mini.toggle_pinned(window, cx));
        });
    }

    pub fn mini_player_pin_for_capture(&self, cx: &mut gpui::App) -> Option<(bool, bool)> {
        self.mini_player_window()?
            .update(cx, |mini, window, _| {
                let pinned = mini.pinned_for_capture();
                (pinned, crate::ui::native::topmost_for_capture(window))
            })
            .ok()
    }

    pub fn mini_player_saved_for_capture(&self) -> bool {
        !self.mini_player.is_saving()
    }

    pub fn mini_player_restored_for_capture(&self) -> bool {
        self.mini_player.restored_for_capture()
    }

    pub fn notice_for_capture(&self, cx: &gpui::App) -> Option<String> {
        self.player.read(cx).notice.clone()
    }

    pub fn playback_command_state_for_capture(&self, cx: &gpui::App) -> serde_json::Value {
        let player = self.player.read(cx);
        serde_json::json!({
            "commands": player.capture_command_count,
            "generation": player.playback_generation(),
            "queue_revision": player.queue_revision(),
            "index": player.current_index(),
            "track": player.current_entry().map(|entry| &entry.track.id),
            "position": player.position(),
            "paused": matches!(player.snapshot().status, crate::playback::Status::Paused),
            "audio_output": player.playback.observed_audio_output(),
        })
    }

    pub fn player_state_for_capture(
        &self,
        cx: &gpui::App,
    ) -> (bool, bool, Option<usize>, bool, Option<&'static str>, usize) {
        let bar = self.player.read(cx);
        (
            bar.reduced_motion,
            bar.cover_transition.is_some(),
            bar.playback.current_index(),
            bar.playback.seekable(),
            if bar.devices_open {
                Some("devices")
            } else {
                self.panel_is_open_on_queue().then_some("queue")
            },
            bar.playback.devices().len(),
        )
    }
}

fn mini_mode_name(mode: MiniPlayerMode) -> &'static str {
    match mode {
        MiniPlayerMode::Wide => "wide",
        MiniPlayerMode::Compact => "compact",
        MiniPlayerMode::Minimal => "minimal",
    }
}

#[cfg(all(test, windows))]
mod uncensored_badge {
    use std::{
        io,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use serde_json::{Value, json};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETOBJECT};

    use crate::{
        playback::{QueueEntry, SoundPreferences, SoundSource, Status},
        providers::ProviderId,
        ui::{CaptureLayout, MainView, application, open_capture_window},
    };

    use super::super::SharedRoomUserAction;

    impl MainView {
        pub(crate) fn verify_uncensored_badge_for_capture(entries: [QueueEntry; 2]) {
            let result = Arc::new(Mutex::new(None));
            let captured = Arc::clone(&result);
            application().run(move |cx| {
                cx.spawn(async move |cx| {
                    *captured.lock().unwrap() = Some(verify(cx, entries).await);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
            result.lock().unwrap().take().unwrap().unwrap();
        }
    }

    async fn verify(cx: &mut AsyncApp, entries: [QueueEntry; 2]) -> gpui::Result<()> {
        let [original, next] = entries.each_ref().map(|entry| entry.track.id.clone());
        let window = cx.update(|cx| {
            open_capture_window(
                cx,
                CaptureLayout {
                    width: 1_280.,
                    height: 800.,
                    reduced_motion: true,
                },
            )
        })?;
        let hwnd = window.update(cx, |_, window, _| -> gpui::Result<_> {
            let raw = window.window_handle().map_err(io::Error::other)?;
            let RawWindowHandle::Win32(handle) = raw.as_raw() else {
                return Err(io::Error::other("expected a Win32 player window").into());
            };
            Ok(handle.hwnd.get())
        })??;
        unsafe { SendMessageW(hwnd as _, WM_GETOBJECT, 0, -25) };

        window.update(cx, |view, window, cx| {
            view.start_local_guest_for_capture(window, cx);
            view.player.update(cx, |bar, cx| {
                bar.apply_sound_preferences(
                    &SoundPreferences {
                        prefer_uncensored: true,
                        ..SoundPreferences::default()
                    },
                    cx,
                );
                bar.command(cx, |playback| playback.play(Vec::from(entries), 0));
            });
        })?;
        let replacement = playing_badge(window, &original, cx).await?;
        let expected = crate::tr!("player.uncensored");
        if replacement["aria"]["role"] != "Label" || replacement["aria"]["label"] != expected {
            return Err(io::Error::other(format!(
                "expected the localized player-uncensored label while the replacement played; found {replacement}"
            ))
            .into());
        }
        window.update(cx, |view, _, cx| {
            view.player.update(cx, |bar, cx| {
                bar.transport(SharedRoomUserAction::Next, cx);
            });
        })?;
        let ordinary = playing_badge(window, &next, cx).await?;
        if !ordinary.is_null() {
            return Err(io::Error::other("player-uncensored stayed on the next track").into());
        }
        println!(
            "{}",
            json!({
                "scenario": "badge",
                "replacement_label": replacement["aria"]["label"],
                "next_track_has_badge": false,
            })
        );
        Ok(())
    }

    async fn playing_badge(
        window: WindowHandle<MainView>,
        track: &str,
        cx: &mut AsyncApp,
    ) -> gpui::Result<Value> {
        let deadline = Instant::now() + Duration::from_secs(14);
        loop {
            let ready = window.update(cx, |view, _, cx| {
                let player = view.player.read(cx);
                player
                    .current()
                    .is_some_and(|entry| entry.track.id == track)
                    && player.playback.status() == &Status::Playing
                    && player.position() > 0.02
                    && player.current_sound_source()
                        == Some(SoundSource::Stream(ProviderId::YandexMusic))
            })?;
            if ready {
                return AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let tree = window
                        .debug_a11y_tree_json()
                        .ok_or_else(|| io::Error::other("missing player accessibility tree"))?;
                    let tree: Value = serde_json::from_str(&tree)?;
                    let nodes = tree["nodes"]
                        .as_object()
                        .ok_or_else(|| io::Error::other("missing player accessibility nodes"))?;
                    if !nodes
                        .values()
                        .any(|node| node["element_id"] == r#"Name("player-play")"#)
                    {
                        return Err(io::Error::other("player controls were not rendered").into());
                    }
                    Ok(nodes
                        .values()
                        .find(|node| node["element_id"] == r#"Name("player-uncensored")"#)
                        .cloned()
                        .unwrap_or(Value::Null))
                })?;
            }
            if Instant::now() >= deadline {
                return Err(
                    io::Error::other(format!("timed out waiting for track {track}")).into(),
                );
            }
            cx.background_executor()
                .timer(Duration::from_millis(15))
                .await;
        }
    }
}
