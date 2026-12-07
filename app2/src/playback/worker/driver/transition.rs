use std::sync::{Arc, atomic::Ordering};
use std::time::{Duration, Instant};

use crate::storage::AudioStaging;

use super::super::super::transitions::{TransitionHandoff, TransitionPlan, TransitionPreferences};
use super::resolve::{Input, Resolved};
use super::{Driver, Event, ListeningClock, Mpv, MpvFile, Status, resolve};

const GAPLESS_PREPARE_SECS: f64 = 20.;
const MIN_FADE_SECS: f64 = 0.3;
const INCOMING_TAIL_MARGIN_SECS: f64 = 0.15;
const INCOMING_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Transitions {
    pub(super) preferences: TransitionPreferences,
    plan: Option<Box<TransitionPlan>>,
    revision: u64,
    attempted: bool,
    prepared: Option<Prepared>,
}

enum Prepared {
    Gapless {
        id: i64,
        source: Resolved,
        handoff: Option<TransitionHandoff>,
    },
    Crossfade {
        incoming: Box<Incoming>,
        source: Resolved,
    },
}

struct Incoming {
    mpv: Mpv,
    file: MpvFile,
    opened_at: Instant,
    fade: Option<(f64, f64)>,
}

impl Driver {
    pub(super) fn set_transition_preferences(
        &mut self,
        preferences: TransitionPreferences,
    ) -> Result<(), String> {
        let preferences = preferences.normalized();
        if self.transition.preferences == preferences {
            return Ok(());
        }
        self.cancel_transition();
        self.transition.preferences = preferences;
        if let Some(mpv) = &self.mpv {
            mpv.set_option(c"replaygain", self.replaygain_option())?;
        }
        Ok(())
    }

    pub(super) fn replace_transition_plan(&mut self, plan: Option<Box<TransitionPlan>>) {
        if self.transition.plan != plan {
            self.cancel_transition();
            self.transition.plan = plan;
        }
    }

    pub(super) fn ack_transition_configuration(&mut self) {
        self.transition.revision = self.frame.sequence;
    }

    pub(super) fn cancel_transition(&mut self) {
        let mut ended = false;
        if let Some(prepared) = self.transition.prepared.take()
            && let Some(mpv) = &self.mpv
        {
            let result = match prepared {
                Prepared::Gapless { id, handoff, .. } => {
                    ended = handoff.is_some();
                    mpv.remove_audio(id)
                }
                Prepared::Crossfade { .. } => mpv.set_blend_gain(1.),
            };
            if let Err(error) = result {
                self.frame.error = Some(error);
            }
        }
        self.transition.attempted = false;
        if ended && self.frame.status != Status::Idle {
            self.finish();
        }
    }

    pub(super) fn reset_transition(&mut self) {
        self.cancel_transition();
        self.transition.plan = None;
        self.frame.handoff = None;
    }

    fn transition_current(&self) -> bool {
        self.frame.generation == self.signals.requested.load(Ordering::Acquire)
            && self.transition.revision == self.signals.transition_requested.load(Ordering::Acquire)
            && !self.end_sleep_armed()
    }

    pub(super) fn guard_transition_start(&mut self, hook: u64) -> Result<(), String> {
        let Some(mpv) = &self.mpv else { return Ok(()) };
        let current = mpv.current_playlist_id();
        let planned = self.transition_current()
            && matches!(
                &self.transition.prepared,
                Some(Prepared::Gapless { id, handoff: Some(_), .. }) if Some(*id) == current
            );
        let allowed = planned
            || self
                .file
                .as_ref()
                .is_some_and(|file| Some(file.id) == current);
        let stop = if allowed {
            Ok(())
        } else {
            mpv.command(&["stop"])
        };
        let continued = mpv.continue_start(hook);
        stop.and(continued)?;
        if !allowed && self.file.is_some() {
            self.finish();
        }
        Ok(())
    }

    pub(super) fn poll_transition(&mut self) {
        if self.frame.handoff.is_some() {
            return;
        }
        if self.transition.prepared.is_some() {
            if !self.transition_current() {
                self.cancel_transition();
            } else if let Err(error) = self.poll_incoming() {
                self.cancel_transition();
                self.transition.attempted = true;
                self.frame.error = Some(error);
            }
            return;
        }
        if self.transition.attempted
            || self.frame.status != Status::Playing
            || self.listening.mpv_seek_pending()
            || self.dlna.active.is_some()
            || self.frame.renderer.is_some()
            || !self.transition_current()
        {
            return;
        }
        let Some(duration) = self.frame.duration else {
            return;
        };
        let Some(plan) = self.transition.plan.as_deref() else {
            return;
        };
        let remaining = duration - self.frame.position;
        let fade_secs = if self.output_mode.bypasses_dsp() {
            0.
        } else {
            f64::from(self.transition.preferences.crossfade_secs)
        };
        let Some(mpv) = self.mpv.as_ref() else {
            return;
        };
        let local = self.frame.source == Some(super::super::super::SoundSource::LocalFile);
        let cached = self.frame.source == Some(super::super::super::SoundSource::Cached);
        let same_album = local && plan.same_local_album;
        let gapless = same_album && (0. ..=GAPLESS_PREPARE_SECS).contains(&remaining);
        let crossfade =
            !same_album && (local || cached) && (MIN_FADE_SECS..=fade_secs).contains(&remaining);
        if !gapless && !crossfade {
            return;
        }
        let source = resolve::local_file(&plan.entry).ok().flatten().or_else(|| {
            crossfade
                .then(|| self.prefetch.as_ref()?.ready_matching(&plan.entry))
                .flatten()
        });
        let Some(source) = source else {
            return;
        };
        let Input::Mpv { url, headers } = &source.input else {
            return;
        };
        if !headers.is_empty() {
            return;
        }
        self.transition.attempted = true;
        let prepared = if gapless {
            mpv.append_audio(url).map(|id| Prepared::Gapless {
                id,
                source,
                handoff: None,
            })
        } else {
            self.prepare_incoming(url, source.lease.clone())
                .map(|incoming| Prepared::Crossfade {
                    incoming: Box::new(incoming),
                    source,
                })
        };
        match prepared {
            Ok(prepared) => self.transition.prepared = Some(prepared),
            Err(error) => self.frame.error = Some(error),
        }
    }

    pub(super) fn transition_end(&mut self) -> Result<bool, String> {
        if !self.transition_current() {
            return Ok(false);
        }
        match &self.transition.prepared {
            Some(Prepared::Gapless { .. }) => {
                let outgoing = self.outgoing_handoff();
                if outgoing.is_some() {
                    self.measured_play = None;
                }
                if let Some(Prepared::Gapless { handoff, .. }) = &mut self.transition.prepared {
                    *handoff = outgoing;
                }
                Ok(outgoing.is_some())
            }
            Some(Prepared::Crossfade { incoming, .. }) if incoming.fade.is_some() => {
                self.promote_crossfade()?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub(super) fn transition_start(&mut self, id: i64) -> Result<bool, String> {
        if !matches!(
            &self.transition.prepared,
            Some(Prepared::Gapless { id: staged, handoff: Some(_), .. }) if *staged == id
        ) {
            return Ok(false);
        }
        if !self.transition_current() {
            self.finish();
            return Ok(true);
        }
        let Some(Prepared::Gapless {
            source,
            handoff: Some(handoff),
            ..
        }) = self.transition.prepared.take()
        else {
            return Ok(false);
        };
        let file = MpvFile {
            id,
            started: true,
            loaded: false,
            paused: false,
            buffering: false,
            relay: None,
            quality_hint: None,
        };
        self.promote(file, source, handoff);
        Ok(true)
    }

    pub(super) fn pause_transition(&mut self, paused: bool) -> Result<(), String> {
        if let Some(Prepared::Crossfade { incoming, .. }) = &self.transition.prepared
            && let Err(error) = incoming
                .mpv
                .set_option(c"pause", if paused { c"yes" } else { c"no" })
        {
            self.cancel_transition();
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn transition_volume(&mut self, volume: &str) -> Result<(), String> {
        if let Some(Prepared::Crossfade { incoming, .. }) = &self.transition.prepared
            && let Err(error) = incoming.mpv.set(c"volume", volume)
        {
            self.cancel_transition();
            return Err(error);
        }
        Ok(())
    }

    fn prepare_incoming(
        &self,
        input: &str,
        lease: Option<Arc<AudioStaging>>,
    ) -> Result<Incoming, String> {
        let mpv = Mpv::open()?;
        let _ = mpv.set_option(c"audio-exclusive", self.output_mode.mpv_exclusive());
        mpv.set(c"audio-device", &self.frame.device)?;
        if mpv.string(c"audio-device").as_deref() != Some(self.frame.device.as_str()) {
            return Err("Не удалось использовать тот же аудиовыход для перехода.".into());
        }
        mpv.set(c"volume", &Self::percent(self.frame.volume).to_string())?;
        mpv.set_option(c"replaygain", self.replaygain_option())?;
        self.apply_equalizer(&mpv)?;
        self.apply_loudness(&mpv)?;
        mpv.set_blend_gain(0.)?;
        mpv.retain_staged_audio(lease);
        let id = mpv.load_with_headers(input, 0., &[])?;
        Ok(Incoming {
            mpv,
            file: MpvFile {
                id,
                started: false,
                loaded: false,
                paused: false,
                buffering: false,
                relay: None,
                quality_hint: None,
            },
            opened_at: Instant::now(),
            fade: None,
        })
    }

    fn poll_incoming(&mut self) -> Result<(), String> {
        let Some(Prepared::Crossfade { incoming, .. }) = self.transition.prepared.as_mut() else {
            return Ok(());
        };
        let paused = self.frame.status == Status::Paused;
        while let Some(event) = incoming.mpv.next_event() {
            match event {
                Event::Start(id) => incoming.file.started = id == incoming.file.id,
                Event::Loaded if incoming.file.started => incoming.file.loaded = true,
                Event::Restarted if incoming.file.loaded && incoming.fade.is_none() => {
                    if incoming.mpv.string(c"current-ao").as_ref() != self.frame.output.as_ref() {
                        return Err("Следующий трек не подтвердил тот же звуковой выход.".into());
                    }
                    let start = self.frame.position;
                    let remaining = self.frame.duration.unwrap_or(start) - start;
                    if remaining < MIN_FADE_SECS {
                        return Err("Следующий трек не загрузился вовремя для сведения.".into());
                    }
                    let fade = remaining.min(f64::from(self.transition.preferences.crossfade_secs));
                    let incoming_position = incoming.mpv.double(c"time-pos").unwrap_or_default();
                    let enough_audio = incoming.mpv.double(c"duration").is_some_and(|duration| {
                        duration - incoming_position > fade + INCOMING_TAIL_MARGIN_SECS
                    });
                    if !enough_audio {
                        self.cancel_transition();
                        self.transition.attempted = true;
                        return Ok(());
                    }
                    incoming.fade = Some((start, fade));
                }
                Event::End { id, result } if id == incoming.file.id => {
                    return Err(result
                        .err()
                        .unwrap_or_else(|| "Следующий трек закончился во время сведения.".into()));
                }
                Event::UnexpectedStop | Event::Overflow => {
                    return Err("Движок следующего трека недоступен.".into());
                }
                _ => {}
            }
        }
        let Some((start, duration)) = incoming.fade else {
            return if !paused && incoming.opened_at.elapsed() >= INCOMING_TIMEOUT {
                Err("Следующий трек не загрузился вовремя для сведения.".into())
            } else {
                Ok(())
            };
        };
        if paused {
            return Ok(());
        }
        let mix = ((self.frame.position - start) / duration).clamp(0., 1.);
        incoming.mpv.set_blend_gain(mix)?;
        if let Some(mpv) = &self.mpv {
            mpv.set_blend_gain(1. - mix)?;
        }
        if mix >= 1. {
            self.promote_crossfade()?;
        }
        Ok(())
    }

    fn promote_crossfade(&mut self) -> Result<(), String> {
        let Some(handoff) = self.outgoing_handoff() else {
            return Ok(());
        };
        let Some(Prepared::Crossfade { incoming, source }) = self.transition.prepared.take() else {
            return Ok(());
        };
        if let Err(error) = incoming.mpv.set_blend_gain(1.) {
            if let Some(mpv) = &self.mpv {
                let _ = mpv.set_blend_gain(1.);
            }
            return Err(error);
        }
        self.mpv = Some(incoming.mpv);
        self.promote(incoming.file, source, handoff);
        self.file_event(Event::Restarted)
    }

    fn outgoing_handoff(&mut self) -> Option<TransitionHandoff> {
        let entry_id = self.transition.plan.as_ref()?.id;
        self.separate_listening(Instant::now());
        Some(TransitionHandoff {
            entry_id,
            outgoing_position: self.frame.duration.unwrap_or(self.frame.position),
            outgoing_listened: self.frame.listened,
        })
    }

    fn promote(&mut self, mut file: MpvFile, source: Resolved, handoff: TransitionHandoff) {
        let Some(plan) = self.transition.plan.take() else {
            return;
        };
        self.transition.attempted = false;
        self.frame.handoff = Some(handoff);
        self.measured_play = None;
        self.listening = ListeningClock::default();
        self.frame.listened = Duration::ZERO;
        self.frame.seek_revision = 0;
        self.frame.status = Status::Loading;
        self.frame.position = 0.;
        self.frame.duration = None;
        self.frame.seekable = false;
        self.frame.completed = false;
        self.frame.sleep_halted = false;
        self.frame.output = None;
        self.frame.source = None;
        self.frame.paused_source = None;
        self.frame.uncensored = false;
        self.frame.sound = Default::default();
        file.quality_hint.clone_from(&source.quality);
        self.file = Some(file);
        self.transition_source(plan.entry, source);
    }
}

#[cfg(test)]
#[test]
fn end_timer_blocks_an_uncommitted_transition_before_and_after_ack() {
    use crate::playback::SleepTimer;

    let mut driver = Driver::default();
    assert!(driver.transition_current());

    driver
        .signals
        .transition_requested
        .store(1, Ordering::Release);
    assert!(!driver.transition_current());

    driver.frame.sequence = 1;
    driver.ack_transition_configuration();
    driver.set_sleep_timer(Some(SleepTimer::TrackEnd { generation: 0 }));
    assert!(!driver.transition_current());
}
