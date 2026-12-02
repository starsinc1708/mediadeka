use std::{
    env, fs,
    io::{self, BufWriter, Write as _},
    path::Path,
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, FrameEvent, FrameTimingCollector, InputEvent as _, ScrollDelta,
    ScrollWheelEvent, WindowHandle, point, px,
};
use mediadeka::MainView;
use serde::Serialize;
use serde_json::json;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::{GetCurrentProcess, GetProcessHandleCount},
};

use super::{Sample, Visibility, await_state, fixture, percentiles, require, sample};
use crate::Scene;

const TRACKS: usize = 512;
const CYCLE_INTERVAL: Duration = Duration::from_secs(1);
const SIZES: [Scene; 2] = [
    Scene {
        name: "soak-compact",
        width: 800.,
        height: 400.,
        dpi: 96,
        reduced: false,
    },
    Scene {
        name: "soak-wide",
        width: 1100.,
        height: 700.,
        dpi: 96,
        reduced: false,
    },
];

pub(super) struct Workload {
    seconds: u32,
    playlist: i64,
}

impl Workload {
    pub(super) fn prepare(profile: &Path) -> gpui::Result<Option<Self>> {
        let seconds = match env::var("MEDIADEKA_VISIBILITY_SOAK_SECONDS") {
            Err(env::VarError::NotPresent) => return Ok(None),
            other => other?.parse::<u32>()?,
        };
        require(
            (1..=3600).contains(&seconds),
            "Длительность смешанного прогона должна быть от 1 до 3600 секунд.".into(),
        )?;
        let source = profile.join("soak-track-000.wav");
        fixture::write_wave(&source, fixture::WAVEFORM_TONE_HZ, 1)?;
        let mut tracks = vec![source.clone()];
        for track in 1..TRACKS {
            let path = profile.join(format!("soak-track-{track:03}.wav"));
            fs::hard_link(&source, &path)?;
            tracks.push(path);
        }
        Ok(Some(Self {
            seconds,
            playlist: mediadeka::seed_playlist_capture(profile, &tracks)?,
        }))
    }

    pub(super) fn audio_seconds(&self) -> u32 {
        self.seconds + 120
    }

    pub(super) fn record_to(self, output: &Path) -> io::Result<Soak> {
        Ok(Soak {
            workload: self,
            started: Instant::now(),
            cycles: 0,
            samples: BufWriter::new(fs::File::create(output.join("soak-samples.jsonl"))?),
        })
    }
}

pub(super) struct Soak {
    workload: Workload,
    started: Instant,
    cycles: usize,
    samples: BufWriter<fs::File>,
}

impl Soak {
    pub(super) fn record(&mut self, phase: &str, state: &Sample) -> gpui::Result<()> {
        let (working_set, private, dedicated_gpu) = MainView::process_memory_for_capture();
        let process = unsafe { GetCurrentProcess() };
        let mut handles = 0;
        let handle_count =
            (unsafe { GetProcessHandleCount(process, &mut handles) } != 0).then_some(handles);
        serde_json::to_writer(
            &mut self.samples,
            &json!({
                "pid": std::process::id(),
                "phase": phase,
                "elapsed_ms": self.started.elapsed().as_millis(),
                "cycle": self.cycles,
                "working_set_bytes": working_set,
                "private_bytes": private,
                "dedicated_gpu_bytes": dedicated_gpu,
                "handle_count": handle_count,
                "state": state,
            }),
        )?;
        self.samples.write_all(b"\n")?;
        self.samples.flush()?;
        Ok(())
    }

    pub(super) async fn mix(
        &mut self,
        window: WindowHandle<MainView>,
        handle: HWND,
        collector: &mut FrameTimingCollector,
        output: &Path,
        cx: &mut AsyncApp,
    ) -> gpui::Result<()> {
        let raw: AnyWindowHandle = window.into();
        let started = Instant::now();
        let duration = Duration::from_secs(u64::from(self.workload.seconds));
        let initial = sample_live_audio(window, handle, cx).await?;
        let mut previous_position = initial.position_seconds;
        let mut draw_times = Vec::new();
        let mut presents = 0;
        let _ = collector.collect_unseen();
        self.record("mixed", &initial)?;
        while started.elapsed() < duration {
            let cycle = Instant::now();
            let scene = SIZES[self.cycles % SIZES.len()];
            resize(raw, scene, cx).await?;
            scroll_playlist(window, self.workload.playlist, cx).await?;
            open_history(window, cx).await?;
            let dwell = CYCLE_INTERVAL.saturating_sub(cycle.elapsed());
            if !dwell.is_zero() {
                cx.background_executor().timer(dwell).await;
            }
            let state = sample_live_audio(window, handle, cx).await?;
            require(
                state.position_seconds >= previous_position,
                "Во время нагрузки позиция WAV пошла назад.".into(),
            )?;
            previous_position = state.position_seconds;
            self.cycles += 1;
            for event in collector.collect_unseen() {
                match event {
                    FrameEvent::Draw(frame) if frame.window_id == raw.window_id() => {
                        draw_times.push(frame.draw_duration().as_secs_f64() * 1000.);
                    }
                    FrameEvent::Present(frame) if frame.window_id == raw.window_id() => {
                        presents += 1;
                    }
                    _ => {}
                }
            }
            self.record("mixed", &state)?;
        }
        let elapsed = started.elapsed();
        let playback_advance = previous_position - initial.position_seconds;
        require(
            self.cycles > 0 && !draw_times.is_empty() && presents > 0,
            "Нагрузка должна завершить цикл и предъявить кадры.".into(),
        )?;
        require(
            playback_advance >= elapsed.as_secs_f64() * 0.9,
            format!(
                "Звук продвинулся на {playback_advance:.2} с за {:.2} с.",
                elapsed.as_secs_f64()
            ),
        )?;
        resize(raw, SIZES[1], cx).await?;
        let _ = collector.collect_unseen();
        let draws = draw_times.len();
        let summary = json!({
            "pid": std::process::id(),
            "target_seconds": self.workload.seconds,
            "elapsed_ms": elapsed.as_millis(),
            "cycles": self.cycles,
            "tracks": TRACKS,
            "draws": draws,
            "presents": presents,
            "draw_cpu_percentiles_ms": percentiles(draw_times),
            "playback_start_seconds": initial.position_seconds,
            "playback_end_seconds": previous_position,
        });
        fs::write(
            output.join("soak.json"),
            serde_json::to_vec_pretty(&summary)?,
        )?;
        println!("visibility soak: {summary}");
        Ok(())
    }
}

pub(super) async fn sample_live_audio(
    window: WindowHandle<MainView>,
    handle: HWND,
    cx: &mut AsyncApp,
) -> gpui::Result<Sample> {
    await_state(window, handle, cx, |state| Visibility::Active.ready(state)).await
}

#[derive(Serialize)]
pub(super) struct AudioObservation {
    fresh_after_us: u128,
    deadline_us: u128,
    sample_started_us: u128,
    sample_completed_us: u128,
}

pub(super) async fn observe_audio_interval(
    window: WindowHandle<MainView>,
    handle: HWND,
    began: Instant,
    duration: Duration,
    cx: &mut AsyncApp,
) -> gpui::Result<AudioObservation> {
    let deadline = began + duration;
    let fresh_after = began + Duration::from_secs(1);
    let timer = cx.background_executor().clone();
    let mut observation = None;
    loop {
        let sample_started = Instant::now();
        if sample_started >= deadline {
            break;
        }
        let state = sample(window, handle, cx)?;
        let sample_completed = Instant::now();
        require(
            state.visible_active() && state.playing,
            "Видимое окно или воспроизведение остановилось в измеряемой фазе.".into(),
        )?;
        if observation.is_none()
            && sample_started >= fresh_after
            && sample_completed <= deadline
            && Visibility::Active.ready(&state)
        {
            observation = Some(AudioObservation {
                fresh_after_us: (fresh_after - began).as_micros(),
                deadline_us: (deadline - began).as_micros(),
                sample_started_us: (sample_started - began).as_micros(),
                sample_completed_us: (sample_completed - began).as_micros(),
            });
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        timer.timer(remaining.min(Duration::from_millis(100))).await;
    }
    observation.ok_or_else(|| {
        io::Error::other("В измеряемой фазе не получен свежий ненулевой сигнал WASAPI.").into()
    })
}

pub(super) async fn open_history(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    window.update(cx, |view, window, cx| {
        view.open_history_for_capture(window, cx)
    })?;
    super::super::wait(cx, "история загружена", |cx| {
        window.update(cx, |view, _, _| {
            view.history_ready_for_capture().then_some(())
        })
    })
    .await
}

async fn resize(raw: AnyWindowHandle, scene: Scene, cx: &mut AsyncApp) -> gpui::Result<()> {
    super::super::resize::resize(raw, scene, cx)?;
    super::super::wait(cx, scene.name, |cx| {
        raw.update(cx, |_, window, _| {
            let size = window.viewport_size();
            (size.width == px(scene.width) && size.height == px(scene.height)).then_some(())
        })
    })
    .await
}

async fn scroll_playlist(
    window: WindowHandle<MainView>,
    playlist: i64,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw: AnyWindowHandle = window.into();
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(playlist, window, cx);
    })?;
    let (bounds, offset, extent) = super::super::wait(
        cx,
        "прокручиваемый локальный плейлист",
        |cx| {
            window.update(cx, |view, _, _| {
                let (bounds, offset, extent) = view.playlist_scroll_bounds_for_capture();
                (view.playlist_status_for_capture() == Some(Ok(TRACKS))
                    && bounds.size.height > px(32.)
                    && extent > 1024.)
                    .then_some((bounds, offset, extent))
            })
        },
    )
    .await?;
    let displacement = if (extent - offset) <= 16. {
        640.
    } else {
        -640.
    };
    raw.update(cx, |_, window, cx| {
        window.dispatch_event(
            ScrollWheelEvent {
                position: point(bounds.center().x, bounds.bottom() - px(16.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(displacement))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })?;
    super::super::wait(
        cx,
        "прокрутка локального плейлиста",
        |cx| {
            window.update(cx, |view, _, _| {
                let (_, current, _) = view.playlist_scroll_bounds_for_capture();
                ((current - offset).abs() > 1.).then_some(())
            })
        },
    )
    .await
}
