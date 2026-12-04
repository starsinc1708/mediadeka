use std::{
    sync::{Arc, mpsc},
    time::Instant,
};

use super::{
    Driver, Message, Status,
    cast::{Action, CastEvent, CastWorker, StopReceipt},
    dlna::{self, RemoteState, Renderer},
    resolve,
};
use crate::{
    playback::{AudioDevice, ExternalPlayback, PlaybackMode, QueueEntry, SourceStart},
    playlist::Media,
};

#[derive(Default)]
pub(super) struct DlnaOutput {
    renderers: Vec<Renderer>,
    local_devices: Vec<AudioDevice>,
    worker: Option<CastWorker>,
    stop_receipt: Option<Arc<StopReceipt>>,
    pub(super) active: Option<Active>,
    pub(super) local_entry: Option<QueueEntry>,
    pub(super) restore_paused: bool,
    pub(super) after_stop: Option<DeferredOpen>,
}

pub(super) struct DeferredOpen {
    pub(super) entry: QueueEntry,
    pub(super) position: f64,
    pub(super) started_at: Instant,
    pub(super) sender: mpsc::Sender<Message>,
    pub(super) source_start: SourceStart,
}

pub(super) struct Active {
    epoch: u64,
    renderer: String,
    volume_supported: bool,
    paused: bool,
    confirmed: bool,
    pub(super) returning: bool,
    seeked: bool,
}

impl Driver {
    pub(super) fn discover_renderers(&mut self, sender: &mpsc::Sender<Message>) {
        if self.frame.discovering_renderers {
            return;
        }
        let sender = sender.clone();
        let work = std::thread::Builder::new()
            .name("mediadeka-dlna-discovery".into())
            .spawn(move || {
                let result = dlna::discover();
                let _ = sender.send(Message::Renderers(result));
            });
        match work {
            Ok(_) => self.frame.discovering_renderers = true,
            Err(error) => self.frame.error = Some(error.to_string()),
        }
    }

    pub(super) fn renderers_discovered(&mut self, result: Result<Vec<Renderer>, String>) {
        self.frame.discovering_renderers = false;
        match result {
            Ok(mut renderers) => {
                if let Some(selected) = self.frame.renderer.as_ref()
                    && !renderers.iter().any(|renderer| &renderer.id == selected)
                    && let Some(renderer) = self
                        .dlna
                        .renderers
                        .iter()
                        .find(|renderer| &renderer.id == selected)
                {
                    renderers.push(renderer.clone());
                }
                self.dlna.renderers = renderers;
                self.refresh_devices();
            }
            Err(error) => self.frame.error = Some(error),
        }
    }

    pub(super) fn update_devices(&mut self, local: Vec<AudioDevice>) {
        self.dlna.local_devices = local;
        self.refresh_devices();
    }

    fn refresh_devices(&mut self) {
        self.frame.devices = self.dlna.local_devices.clone();
        self.frame
            .devices
            .extend(self.dlna.renderers.iter().map(|renderer| AudioDevice {
                id: renderer.id.clone(),
                label: renderer.label.clone(),
            }));
    }

    pub(super) fn select_renderer(
        &mut self,
        id: &str,
        sender: &mpsc::Sender<Message>,
    ) -> Result<(), String> {
        if self.frame.renderer.as_deref() == Some(id)
            || self
                .dlna
                .active
                .as_ref()
                .is_some_and(|active| active.renderer == id)
        {
            return Ok(());
        }
        if self.frame.status == Status::Idle {
            if !self.dlna.renderers.iter().any(|renderer| renderer.id == id) {
                return Err(crate::tr!("dlna.device-disconnected").into());
            }
            self.frame.renderer = Some(id.to_owned());
            return Ok(());
        }
        if self.dlna.local_entry.is_none() {
            return Err(crate::tr!("dlna.local-music-only").into());
        }
        if !matches!(self.frame.status, Status::Playing | Status::Paused) {
            return Err(crate::tr!("dlna.wait-for-track").into());
        }
        let paused = self.frame.status == Status::Paused;
        if self.file.is_some() {
            let mpv = self.mpv()?;
            mpv.set(c"pause", "yes")?;
            if let Some(position) = mpv.double(c"time-pos") {
                self.frame.position = position;
            }
        }
        if let Err(error) = self.start_selected_cast(id, self.frame.position, paused, sender) {
            if self.file.is_some() && !paused {
                self.mpv()?.set(c"pause", "no")?;
            }
            return Err(error);
        }
        self.separate_listening(Instant::now());
        self.listening.discontinuity();
        self.frame.status = Status::Loading;
        self.frame.seekable = false;
        Ok(())
    }

    pub(super) fn start_selected_cast(
        &mut self,
        id: &str,
        position: f64,
        paused: bool,
        sender: &mpsc::Sender<Message>,
    ) -> Result<(), String> {
        let renderer = self
            .dlna
            .renderers
            .iter()
            .find(|renderer| renderer.id == id)
            .cloned()
            .ok_or(crate::tr!("dlna.device-disconnected"))?;
        let volume_supported = renderer.supports_volume();
        let entry = self
            .dlna
            .local_entry
            .as_ref()
            .ok_or(crate::tr!("dlna.local-track-unavailable"))?;
        let Some(Media::File(path)) = &entry.track.media else {
            return Err(crate::tr!("dlna.local-music-only").into());
        };
        if self.dlna.worker.is_none() {
            self.dlna.worker = Some(CastWorker::spawn(sender.clone())?);
        }
        let epoch = self
            .dlna
            .worker
            .as_ref()
            .ok_or(crate::tr!("dlna.output-unavailable"))?
            .start(
                renderer,
                path.clone(),
                entry.track.title.clone(),
                position,
                paused,
            );
        self.dlna.active = Some(Active {
            epoch,
            renderer: id.to_owned(),
            volume_supported,
            paused,
            confirmed: false,
            returning: false,
            seeked: false,
        });
        self.dlna.stop_receipt = None;
        Ok(())
    }

    pub(super) fn cast_action(&self, action: Action) -> Result<(), String> {
        let active = self
            .dlna
            .active
            .as_ref()
            .ok_or(crate::tr!("dlna.device-unavailable"))?;
        self.dlna
            .worker
            .as_ref()
            .ok_or(crate::tr!("dlna.output-unavailable"))?
            .action(active.epoch, action)
    }

    pub(super) fn stop_cast(&mut self) -> Result<(), String> {
        self.dlna.after_stop = None;
        let receipt = self.stop_cast_for_shutdown();
        self.wait_for_cast_shutdown(receipt)
    }

    pub(super) fn stop_cast_for_video(
        &mut self,
        reply: async_channel::Sender<Result<Option<f64>, String>>,
        position: Option<f64>,
    ) -> bool {
        let active = self.dlna.active.take();
        let previous = self.dlna.stop_receipt.as_ref();
        let receipt = if let Some(receipt) = previous.filter(|receipt| receipt.pending())
            && active.as_ref().is_none_or(|active| active.returning)
        {
            Arc::clone(receipt)
        } else if (active.is_some() || previous.is_some_and(|receipt| receipt.failed()))
            && let Some(worker) = &self.dlna.worker
        {
            let receipt = worker.stop_detached();
            self.dlna.stop_receipt = Some(Arc::clone(&receipt));
            receipt
        } else {
            return false;
        };
        receipt.for_video(reply, position);
        true
    }

    pub(super) fn stop_cast_for_shutdown(&mut self) -> Option<Arc<StopReceipt>> {
        let active = self.dlna.active.take();
        let previous = self.dlna.stop_receipt.take();
        if previous.as_ref().is_some_and(|receipt| receipt.pending())
            && active.as_ref().is_none_or(|active| active.returning)
        {
            return previous;
        }
        if (active.is_some() || previous.as_ref().is_some_and(|receipt| receipt.failed()))
            && let Some(worker) = &self.dlna.worker
        {
            return Some(worker.stop_detached());
        }
        previous
    }

    pub(super) fn wait_for_cast_shutdown(
        &mut self,
        receipt: Option<Arc<StopReceipt>>,
    ) -> Result<(), String> {
        let Some(receipt) = receipt else {
            return Ok(());
        };
        let result = receipt.wait();
        if result.is_err() {
            self.dlna.stop_receipt = Some(receipt);
        }
        result
    }

    pub(super) fn return_from_cast(&mut self, id: &str) -> Result<(), String> {
        self.separate_listening(Instant::now());
        self.select_device(id)?;
        self.request_cast_stop()?;
        self.frame.renderer = None;
        Ok(())
    }

    pub(super) fn request_cast_stop(&mut self) -> Result<(), String> {
        if let Some(active) = &mut self.dlna.active
            && (!active.returning
                || !self
                    .dlna
                    .stop_receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.pending()))
        {
            let worker = self
                .dlna
                .worker
                .as_ref()
                .ok_or(crate::tr!("dlna.output-unavailable"))?;
            let (epoch, receipt) = worker.stop();
            active.epoch = epoch;
            active.returning = true;
            self.dlna.stop_receipt = Some(receipt);
        }
        Ok(())
    }

    pub(super) fn cast_event(&mut self, epoch: u64, event: CastEvent) {
        let Some(active) = self
            .dlna
            .active
            .as_mut()
            .filter(|active| active.epoch == epoch)
        else {
            return;
        };
        if active.returning && !matches!(&event, CastEvent::Stopped(_) | CastEvent::Lost { .. }) {
            return;
        }
        match event {
            CastEvent::Snapshot(snapshot) => self.cast_snapshot(snapshot),
            CastEvent::Paused(paused) => active.paused = paused,
            CastEvent::Seeked => active.seeked = true,
            CastEvent::Volume(volume) => self.frame.volume = f64::from(volume) / 100.,
            CastEvent::CommandFailed(error) => self.frame.error = Some(error),
            CastEvent::Lost {
                error,
                released: true,
            } => self.restore_local_after_cast(Some(error)),
            CastEvent::Stopped(Ok(())) => self.restore_local_after_cast(None),
            CastEvent::Stopped(Err(error))
            | CastEvent::Lost {
                error,
                released: false,
            } => {
                active.returning = true;
                self.frame.status = Status::Failed(error.clone());
                self.frame.error = Some(error);
                self.frame.output = None;
                self.frame.mode = None;
                self.frame.paused_source = None;
                self.opening = None;
            }
        }
    }

    fn cast_snapshot(&mut self, snapshot: dlna::Snapshot) {
        let Some(active) = &mut self.dlna.active else {
            return;
        };
        if matches!(snapshot.state, RemoteState::Stopped) {
            let position = self.frame.position.max(snapshot.position);
            if active.confirmed
                && !active.paused
                && position > 0.
                && self
                    .frame
                    .duration
                    .or(snapshot.duration)
                    .is_some_and(|duration| position + 2. >= duration)
            {
                self.finish();
            } else {
                self.restore_local_after_cast(Some(crate::tr!("dlna.playback-interrupted").into()));
            }
            return;
        }
        let buffering = matches!(snapshot.state, RemoteState::Buffering);
        if !active.confirmed {
            if buffering {
                return;
            }
            active.confirmed = true;
            let renderer = active.renderer.clone();
            let volume = active.volume_supported;
            if self.file.take().is_some()
                && let Err(error) = self.mpv().and_then(|mpv| mpv.command(&["stop"]))
            {
                self.mpv = None;
                self.fail(error.into());
                return;
            }
            self.opening = None;
            self.frame.renderer = Some(renderer.clone());
            self.frame.mode = Some(PlaybackMode::External(ExternalPlayback::Renderer {
                volume,
            }));
            self.frame.output = Some(renderer);
            self.frame.duration = self.frame.duration.or_else(|| {
                self.dlna
                    .local_entry
                    .as_ref()?
                    .track
                    .duration
                    .map(f64::from)
            });
            self.frame.sound.quality = None;
            self.frame.sound.decoded_signal = None;
            self.frame.sound.output_signal = None;
        }
        let Some(active) = &mut self.dlna.active else {
            return;
        };
        self.frame.position = snapshot.position;
        self.frame.duration = snapshot.duration.or(self.frame.duration);
        self.frame.seekable = snapshot.seekable;
        self.listening
            .cast_position(std::mem::take(&mut active.seeked), Instant::now());
        if !buffering {
            active.paused = matches!(snapshot.state, RemoteState::Paused);
        }
        let paused = active.paused;
        self.update_status(paused, buffering);
    }

    fn restore_local_after_cast(&mut self, error: Option<String>) {
        let Some(active) = self.dlna.active.take() else {
            return;
        };
        self.separate_listening(Instant::now());
        self.frame.renderer = None;
        self.listening.discontinuity();
        if let Some(deferred) = self.dlna.after_stop.take() {
            if let Err(failure) = self.open(
                deferred.entry,
                deferred.position,
                deferred.started_at,
                &deferred.sender,
                deferred.source_start,
            ) {
                self.fail(failure.into());
            }
            self.frame.error = error;
            return;
        }
        let restored = if self.file.is_some() {
            let paused = active.paused;
            self.mpv()
                .and_then(|mpv| {
                    mpv.set(c"pause", if paused { "yes" } else { "no" })?;
                    Ok((
                        mpv.flag(c"seekable").unwrap_or(false),
                        mpv.playback_output(),
                    ))
                })
                .map(|(seekable, output)| {
                    self.frame.mode = Some(PlaybackMode::Internal);
                    self.frame.output = output;
                    self.frame.seekable = seekable;
                    self.update_status(paused, false);
                })
        } else {
            self.frame.status = Status::Loading;
            self.frame.mode = None;
            self.frame.output = None;
            self.frame.seekable = false;
            self.dlna.restore_paused = active.paused;
            self.dlna
                .local_entry
                .as_ref()
                .ok_or_else(|| crate::tr!("dlna.local-track-unavailable").to_owned())
                .and_then(resolve::local_file)
                .and_then(|local| {
                    local.ok_or_else(|| crate::tr!("dlna.local-track-unavailable").to_owned())
                })
                .and_then(|local| self.load(local))
        };
        match restored {
            Ok(()) => self.frame.error = error,
            Err(error) => {
                self.dlna.restore_paused = false;
                self.fail(error.into());
            }
        }
    }
}

#[cfg(test)]
#[test]
fn remote_stop_completes_only_at_the_end_of_the_track() {
    for (position, completed) in [(25., false), (99., true)] {
        let mut driver = Driver::default();
        driver.dlna.active = Some(Active {
            epoch: 1,
            renderer: "dlna:fixture".into(),
            volume_supported: true,
            paused: false,
            confirmed: true,
            returning: false,
            seeked: false,
        });
        driver.frame.status = Status::Playing;
        driver.frame.position = position;
        driver.frame.duration = Some(100.);
        driver.cast_event(
            1,
            CastEvent::Snapshot(dlna::Snapshot {
                position: 0.,
                duration: Some(100.),
                seekable: false,
                state: RemoteState::Stopped,
            }),
        );
        assert_eq!(driver.frame.completed, completed);
        assert_eq!(
            driver.frame.position,
            if completed { 100. } else { position }
        );
        assert!(driver.dlna.active.is_none());
    }
}

#[cfg(test)]
#[test]
fn remote_output_waits_for_the_first_confirmed_snapshot() {
    let mut driver = Driver::default();
    driver.dlna.active = Some(Active {
        epoch: 1,
        renderer: "dlna:fixture".into(),
        volume_supported: false,
        paused: false,
        confirmed: false,
        returning: false,
        seeked: false,
    });
    driver.frame.status = Status::Loading;
    let snapshot = |state| {
        CastEvent::Snapshot(dlna::Snapshot {
            position: 11.,
            duration: Some(90.),
            seekable: true,
            state,
        })
    };
    driver.cast_event(1, snapshot(RemoteState::Buffering));
    assert_eq!(driver.frame.status, Status::Loading);
    assert!(driver.frame.renderer.is_none());
    assert!(driver.frame.mode.is_none());
    assert!(driver.frame.output.is_none());

    driver.cast_event(1, snapshot(RemoteState::Playing));
    assert_eq!(driver.frame.status, Status::Playing);
    assert_eq!(
        driver.frame.mode,
        Some(PlaybackMode::External(ExternalPlayback::Renderer {
            volume: false,
        }))
    );
    assert_eq!(driver.frame.output.as_deref(), Some("dlna:fixture"));
    assert_eq!(driver.frame.position, 11.);
    assert!(driver.frame.seekable);
}

#[cfg(test)]
#[test]
fn next_local_track_waits_for_a_new_stop_ack_after_selecting_the_pc() {
    use std::time::Duration;

    use crate::playlist::{PlaylistKey, PlaylistTrack};

    let (sender, events) = mpsc::channel();
    let mut driver = Driver::default();
    driver.dlna.worker = Some(CastWorker::spawn(sender.clone()).unwrap());
    driver.dlna.active = Some(Active {
        epoch: 0,
        renderer: "dlna:fixture".into(),
        volume_supported: true,
        paused: false,
        confirmed: true,
        returning: false,
        seeked: false,
    });
    driver.request_cast_stop().unwrap();
    let first = driver.dlna.active.as_ref().unwrap().epoch;
    let old = events.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(
        matches!(old, Message::Cast { epoch, event: CastEvent::Stopped(Ok(())) } if epoch == first)
    );

    let entry = QueueEntry {
        playlist: PlaylistKey::Local(1),
        playlist_revision: None,
        index: 1,
        track: PlaylistTrack {
            id: "next-local".into(),
            title: "Следующий трек".into(),
            artist: String::new(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: None,
            album_ref: None,
            artwork: None,
            added: None,
            duration: None,
            media: Some(Media::File("fixture.wav".into())),
        },
        recommendations: Vec::new(),
    };
    driver
        .open(entry, 0., Instant::now(), &sender, SourceStart::default())
        .unwrap();
    assert!(driver.file.is_none());
    assert_eq!(
        driver.dlna.after_stop.as_ref().unwrap().entry.track.id,
        "next-local"
    );
    let latest = driver.dlna.active.as_ref().unwrap().epoch;
    assert_ne!(latest, first);
    let new = events.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(
        matches!(new, Message::Cast { epoch, event: CastEvent::Stopped(Ok(())) } if epoch == latest)
    );
}

#[cfg(test)]
#[test]
fn unconfirmed_dlna_stop_does_not_open_an_explicit_source() {
    use std::{fs, time::Duration};

    use crate::playback::{SourceKey, SourcePreference, tests::entry};

    let remote = dlna::tests::Receiver::start();
    let renderer = remote.renderer();
    let renderer_id = renderer.id.clone();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("track.wav");
    fs::write(&file, b"RIFF data").unwrap();
    let (sender, events) = mpsc::channel();
    let mut driver = Driver::default();
    driver.dlna.renderers.push(renderer);
    let entry = entry(0, Some(Media::File(file.clone())));
    driver.dlna.local_entry = Some(entry.clone());
    driver
        .start_selected_cast(&renderer_id, 0., false, &sender)
        .unwrap();
    let Message::Cast {
        epoch,
        event: event @ CastEvent::Snapshot(_),
    } = events.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected a confirmed DLNA playback snapshot");
    };
    driver.cast_event(epoch, event);

    let (arrived, release) = remote.gate_stop();
    driver
        .open(
            entry,
            0.,
            Instant::now(),
            &sender,
            SourceStart {
                preference: SourcePreference::Only(SourceKey::Local(file)),
                paused: false,
            },
        )
        .unwrap();
    arrived.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(false).unwrap();
    let Message::Cast {
        epoch,
        event: event @ CastEvent::Stopped(Err(_)),
    } = events.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected an unconfirmed DLNA stop");
    };
    driver.cast_event(epoch, event);

    assert!(matches!(driver.frame.status, Status::Failed(_)));
    assert!(driver.dlna.after_stop.is_some());
    assert!(driver.dlna.active.as_ref().unwrap().returning);
    assert!(driver.file.is_none());

    driver.request_cast_stop().unwrap();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(2)).unwrap(),
        Message::Cast {
            event: CastEvent::Stopped(Ok(())),
            ..
        }
    ));
    assert_eq!(remote.stops(), 1);
}

#[cfg(test)]
#[test]
fn video_and_shutdown_wait_for_the_pending_dlna_stop_and_retry_an_error() {
    use std::{fs, time::Duration};

    use crate::playback::tests::entry;

    let remote = dlna::tests::Receiver::start();
    let renderer = remote.renderer();
    let renderer_id = renderer.id.clone();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("track.wav");
    fs::write(&file, b"RIFF data").unwrap();
    let (sender, events) = mpsc::channel();
    let mut driver = Driver::default();
    driver.dlna.renderers.push(renderer);
    driver.dlna.local_entry = Some(entry(0, Some(Media::File(file))));
    driver
        .start_selected_cast(&renderer_id, 0., false, &sender)
        .unwrap();
    let Message::Cast {
        epoch,
        event: event @ CastEvent::Snapshot(_),
    } = events.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected a confirmed DLNA playback snapshot");
    };
    driver.cast_event(epoch, event);

    let address = remote.relay_address();
    let (arrived, release) = remote.gate_stop();
    driver.request_cast_stop().unwrap();
    arrived.recv_timeout(Duration::from_secs(2)).unwrap();
    let (reply, video) = async_channel::bounded(1);
    assert!(driver.stop_cast_for_video(reply, Some(0.)));
    let shutdown = driver.stop_cast_for_shutdown().unwrap();
    assert!(shutdown.pending());
    assert!(matches!(
        video.try_recv(),
        Err(async_channel::TryRecvError::Empty)
    ));

    release.send(false).unwrap();
    let error = driver.wait_for_cast_shutdown(Some(shutdown)).unwrap_err();
    assert_eq!(video.recv_blocking().unwrap(), Err(error));
    assert_eq!(remote.stops(), 0);
    dlna::tests::assert_relay_closed(address);

    let retry = driver.stop_cast_for_shutdown();
    assert!(retry.is_some());
    driver.wait_for_cast_shutdown(retry).unwrap();
    assert_eq!(remote.stops(), 1);
}
