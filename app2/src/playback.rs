mod dlna;
mod mpv;
mod soloist;
pub(crate) use soloist::probe_managed_soloist;
mod worker;

pub(crate) mod autoeq;
mod capabilities;
mod collection;
pub(crate) mod eq_response;
mod output;
mod play_intent;
pub(crate) use play_intent::PlayIntent;
mod quality;
pub(crate) use quality::validate_acquired_audio;
mod queue;
mod queue_resume;
mod relay;
mod shared_room;
mod sleep;
mod sound_preferences;
mod source_choice;
mod transitions;
pub(crate) mod video;

#[cfg(test)]
mod tests;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use crate::playlist::{Media, PlaylistKey, PlaylistTrack};
use crate::providers::ProviderId;
pub(crate) use capabilities::{AudioSupport, ExternalPlayback, PlaybackCapabilities, PlaybackMode};
use collection::CollectionListening;
pub(crate) use collection::{
    CollectionKey, CollectionPlan, CollectionProgress, CollectionProgressUpdate,
};
pub(crate) use output::OutputMode;
pub(crate) use quality::{AudioQuality, SignalFormat};
use queue::{Placement, Queue};
pub(crate) use queue_resume::{QueueResume, QueueResumePlan, QueueResumeUpdate};
pub(crate) use shared_room::SharedRoomAudio;
pub(crate) use sleep::SleepTimer;
pub(crate) use sound_preferences::{
    AudioSource, EqBand, EqPreset, EqualizerSettings, MAX_BANDS, Normalization,
    PlaybackPreferences, SoundPreferences,
};
use source_choice::SourceStart;
pub(crate) use source_choice::{
    SourceFallback, SourceKey, SourceOption, SourcePreference, SourcePriority,
};
pub(crate) use transitions::{ReplayGain, TransitionPreferences};
use transitions::{TransitionHandoff, TransitionPlan, same_local_album};
pub(crate) use worker::available_sources;
use worker::{Command, Frame, Worker};

const DEFAULT_AUDIO_DEVICE: &str = "auto";
const PREFETCH_TAIL: Duration = Duration::from_secs(20);
const MAX_PREPARATION_ENTRIES: usize = 2;

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct RecommendationOrigin {
    pub provider: ProviderId,
    pub playlist_id: String,
    pub playlist: String,
}

#[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct QueueEntry {
    pub playlist: PlaylistKey,
    pub playlist_revision: Option<u64>,
    pub index: usize,
    pub track: PlaylistTrack,
    pub recommendations: Vec<RecommendationOrigin>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PreparationStatus {
    Waiting,
    Preparing,
    SourceReady,
    AudioReady,
    Unavailable,
}

#[derive(Clone, PartialEq)]
pub(crate) struct UpcomingPreparation {
    pub entry: QueueEntry,
    pub status: PreparationStatus,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct PreparationRevision {
    queue: u64,
    source: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct QueuePlaybackRevision {
    replacement: u64,
    selection: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ContinuationPoint {
    pub queue: u64,
    generation: u64,
}

impl QueueEntry {
    pub(crate) fn is_playable(&self) -> bool {
        can_resolve(&self.playlist, &self.track)
    }

    pub(crate) fn same_recording(&self, other: &Self) -> bool {
        self.playlist.connected_source() == other.playlist.connected_source()
            && self.track.id == other.track.id
            && self.track.media == other.track.media
    }

    pub(crate) fn library_file(&self) -> Option<&str> {
        (matches!(self.playlist, PlaylistKey::Local(id) if id > 0)
            && matches!(&self.track.media, Some(Media::File(path)) if path.as_os_str() == self.track.id.as_str()))
        .then_some(self.track.id.as_str())
    }
}

pub(crate) fn can_resolve(key: &PlaylistKey, track: &PlaylistTrack) -> bool {
    if is_opensubsonic_track(key, track) {
        return matches!(
            key.connected_source(),
            Some((ProviderId::OpenSubsonic, Some(profile))) if !profile.is_empty()
        ) && crate::music::sound::recording(key, track).is_some();
    }
    track.media.is_some() || crate::music::sound::recording(key, track).is_some()
}

pub(crate) fn is_opensubsonic_track(key: &PlaylistKey, track: &PlaylistTrack) -> bool {
    matches!(
        track.media,
        Some(Media::Provider {
            provider: ProviderId::OpenSubsonic,
            ..
        })
    ) || (track.media.is_none() && key.provider() == Some(ProviderId::OpenSubsonic))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SoundSource {
    LocalFile,
    Cached,
    Download(ProviderId),
    Soloist,
    Stream(ProviderId),
    Link,
}

impl SoundSource {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LocalFile => crate::tr!("sound.local-file"),
            Self::Cached => crate::tr!("sound.profile-cache"),
            Self::Download(ProviderId::Jellyfin) => crate::tr!("sound.jellyfin-original"),
            Self::Download(ProviderId::SoundCloud) => crate::tr!("sound.soundcloud-original"),
            Self::Download(provider) => provider.display_name(),
            Self::Soloist => "Spotify Soloist",
            Self::Stream(ProviderId::Spotify) => crate::tr!("sound.spotify-stream"),
            Self::Stream(ProviderId::YandexMusic) => crate::tr!("sound.yandex-stream"),
            Self::Stream(ProviderId::SoundCloud) => crate::tr!("sound.soundcloud-stream"),
            Self::Stream(ProviderId::YouTubeMusic) => crate::tr!("sound.youtube-stream"),
            Self::Stream(ProviderId::Jellyfin) => crate::tr!("sound.jellyfin-stream"),
            Self::Stream(ProviderId::OpenSubsonic) => crate::tr!("sound.opensubsonic-stream"),
            Self::Link => crate::tr!("sound.link-stream"),
        }
    }

    pub(crate) fn provider(self) -> Option<ProviderId> {
        match self {
            Self::Stream(provider) | Self::Download(provider) => Some(provider),
            Self::Soloist => Some(ProviderId::Spotify),
            Self::LocalFile | Self::Cached | Self::Link => None,
        }
    }

    pub(crate) fn live_provider(self) -> Option<ProviderId> {
        match self {
            Self::Stream(provider) => Some(provider),
            Self::Soloist => Some(ProviderId::Spotify),
            Self::LocalFile | Self::Cached | Self::Download(_) | Self::Link => None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct SoundDetails {
    pub quality: Option<AudioQuality>,
    #[serde(default)]
    pub decoded_signal: Option<SignalFormat>,
    #[serde(default)]
    pub output_signal: Option<SignalFormat>,
    pub time_to_sound_ms: Option<u64>,
    pub reason: Option<String>,
    #[serde(skip)]
    pub audio_profile: Option<String>,
    #[serde(skip)]
    pub source_fallback: Option<SourceFallback>,
    #[serde(skip)]
    strict_source: Option<source_choice::StrictRetry>,
}

/// The first frame of a generation that actually produced sound.
#[derive(Clone)]
pub(crate) struct SoundStarted {
    pub generation: u64,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub entry: QueueEntry,
    pub source: SoundSource,
    #[cfg(test)]
    pub details: SoundDetails,
}

#[derive(Clone)]
pub(crate) struct ListeningStart {
    pub id: String,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub repeated: bool,
    pub entry: QueueEntry,
    pub source: SoundSource,
    pub details: SoundDetails,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListeningOutcome {
    #[default]
    Partial,
    Completed,
    Skipped,
}

#[derive(Clone)]
pub(crate) enum ListeningEvent {
    Started(Box<ListeningStart>),
    Finished {
        id: String,
        outcome: ListeningOutcome,
    },
}

#[derive(Clone, Copy)]
enum ListeningLaunch {
    Ordinary,
    Skip,
    Repeat,
}

pub(crate) struct SoundCacheChanged;

#[derive(Clone)]
pub(crate) struct ListeningCheckpoint {
    pub play_id: String,
    pub day: chrono::NaiveDate,
    pub listened_ms: u64,
    pub playlist: PlaylistKey,
    pub track: PlaylistTrack,
    pub account: Option<crate::storage::Account>,
    pub metadata_account: Option<crate::storage::Account>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ListeningSample {
    pub generation: u64,
    pub phase: ListeningPhase,
    pub position: f64,
    pub duration: Option<f64>,
    pub listened: Duration,
    pub seek_revision: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ListeningPhase {
    Playing,
    Paused,
    Buffering,
    Ended,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PollChange {
    None,
    Position,
    Transport,
}

pub(crate) type VideoAudioStop = async_channel::Receiver<Result<Option<f64>, String>>;
pub(crate) type ListeningStop = async_channel::Receiver<Result<(), String>>;

pub(crate) struct StationTrackEnded {
    pub entry: QueueEntry,
    pub source: Option<SoundSource>,
    pub seconds: f64,
    pub skipped: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Status {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AudioDevice {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default)]
pub(crate) struct Playback {
    #[cfg(any(test, feature = "capture"))]
    silent_capture: bool,
    #[cfg(any(test, feature = "capture"))]
    silent_pause_attempts: u64,
    #[cfg(any(test, feature = "capture"))]
    silent_volume_commands: Vec<f64>,
    worker: Option<Worker>,
    listening_events: Vec<ListeningEvent>,
    listening_checkpoints: Vec<ListeningCheckpoint>,
    queue: Queue,
    shared_room: Option<shared_room::SharedRoom>,
    queued_selection_revision: u64,
    intent_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    frame: Frame,
    equalizer: EqualizerSettings,
    normalization: Normalization,
    generation: u64,
    sequence: u64,
    sleep_update_sequence: Option<u64>,
    automatic_start_from: Option<usize>,
    repeat: Repeat,
    reported_generation: Option<u64>,
    recommendation_started_at: Option<i64>,
    started: Option<SoundStarted>,
    completed_listening: Option<ListeningSample>,
    station_ended: Option<StationTrackEnded>,
    collection: Option<CollectionListening>,
    collection_update: Option<CollectionProgressUpdate>,
    prefetched_near_end: bool,
    prefer_uncensored: bool,
    playback: PlaybackPreferences,
    source_priority: SourcePriority,
    source_profile: Option<String>,
    source_revision: u64,
    explicit_source: Option<(u64, SourceOption, bool)>,
    transition_preferences: TransitionPreferences,
    output_mode: OutputMode,
    output_mode_request_sequence: Option<u64>,
    bit_perfect_volume: Option<f64>,
    requested_volume: Option<f64>,
    resume_position: Option<f64>,
    video_holds_audio: bool,
}

impl Playback {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn without_audio_worker() -> Self {
        Self {
            silent_capture: true,
            ..Self::default()
        }
    }

    #[cfg(feature = "capture")]
    pub(crate) fn silent_capture_state(&mut self, playing: bool) {
        use crate::playlist::PlaylistTrack;
        use queue_resume::{QueueResumePlan, ResumeEntry};
        assert!(self.worker.is_none());
        self.silent_capture = true;
        self.silent_pause_attempts = 0;
        self.silent_volume_commands.clear();
        let entries = (0..2)
            .map(|index| ResumeEntry {
                entry: QueueEntry {
                    playlist: PlaylistKey::Local(1),
                    playlist_revision: None,
                    index,
                    recommendations: Vec::new(),
                    track: PlaylistTrack {
                        id: format!("fixture-{index}"),
                        title: format!("Track {}", index + 1),
                        artist: "Fixture Artist".into(),
                        artists: Vec::new(),
                        artist_credits: Vec::new(),
                        album: None,
                        album_ref: None,
                        artwork: None,
                        added: None,
                        duration: Some(240),
                        media: None,
                    },
                },
                autoplay: false,
            })
            .collect();
        self.queue.restore(
            QueueResumePlan::new(entries, vec![0, 1], true, 0, 1),
            Some(0),
        );
        self.repeat = Repeat::All;
        self.frame.status = if playing {
            Status::Playing
        } else {
            Status::Paused
        };
        self.frame.position = if playing { 120. } else { 90. };
        self.frame.duration = Some(240.);
        self.frame.volume = 0.6;
        self.frame.seekable = true;
    }

    #[cfg(feature = "capture")]
    pub(crate) fn silent_pause_attempts(&self) -> u64 {
        self.silent_pause_attempts
    }

    #[cfg(feature = "capture")]
    pub(crate) fn silent_volume_commands(&self) -> &[f64] {
        &self.silent_volume_commands
    }

    pub(crate) fn status(&self) -> &Status {
        &self.frame.status
    }

    pub(crate) fn sound_source(&self) -> Option<&SoundSource> {
        self.frame.source.as_ref()
    }

    pub(crate) fn loaded_sound_source(&self) -> Option<&SoundSource> {
        self.sound_source().or(self.frame.paused_source.as_ref())
    }

    pub(crate) fn preparation(&self) -> &[UpcomingPreparation] {
        if self.frame.preparation_revision == self.preparation_revision()
            && self.upcoming().take(self.prefetch_count()).eq(self
                .frame
                .preparation
                .iter()
                .map(|item| &item.entry))
        {
            &self.frame.preparation
        } else {
            &[]
        }
    }

    pub(crate) fn prefetch_count(&self) -> usize {
        usize::from(self.playback.prefetch_count).min(MAX_PREPARATION_ENTRIES)
    }

    pub(crate) fn is_uncensored(&self) -> bool {
        self.frame.generation == self.generation
            && self.frame.uncensored
            && self.frame.source.is_some()
            && matches!(
                self.frame.status,
                Status::Playing | Status::Paused | Status::Loading
            )
    }

    pub(crate) fn set_prefer_uncensored(&mut self, prefer: bool) {
        if self.prefer_uncensored != prefer {
            self.prefer_uncensored = prefer;
            self.invalidate_preparation();
        }
    }

    pub(crate) fn set_playback_preferences(&mut self, settings: PlaybackPreferences) {
        if self.playback != settings {
            self.playback = settings;
            self.invalidate_preparation();
        }
    }

    pub(crate) fn set_source_priority(&mut self, priority: SourcePriority, profile: Option<&str>) {
        if self.source_priority == priority && self.source_profile.as_deref() == profile {
            return;
        }
        self.source_priority = priority;
        self.source_profile = profile.map(str::to_owned);
        self.invalidate_preparation();
    }

    pub(crate) fn invalidate_preparation(&mut self) {
        self.cancel_play_intent();
        self.source_revision = self.source_revision.wrapping_add(1);
        self.frame.preparation = Arc::default();
        self.update_prefetch(false);
    }

    pub(crate) fn bit_perfect(&self) -> bool {
        self.output_mode.bypasses_dsp()
            && !matches!(self.playback_mode(), Some(PlaybackMode::External(_)))
    }

    pub(crate) fn apply_output_mode(&mut self, mode: OutputMode) {
        if self.output_mode == mode {
            return;
        }
        let previous = std::mem::replace(&mut self.output_mode, mode);
        let internal = !matches!(self.playback_mode(), Some(PlaybackMode::External(_)));
        let restore = if mode.bypasses_dsp() {
            if internal {
                let volume = self.requested_volume.unwrap_or(self.frame.volume);
                self.bit_perfect_volume.get_or_insert(volume);
            }
            None
        } else if previous.bypasses_dsp() {
            self.bit_perfect_volume.take()
        } else {
            None
        };
        self.output_mode_request_sequence =
            self.worker.as_ref().map(|_| self.sequence.wrapping_add(1));
        if self.worker.is_some() {
            self.send(Command::OutputMode(mode));
            if let Some(volume) = restore
                && internal
                && self.worker.is_some()
            {
                self.send(Command::Volume(volume));
            }
        } else if let Some(volume) = restore
            && internal
        {
            self.frame.volume = volume;
            self.requested_volume = Some(volume);
        }
    }

    pub(crate) fn select_audio_option(&mut self, option: SourceOption) {
        if self.shared_room.is_some() || self.video_holds_audio || self.current().is_none() {
            return;
        }
        let paused = self.frame.status == Status::Paused
            || self.failed_audio_choice().is_some_and(|(_, paused)| paused);
        self.start_explicit_audio(&option.key, paused);
        self.explicit_source = Some((self.generation, option, paused));
    }

    pub(crate) fn failed_audio_choice(&self) -> Option<(&SourceOption, bool)> {
        self.explicit_source
            .as_ref()
            .and_then(|(generation, option, paused)| {
                (*generation == self.generation && matches!(self.frame.status, Status::Failed(_)))
                    .then_some((option, *paused))
            })
    }

    pub(crate) fn retry_audio_choice(&mut self) {
        if let Some((option, _)) = self.failed_audio_choice() {
            self.select_audio_option(option.clone());
        }
    }

    pub(crate) fn retry_audio_with_profile_policy(&mut self) {
        if let Some((_, paused)) = self.failed_audio_choice() {
            self.start_current_with(
                self.position(),
                None,
                ListeningLaunch::Ordinary,
                SourceStart {
                    preference: self.profile_source_preference(),
                    paused,
                },
            );
        }
    }

    pub(crate) fn failed_strict_source(&self) -> Option<ProviderId> {
        self.failed_strict_retry().map(|retry| retry.provider)
    }

    fn failed_strict_retry(&self) -> Option<&source_choice::StrictRetry> {
        if self.frame.generation == self.generation
            && matches!(self.frame.status, Status::Failed(_))
        {
            self.frame.sound.strict_source.as_ref()
        } else {
            None
        }
    }

    pub(crate) fn retry_audio_automatically_once(&mut self) {
        let Some(retry) = self.failed_strict_retry().cloned() else {
            return;
        };
        let mut start = retry.into_start();
        start.preference = SourcePreference::Automatic;
        self.start_current_with(self.position(), None, ListeningLaunch::Ordinary, start);
    }

    pub(crate) fn retry_strict_source(&mut self) {
        if let Some(retry) = self.failed_strict_retry().cloned() {
            self.start_current_with(
                self.position(),
                None,
                ListeningLaunch::Ordinary,
                retry.into_start(),
            );
        }
    }

    fn start_explicit_audio(&mut self, source: &SourceKey, paused: bool) {
        if self.shared_room.is_some() || self.video_holds_audio || self.current().is_none() {
            return;
        }
        if matches!(
            self.frame.status,
            Status::Loading | Status::Playing | Status::Paused
        ) {
            self.report_station_end(true);
        }
        self.start_current_with(
            if self.frame.completed {
                0.
            } else {
                self.position()
            },
            None,
            ListeningLaunch::Ordinary,
            SourceStart {
                preference: SourcePreference::Only(source.clone()),
                paused,
            },
        );
    }

    pub(crate) fn audio_quality(&self) -> Option<&AudioQuality> {
        self.frame.sound.quality.as_ref()
    }

    pub(crate) fn sound_details(&self) -> &SoundDetails {
        &self.frame.sound
    }

    pub(crate) fn cache_revision(&self) -> u64 {
        self.frame.cache_revision
    }

    pub(crate) fn current(&self) -> Option<&QueueEntry> {
        match &self.shared_room {
            Some(room) => room.entry.as_ref(),
            None => self.queue.current(),
        }
    }

    pub(crate) fn upcoming(&self) -> impl Iterator<Item = &QueueEntry> {
        self.queue.upcoming(self.repeat)
    }

    pub(crate) fn current_index(&self) -> Option<usize> {
        self.queue.current_index()
    }

    pub(crate) fn entries(&self) -> impl ExactSizeIterator<Item = &QueueEntry> {
        self.queue.entries()
    }

    pub(crate) fn queue_revision(&self) -> u64 {
        self.queue.revision()
    }

    /// Changes every time a track starts, including a replay of the same one.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn queued(&self, index: usize) -> Option<(usize, &QueueEntry)> {
        self.queue.at(index)
    }

    pub(crate) fn next_queue_entry_id(&self) -> usize {
        self.queue.next_entry_id()
    }

    pub(crate) fn move_upcoming(
        &mut self,
        revision: u64,
        id: usize,
        source: usize,
        target: usize,
    ) -> bool {
        let moved = self.queue.move_upcoming(revision, id, source, target);
        if moved {
            self.update_prefetch(false);
        }
        moved
    }

    pub(crate) fn remove_upcoming(&mut self, revision: u64, id: usize, position: usize) -> bool {
        let removed = self.queue.remove_upcoming(revision, id, position);
        if removed {
            self.update_prefetch(false);
        }
        removed
    }

    pub(crate) fn clear_upcoming(&mut self, revision: u64) -> bool {
        let cleared = self.queue.clear_upcoming(revision);
        if cleared {
            self.update_prefetch(false);
        }
        cleared
    }

    pub(crate) fn remove_unlisted_local_file(&mut self, path: &str) -> bool {
        let removed = self
            .queue
            .prune_upcoming(|entry| entry.library_file() == Some(path));
        if removed {
            self.update_prefetch(false);
        }
        removed
    }

    pub(crate) fn queue_replacement_revision(&self) -> u64 {
        self.queue.replacement_revision()
    }

    pub(crate) fn queue_playback_revision(&self) -> QueuePlaybackRevision {
        QueuePlaybackRevision {
            replacement: self.queue_replacement_revision(),
            selection: self.queued_selection_revision,
        }
    }

    pub(crate) fn position(&self) -> f64 {
        if matches!(
            self.frame.status,
            Status::Idle | Status::Loading | Status::Failed(_)
        ) {
            self.resume_position.unwrap_or(self.frame.position)
        } else {
            self.frame.position
        }
    }

    pub(crate) fn duration(&self) -> Option<f64> {
        self.frame
            .duration
            .or_else(|| self.current()?.track.duration.map(f64::from))
    }

    pub(crate) fn internal_audio_device(&self) -> &str {
        &self.frame.device
    }

    pub(crate) fn volume(&self) -> f64 {
        self.frame.volume
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.frame.error.as_deref()
    }

    pub(crate) fn soloist_setup_required(&self) -> bool {
        self.frame.soloist_setup_required
    }

    pub(crate) fn seekable(&self) -> bool {
        self.frame.seekable && matches!(self.frame.status, Status::Playing | Status::Paused)
    }

    pub(crate) fn can_next(&self) -> bool {
        self.queue.next(self.repeat == Repeat::All).is_some()
    }

    pub(crate) fn can_previous(&self) -> bool {
        self.queue.previous(self.repeat == Repeat::All).is_some()
            || self.seekable() && self.position() > 0.
    }

    pub(crate) fn shuffle(&self) -> bool {
        self.queue.shuffle()
    }

    pub(crate) fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub(crate) fn devices(&self) -> &[AudioDevice] {
        &self.frame.devices
    }

    pub(crate) fn audio_device(&self) -> &str {
        self.frame.renderer.as_deref().unwrap_or(&self.frame.device)
    }

    pub(crate) fn observed_audio_output(&self) -> Option<&str> {
        (self.frame.generation == self.generation)
            .then_some(self.frame.output.as_deref())
            .flatten()
    }

    pub(crate) fn equalizer_output(&self) -> Option<AudioDevice> {
        if self.video_holds_audio
            || self.frame.renderer.is_some()
            || matches!(self.playback_mode(), Some(PlaybackMode::External(_)))
        {
            return None;
        }
        let id = &self.frame.device;
        let label = if id == DEFAULT_AUDIO_DEVICE {
            crate::tr!("sound.system-default").into()
        } else {
            self.frame
                .devices
                .iter()
                .find(|device| &device.id == id)
                .map_or_else(|| id.clone(), |device| device.label.clone())
        };
        Some(AudioDevice {
            id: id.clone(),
            label,
        })
    }

    pub(crate) fn apply_equalizer_settings(&mut self, settings: EqualizerSettings) {
        if settings != self.equalizer {
            self.equalizer = settings;
            if self.worker.is_some() {
                self.send(Command::Equalizer(Box::new(self.equalizer.clone())));
            }
        }
    }

    pub(crate) fn apply_normalization(&mut self, normalization: Normalization) {
        if normalization != self.normalization {
            self.normalization = normalization;
            if self.worker.is_some() {
                self.send(Command::Normalization(normalization));
            }
        }
    }

    pub(crate) fn can_select_device(&self) -> bool {
        !self.video_holds_audio
            && self.playback_mode() != Some(PlaybackMode::External(ExternalPlayback::Delegated))
    }

    pub(crate) fn can_set_volume(&self) -> bool {
        !self.video_holds_audio
            && !self.bit_perfect()
            && self
                .playback_mode()
                .is_none_or(|mode| mode.capabilities().volume == AudioSupport::Available)
    }

    pub(crate) fn play(&mut self, entries: Vec<QueueEntry>, index: usize) {
        self.play_inner(entries, index, None, 0.);
    }

    pub(crate) fn play_collection(
        &mut self,
        entries: Vec<QueueEntry>,
        index: usize,
        plan: Arc<CollectionPlan>,
    ) {
        self.play_inner(
            entries,
            index,
            Some(CollectionListening::new(plan, Default::default())),
            0.,
        );
    }

    pub(crate) fn resume_collection(
        &mut self,
        plan: Arc<CollectionPlan>,
        progress: CollectionProgress,
    ) {
        if self.video_holds_audio {
            return;
        }
        let Some(index) = progress.resume_index(&plan) else {
            self.frame.error = Some(crate::tr!("playback.audio-unavailable").into());
            return;
        };
        let position = if progress.at_end {
            0.
        } else {
            progress.position_ms as f64 / 1_000.
        };
        let entries = plan.entries.clone();
        self.play_inner(
            entries,
            index,
            Some(CollectionListening::new(plan, progress)),
            position,
        );
    }

    fn play_inner(
        &mut self,
        entries: Vec<QueueEntry>,
        index: usize,
        collection: Option<CollectionListening>,
        position: f64,
    ) {
        if self.video_holds_audio {
            return;
        }
        if entries.get(index).is_none_or(|entry| !entry.is_playable()) {
            self.frame.error = Some(crate::tr!("playback.audio-unavailable").into());
            return;
        }
        self.report_collection_progress(false, true);
        self.collection = collection;
        self.queue.replace(entries, index);
        self.start_current(position);
    }

    pub(crate) fn play_shuffled(&mut self, entries: Vec<QueueEntry>) {
        self.shuffle_inner(entries, None);
    }

    pub(crate) fn shuffle_collection(
        &mut self,
        entries: Vec<QueueEntry>,
        plan: Arc<CollectionPlan>,
    ) {
        self.shuffle_inner(
            entries,
            Some(CollectionListening::new(plan, Default::default())),
        );
    }

    fn shuffle_inner(&mut self, entries: Vec<QueueEntry>, collection: Option<CollectionListening>) {
        if self.video_holds_audio {
            return;
        }
        if entries.iter().all(|entry| !entry.is_playable()) {
            self.frame.error = Some(crate::tr!("playback.audio-unavailable").into());
            return;
        }
        self.report_collection_progress(false, true);
        self.collection = collection;
        self.queue.replace_shuffled(entries);
        self.start_current(0.);
    }

    pub(crate) fn play_queued(&mut self, index: usize) {
        if self.start_queued(index) {
            self.queued_selection_revision = self.queued_selection_revision.wrapping_add(1);
        }
    }

    fn start_queued(&mut self, index: usize) -> bool {
        self.start_queued_from(index, None, ListeningLaunch::Ordinary)
    }

    fn start_queued_from(
        &mut self,
        index: usize,
        automatic_from: Option<usize>,
        launch: ListeningLaunch,
    ) -> bool {
        if self.video_holds_audio {
            return false;
        }
        self.report_collection_progress(false, true);
        if !self.queue.select(index) {
            return false;
        }
        self.start_current_from(0., automatic_from, launch);
        true
    }

    pub(crate) fn insert_next(&mut self, entries: Vec<QueueEntry>) {
        self.queue.insert(entries, Placement::Next);
        self.update_prefetch(false);
    }

    pub(crate) fn append(&mut self, entries: Vec<QueueEntry>) {
        self.queue.insert(entries, Placement::ManualEnd);
        self.update_prefetch(false);
    }

    pub(crate) fn append_continuation(&mut self, entries: Vec<QueueEntry>) {
        self.queue.insert(entries, Placement::FeedEnd);
        self.update_prefetch(false);
        if self.frame.completed && !self.frame.sleep_halted {
            self.advance();
        }
    }

    pub(crate) fn continuation_point(&self) -> Option<ContinuationPoint> {
        (!self.video_holds_audio
            && self.shared_room.is_none()
            && !self.frame.sleep_halted
            && self.frame.completed
            && self.repeat == Repeat::Off)
            .then_some(ContinuationPoint {
                queue: self.queue.replacement_revision(),
                generation: self.generation,
            })
    }

    pub(crate) fn has_queued_next(&self) -> bool {
        self.queue.next(false).is_some()
    }

    pub(crate) fn continue_after(&mut self, point: ContinuationPoint, entries: Vec<QueueEntry>) {
        if self.continuation_point() == Some(point) {
            self.queue.insert(entries, Placement::AutoplayEnd);
            self.advance();
        }
    }

    pub(crate) fn toggle_pause(&mut self) {
        self.cancel_play_intent();
        if self.video_holds_audio {
            return;
        }
        match self.frame.status {
            Status::Playing => {
                self.send(Command::Pause(true));
            }
            Status::Paused => {
                self.send(Command::Pause(false));
            }
            Status::Failed(_) if self.failed_audio_choice().is_some() => {
                self.retry_audio_choice();
            }
            Status::Failed(_) if self.failed_strict_source().is_some() => {
                self.retry_strict_source();
            }
            Status::Failed(_) if self.soloist_setup_required() && self.current().is_some() => {
                self.start_current(self.position());
            }
            Status::Idle | Status::Failed(_) if self.current().is_some() => {
                self.play_current_or_resume()
            }
            Status::Idle | Status::Failed(_) => self.next(),
            Status::Loading => {}
        }
    }

    pub(crate) fn video_holds_audio(&self) -> bool {
        self.video_holds_audio
    }

    pub(crate) fn suspend_for_video(&mut self) -> Option<VideoAudioStop> {
        self.cancel_play_intent();
        self.video_holds_audio = true;
        self.frame.preparation = Arc::default();
        self.worker.as_ref()?;
        let (reply, stopped) = async_channel::bounded(1);
        self.send(Command::StopForVideo(reply));
        Some(stopped)
    }

    pub(crate) fn finish_video_suspend(&mut self, position: Option<f64>) {
        let position = self
            .current()
            .map(|_| position.unwrap_or_else(|| self.position()));
        self.generation = self.generation.wrapping_add(1);
        self.frame.generation = self.generation;
        self.frame.sequence = self.sequence;
        self.frame.status = Status::Idle;
        self.frame.completed = false;
        self.frame.sleep_timer = None;
        self.frame.sleep_halted = false;
        self.sleep_update_sequence = None;
        self.automatic_start_from = None;
        self.frame.seekable = false;
        self.frame.output = None;
        self.frame.mode = None;
        self.frame.exclusive = AudioSupport::Unknown;
        self.frame.bit_perfect = AudioSupport::Unknown;
        self.frame.source = None;
        self.frame.paused_source = None;
        self.frame.sound = SoundDetails::default();
        self.resume_position = position;
    }

    pub(crate) fn release_video(&mut self) {
        self.video_holds_audio = false;
    }

    pub(crate) fn previous(&mut self) {
        self.cancel_play_intent();
        if let Some(previous) = self.queue.previous(self.repeat == Repeat::All) {
            self.start_queued(previous);
        } else {
            self.seek(0.);
        }
    }

    pub(crate) fn next(&mut self) {
        self.cancel_play_intent();
        if self.video_holds_audio {
            return;
        }
        if let Some(next) = self.queue.next(self.repeat == Repeat::All) {
            if !self.frame.completed {
                if self.reported_generation == Some(self.generation)
                    && self.shared_room.is_none()
                    && matches!(self.frame.status, Status::Playing | Status::Paused)
                    && let (Some(entry), Some((_, following))) =
                        (self.current(), self.queue.at(next))
                    && !entry.same_recording(following)
                {
                    crate::music::recommendations::record_skip(entry);
                }
                self.report_station_end(true);
            }
            self.start_queued_from(next, None, ListeningLaunch::Skip);
        }
    }

    fn advance(&mut self) {
        if let Some(next) = self.queue.next(self.repeat == Repeat::All) {
            self.start_queued_from(next, self.current_queue_id(), ListeningLaunch::Ordinary);
        }
    }

    fn automatic_next_index(&self) -> Option<usize> {
        if self.repeat == Repeat::One {
            self.queue.current_index()
        } else {
            self.queue.next(self.repeat == Repeat::All)
        }
    }

    fn current_queue_id(&self) -> Option<usize> {
        self.queue
            .current_index()
            .and_then(|index| self.queue.at(index))
            .map(|(id, _)| id)
    }

    pub(crate) fn seek(&mut self, seconds: f64) {
        if !self.video_holds_audio && seconds.is_finite() && self.seekable() {
            let seconds = seconds.max(0.).min(self.duration().unwrap_or(f64::MAX));
            self.send(Command::Seek(seconds));
        }
    }

    pub(crate) fn set_volume(&mut self, volume: f64) {
        if self.can_set_volume() && volume.is_finite() {
            let volume = volume.clamp(0., 1.);
            self.requested_volume = Some(volume);
            self.send(Command::Volume(volume));
        }
    }

    fn settle_requested_volume(&mut self) {
        if self.requested_volume == Some(self.frame.volume) {
            self.requested_volume = None;
        }
    }

    pub(crate) fn apply_transition_preferences(&mut self, preferences: TransitionPreferences) {
        let preferences = preferences.normalized();
        if self.transition_preferences == preferences {
            return;
        }
        self.transition_preferences = preferences;
        if self.worker.is_some() {
            self.send(Command::TransitionPreferences(preferences));
        }
    }

    pub(crate) fn request_devices(&mut self) {
        if !self.video_holds_audio {
            self.send(Command::Devices);
        }
    }

    pub(crate) fn select_device(&mut self, id: String) {
        if !self.video_holds_audio {
            self.send(Command::Device(id));
        }
    }

    pub(crate) fn toggle_shuffle(&mut self) {
        self.queue.toggle_shuffle();
        self.update_prefetch(false);
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
        self.update_prefetch(false);
    }

    pub(crate) fn needs_poll(&self) -> bool {
        matches!(
            self.frame.status,
            Status::Loading | Status::Playing | Status::Paused
        ) || self.sequence != self.frame.sequence
            || self.frame.discovering_renderers
            || self.frame.sleep_timer.is_some()
    }

    pub(crate) fn take_listening_events(&mut self) -> Vec<ListeningEvent> {
        let mut events = std::mem::take(&mut self.listening_events);
        if let Some(worker) = &self.worker {
            events.extend(worker.take_listening_events());
        }
        events
    }

    #[cfg(all(test, windows))]
    pub(crate) fn take_listening_starts(&mut self) -> Vec<ListeningStart> {
        self.take_listening_events()
            .into_iter()
            .filter_map(|event| match event {
                ListeningEvent::Started(start) => Some(*start),
                ListeningEvent::Finished { .. } => None,
            })
            .collect()
    }

    pub(crate) fn take_listening_checkpoints(&mut self) -> Vec<ListeningCheckpoint> {
        let mut checkpoints = std::mem::take(&mut self.listening_checkpoints);
        if let Some(worker) = &self.worker {
            checkpoints.extend(worker.take_listening_checkpoints());
        }
        checkpoints
    }

    pub(crate) fn checkpoint_listening(&self) -> Option<ListeningStop> {
        self.worker.as_ref()?.checkpoint_listening()
    }

    pub(crate) fn release_listening_checkpoint(&self) {
        if let Some(worker) = &self.worker {
            worker.release_listening_checkpoint();
        }
    }

    pub(crate) fn poll(&mut self) -> PollChange {
        let Some(worker) = &self.worker else {
            return PollChange::None;
        };
        let mut frame = match worker.frames.try_recv() {
            Ok(frame) if frame.generation == self.generation => frame,
            Err(async_channel::TryRecvError::Closed) => {
                self.engine_failed(crate::tr!("playback.worker-stopped"));
                return PollChange::Transport;
            }
            _ => return PollChange::None,
        };
        if !frame.sleep_blocked_load
            && let Some(handoff) = frame.handoff.take()
        {
            return self.accept_transition(frame, handoff);
        }
        if let Some(sequence) = self.sleep_update_sequence {
            if frame.sequence.wrapping_sub(sequence) >= (1 << 63) {
                return PollChange::None;
            }
            self.sleep_update_sequence = None;
        }
        if frame.sleep_blocked_load {
            let selected = self.queue.current_index();
            if self
                .automatic_start_from
                .is_some_and(|id| self.queue.select_entry(id))
            {
                if self.reported_generation == Some(self.generation.wrapping_sub(1)) {
                    self.reported_generation = Some(self.generation);
                }
            } else {
                frame.clear_track();
            }
            let changed = if selected != self.queue.current_index() {
                PollChange::Transport
            } else {
                self.frame.change(&frame)
            };
            self.frame = frame;
            self.settle_requested_volume();
            return changed;
        }
        self.automatic_start_from = None;
        let changed = self.frame.change(&frame);
        let completed = frame.completed && !self.frame.completed;
        let halted = frame.sleep_halted && !self.frame.sleep_halted;
        let paused = matches!(frame.status, Status::Paused)
            && (self.frame.status != frame.status || self.frame.position != frame.position);
        self.frame = frame;
        self.settle_requested_volume();
        let first_sound = self.reported_generation != Some(self.generation);
        self.report_start();
        if self.shared_room.is_some() {
            if completed {
                self.completed_listening = self.listening_sample_in(ListeningPhase::Ended);
                return PollChange::Transport;
            }
            return changed;
        }
        if (halted || self.frame.checkpoint_stopped)
            && !self.frame.completed
            && self.current().is_some()
            && self.frame.status == Status::Idle
        {
            self.resume_position = Some(self.frame.position);
        }
        self.report_collection_progress(
            completed,
            paused || halted || first_sound || self.frame.checkpoint_stopped,
        );
        if completed {
            self.completed_listening = self.listening_sample_in(ListeningPhase::Ended);
            if self.video_holds_audio {
                self.frame.completed = false;
                return PollChange::Transport;
            }
            self.record_recommendation_listen();
            self.report_station_end(false);
            if self.frame.sleep_halted || self.frame.checkpoint_stopped {
                return PollChange::Transport;
            }
            if self.repeat == Repeat::One {
                self.start_current_from(0., self.current_queue_id(), ListeningLaunch::Repeat);
            } else {
                self.advance();
            }
            return PollChange::Transport;
        }
        if !self.prefetched_near_end
            && self.frame.status == Status::Playing
            && self
                .duration()
                .is_some_and(|duration| duration - self.position() <= PREFETCH_TAIL.as_secs_f64())
            && (self.queue.upcoming(self.repeat).next().is_some()
                || self
                    .transition_plan()
                    .as_ref()
                    .is_some_and(|plan| self.prepares_repeated_file(plan)))
        {
            self.prefetched_near_end = true;
            self.update_prefetch(true);
            if matches!(self.frame.status, Status::Failed(_)) {
                return PollChange::Transport;
            }
        }
        changed
    }

    fn accept_transition(&mut self, mut frame: Frame, handoff: TransitionHandoff) -> PollChange {
        self.frame.position = handoff.outgoing_position;
        self.frame.listened = handoff.outgoing_listened;
        self.report_collection_progress(true, true);
        self.completed_listening = self.listening_sample_in(ListeningPhase::Ended);
        self.record_recommendation_listen();
        self.report_station_end(false);

        let next = self.automatic_next_index();
        let valid = !self.video_holds_audio
            && handoff.source_revision == self.source_revision
            && next
                .and_then(|index| self.queue.at(index))
                .is_some_and(|(id, _)| id == handoff.entry_id);
        if !valid {
            self.frame.status = Status::Idle;
            self.frame.completed = true;
            if self.video_holds_audio {
                self.send(Command::RejectTransition);
            } else if self.repeat == Repeat::One {
                self.start_current_from(0., self.current_queue_id(), ListeningLaunch::Repeat);
            } else if let Some(next) = next {
                self.start_queued_from(next, self.current_queue_id(), ListeningLaunch::Ordinary);
            } else {
                self.send(Command::RejectTransition);
            }
            return PollChange::Transport;
        }
        if let Some(next) = next {
            self.queue.select(next);
        }
        let move_end_timer = self
            .sleep_timer()
            .is_some_and(|timer| timer.stops_at_end(self.generation));
        self.generation = self.generation.wrapping_add(1);
        frame.generation = self.generation;
        frame.sleep_timer = frame
            .sleep_timer
            .filter(|timer| timer.for_generation(self.generation));
        let resume_position = ((frame.sleep_halted || frame.checkpoint_stopped)
            && !frame.completed
            && frame.status == Status::Idle)
            .then_some(frame.position);
        frame.completed = false;
        self.frame = frame;
        self.frame.preparation = Arc::default();
        self.settle_requested_volume();
        self.resume_position = None;
        self.prefetched_near_end = false;
        self.send(Command::AdoptTransition);
        if move_end_timer && self.worker.is_some() {
            self.arm_sleep_at_track_end();
        }
        self.report_start();
        self.resume_position = resume_position;
        self.update_prefetch(false);
        PollChange::Transport
    }

    /// Take the first sound of the current generation. Pauses, resumes and
    /// seeks reuse the generation, so they never produce a second message.
    pub(crate) fn take_sound_started(&mut self) -> Option<SoundStarted> {
        self.started.take()
    }

    pub(crate) fn take_completed_listening(&mut self) -> Option<ListeningSample> {
        self.completed_listening.take()
    }

    pub(crate) fn listening_sample(&self) -> Option<ListeningSample> {
        let phase = match self.status() {
            Status::Playing => ListeningPhase::Playing,
            Status::Paused => ListeningPhase::Paused,
            Status::Loading => ListeningPhase::Buffering,
            Status::Idle | Status::Failed(_) => return None,
        };
        self.listening_sample_in(phase)
    }

    fn listening_sample_in(&self, phase: ListeningPhase) -> Option<ListeningSample> {
        (self.reported_generation == Some(self.generation)).then(|| ListeningSample {
            generation: self.generation,
            phase,
            position: self.position(),
            duration: self.duration(),
            listened: self.frame.listened,
            seek_revision: self.frame.seek_revision,
        })
    }

    pub(crate) fn take_station_ended(&mut self) -> Option<StationTrackEnded> {
        self.station_ended.take()
    }

    pub(crate) fn take_collection_progress(&mut self) -> Option<CollectionProgressUpdate> {
        self.collection_update.take()
    }

    pub(crate) fn collection_checkpoint(&mut self) -> Option<CollectionProgressUpdate> {
        self.poll();
        self.report_collection_progress(false, true);
        self.take_collection_progress()
    }

    fn report_collection_progress(&mut self, completed: bool, force: bool) {
        if self.shared_room.is_some()
            || self.reported_generation != Some(self.generation)
            || !completed
                && !self.frame.checkpoint_stopped
                && !matches!(self.frame.status, Status::Playing | Status::Paused)
        {
            return;
        }
        let duration = self.duration();
        if let (Some(collection), Some(entry)) = (self.collection.as_mut(), self.queue.current())
            && let Some(update) =
                collection.observe(entry, self.frame.position, duration, completed, force)
        {
            self.collection_update = Some(update);
        }
    }

    fn report_station_end(&mut self, skipped: bool) {
        if self.reported_generation != Some(self.generation) {
            return;
        }
        let Some(entry) = self
            .current()
            .filter(|entry| matches!(entry.playlist, PlaylistKey::Station { .. }))
        else {
            return;
        };
        self.station_ended = Some(StationTrackEnded {
            entry: entry.clone(),
            source: self.frame.source,
            seconds: self.position(),
            skipped,
        });
    }

    fn record_recommendation_listen(&mut self) {
        if self.shared_room.is_some()
            || self.video_holds_audio
            || self.reported_generation != Some(self.generation)
        {
            return;
        }
        let Some(started_at) = self.recommendation_started_at.take() else {
            return;
        };
        let Some(entry) = self.current() else { return };
        let Some(duration) = self
            .duration()
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        else {
            return;
        };
        crate::music::recommendations::record_local_listen(
            entry,
            started_at,
            self.frame.listened,
            duration,
        );
    }

    fn report_start(&mut self) {
        if self.reported_generation == Some(self.generation) {
            return;
        }
        // The worker keeps a confirmed source on every later frame of this play.
        let Some(source) = self.frame.source else {
            return;
        };
        let Some(entry) = self.current().cloned() else {
            return;
        };
        self.reported_generation = Some(self.generation);
        self.resume_position = None;
        let started_at = self.frame.sound_started_at.unwrap_or_else(chrono::Utc::now);
        self.recommendation_started_at = (source == SoundSource::LocalFile
            && matches!(entry.playlist, PlaylistKey::Local(id) if id > 0))
        .then_some(started_at.timestamp());
        self.started = Some(SoundStarted {
            generation: self.generation,
            started_at,
            source,
            entry,
            #[cfg(test)]
            details: self.frame.sound.clone(),
        });
    }

    fn start_current(&mut self, position: f64) {
        self.start_current_from(position, None, ListeningLaunch::Ordinary);
    }

    fn profile_source_preference(&self) -> SourcePreference {
        let preference = match self.source_priority {
            SourcePriority::Automatic => SourcePreference::Automatic,
            SourcePriority::Original | SourcePriority::Ordered => SourcePreference::Ranked {
                original: self.source_priority == SourcePriority::Original,
                uncensored: self.prefer_uncensored,
                settings: self.playback.clone(),
            },
            SourcePriority::PreferProvider(provider) if !self.playback.fallback => {
                SourcePreference::StrictProfile(provider, self.source_profile.clone())
            }
            SourcePriority::PreferProvider(provider) => {
                SourcePreference::ProfilePriority(provider, self.source_profile.clone())
            }
            SourcePriority::StrictProvider(provider) => {
                SourcePreference::StrictProfile(provider, self.source_profile.clone())
            }
            priority => SourcePreference::Priority(priority),
        };
        if self.prefer_uncensored && !preference.prefers_explicit() {
            SourcePreference::PreferExplicit(Box::new(preference))
        } else {
            preference
        }
    }

    fn start_current_from(
        &mut self,
        position: f64,
        automatic_from: Option<usize>,
        launch: ListeningLaunch,
    ) {
        let preference = self.profile_source_preference();
        self.start_current_with(
            position,
            automatic_from,
            launch,
            SourceStart {
                preference,
                paused: false,
            },
        );
    }

    fn start_current_with(
        &mut self,
        position: f64,
        automatic_from: Option<usize>,
        launch: ListeningLaunch,
        source_start: SourceStart,
    ) {
        self.cancel_play_intent();
        if self.video_holds_audio || self.shared_room.is_some() {
            return;
        }
        let requested_at = Instant::now();
        let Some(entry) = self.current().cloned() else {
            return;
        };
        self.explicit_source = None;
        self.generation = self.generation.wrapping_add(1);
        self.automatic_start_from = automatic_from;
        self.resume_position = None;
        self.prefetched_near_end = false;
        self.frame.status = Status::Loading;
        self.frame.position = position;
        self.frame.duration = None;
        self.frame.seekable = false;
        self.frame.error = None;
        self.frame.completed = false;
        self.frame.checkpoint_stopped = false;
        self.frame.sleep_halted = false;
        self.frame.sleep_timer = self
            .frame
            .sleep_timer
            .filter(|timer| timer.for_generation(self.generation));
        self.frame.soloist_setup_required = false;
        self.frame.mode = None;
        self.frame.source = None;
        self.frame.sound_started_at = None;
        self.frame.paused_source = None;
        self.frame.uncensored = false;
        self.frame.sound = SoundDetails::default();
        self.frame.sound.strict_source = source_start.strict_retry();
        self.frame.preparation = Arc::default();
        self.send(Command::Load {
            entry: Box::new(entry),
            position,
            requested_at,
            transition_preferences: self.transition_preferences,
            prefer_uncensored: self.prefer_uncensored,
            output_mode: self.output_mode,
            automatic: automatic_from.is_some(),
            launch,
            source_start,
            preparation_revision: self.preparation_revision(),
        });
        self.update_prefetch(false);
    }

    fn update_prefetch(&mut self, near_end: bool) {
        if self.worker.is_some() && self.shared_room.is_none() {
            let plan = self.transition_plan();
            let repeated_file = plan
                .as_ref()
                .filter(|plan| self.prepares_repeated_file(plan))
                .map(|plan| plan.entry.clone());
            self.send(Command::TransitionPlan(plan.map(Box::new)));
            if self.worker.is_none() {
                return;
            }
            let preference = self.profile_source_preference();
            self.send(Command::Prefetch {
                entries: if let Some(entry) = repeated_file {
                    vec![entry]
                } else if !self.video_holds_audio && preference.allows_prefetch() {
                    self.upcoming()
                        .take(self.prefetch_count())
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                },
                near_end,
                preference,
                revision: self.preparation_revision(),
            });
        }
    }

    fn prepares_repeated_file(&self, plan: &TransitionPlan) -> bool {
        self.prefetch_count() > 0
            && self.current_queue_id() == Some(plan.id)
            && plan.source_preference.requires_prepared_transition_file()
            && matches!(
                plan.entry.track.media,
                Some(crate::playlist::Media::File(_))
            )
    }

    fn preparation_revision(&self) -> PreparationRevision {
        PreparationRevision {
            queue: self.queue.replacement_revision(),
            source: self.source_revision,
        }
    }

    fn transition_plan(&self) -> Option<TransitionPlan> {
        let current = self.current()?;
        if self.video_holds_audio
            || matches!(current.playlist, PlaylistKey::Station { .. })
            || (self.repeat == Repeat::One
                && !matches!(current.track.media, Some(crate::playlist::Media::File(_))))
        {
            return None;
        }
        let (id, next) = self.queue.at(self.automatic_next_index()?)?;
        if matches!(next.playlist, PlaylistKey::Station { .. }) {
            return None;
        }
        let source_preference = self.profile_source_preference();
        if !source_preference.requires_prepared_transition_file()
            && !source_preference.uses_direct_local_file()
        {
            return None;
        }
        Some(TransitionPlan {
            id,
            entry: next.clone(),
            preserve_boundary: Some(id) == self.current_queue_id()
                || same_local_album(current, next),
            repeated: self.repeat == Repeat::One,
            source_preference,
            source_revision: self.source_revision,
        })
    }

    fn send(&mut self, command: Command) {
        #[cfg(any(test, feature = "capture"))]
        if self.silent_capture {
            assert!(self.worker.is_none());
            match command {
                Command::Pause(_) => self.silent_pause_attempts += 1,
                Command::SetSleepTimer(timer) => self.frame.sleep_timer = timer,
                Command::Volume(volume) => {
                    self.silent_volume_commands.push(volume);
                    self.frame.volume = volume;
                }
                _ => {}
            }
            return;
        }
        let result = if self.worker.is_none() {
            Worker::spawn(self.frame.volume).and_then(|worker| {
                if !self.equalizer.outputs.is_empty() {
                    let sequence = self.sequence.wrapping_add(1);
                    worker.send(
                        sequence,
                        self.generation,
                        Command::Equalizer(Box::new(self.equalizer.clone())),
                    )?;
                    self.sequence = sequence;
                }
                if self.normalization != Normalization::Off {
                    let sequence = self.sequence.wrapping_add(1);
                    worker.send(
                        sequence,
                        self.generation,
                        Command::Normalization(self.normalization),
                    )?;
                    self.sequence = sequence;
                }
                Ok(self.worker.insert(worker))
            })
        } else {
            self.worker
                .as_mut()
                .ok_or(crate::tr!("playback.engine-unavailable"))
        };
        let result = result.and_then(|worker| {
            let sequence = self.sequence.wrapping_add(1);
            worker.send(sequence, self.generation, command)?;
            self.sequence = sequence;
            Ok(())
        });
        if let Err(error) = result {
            self.engine_failed(error);
        }
    }

    fn engine_failed(&mut self, error: &str) {
        self.frame.preparation = Arc::default();
        self.output_mode_request_sequence = None;
        if let Some(worker) = self.worker.take() {
            self.listening_events.extend(worker.take_listening_events());
            self.listening_checkpoints
                .extend(worker.take_listening_checkpoints());
        }
        self.frame.sequence = self.sequence;
        self.frame.discovering_renderers = false;
        self.frame.sleep_timer = None;
        self.sleep_update_sequence = None;
        self.automatic_start_from = None;
        self.frame.renderer = None;
        self.frame.soloist_setup_required = false;
        if matches!(
            self.frame.status,
            Status::Loading | Status::Playing | Status::Paused
        ) {
            self.frame.status = Status::Failed(error.to_owned());
            self.frame.seekable = false;
            self.frame.output = None;
            self.frame.mode = None;
            self.frame.exclusive = AudioSupport::Unknown;
            self.frame.bit_perfect = AudioSupport::Unknown;
            self.frame.source = None;
            self.frame.paused_source = None;
            self.frame.sound = SoundDetails::default();
            self.frame.error = None;
        } else {
            self.frame.error = Some(error.to_owned());
        }
    }
}
