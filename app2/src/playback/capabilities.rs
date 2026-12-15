use serde::Serialize;

use super::{Playback, SoundSource};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaybackMode {
    Internal,
    External(ExternalPlayback),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExternalPlayback {
    Delegated,
    Renderer { volume: bool },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AudioSupport {
    #[default]
    Unknown,
    Unavailable,
    Available,
}

impl AudioSupport {
    pub(super) fn known(supported: bool) -> Self {
        if supported {
            Self::Available
        } else {
            Self::Unavailable
        }
    }

    fn observed(supported: Option<bool>) -> Self {
        supported.map_or(Self::Unknown, Self::known)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct PlaybackCapabilities {
    pub pcm: AudioSupport,
    pub internal_playback: AudioSupport,
    pub external_playback: AudioSupport,
    pub volume: AudioSupport,
    pub seek: AudioSupport,
    pub device_selection: AudioSupport,
    pub fft: AudioSupport,
    pub dsp: AudioSupport,
    pub equalizer: AudioSupport,
    pub exclusive: AudioSupport,
    pub bit_perfect: AudioSupport,
    pub crossfade: AudioSupport,
    pub gapless: AudioSupport,
    pub lossless: AudioSupport,
    pub hi_res: AudioSupport,
    pub save_original: AudioSupport,
}

impl PlaybackMode {
    pub(crate) fn capabilities(self) -> PlaybackCapabilities {
        use AudioSupport::{Unavailable, Unknown};

        let internal = self == Self::Internal;
        let volume = match self {
            Self::External(ExternalPlayback::Renderer { volume }) => volume,
            Self::Internal | Self::External(ExternalPlayback::Delegated) => true,
        };
        let processing = if internal { Unknown } else { Unavailable };
        PlaybackCapabilities {
            pcm: Unavailable,
            internal_playback: AudioSupport::known(internal),
            external_playback: AudioSupport::known(!internal),
            volume: AudioSupport::known(volume),
            seek: Unknown,
            device_selection: AudioSupport::known(internal),
            fft: if cfg!(windows) {
                processing
            } else {
                Unavailable
            },
            dsp: processing,
            equalizer: processing,
            exclusive: processing,
            bit_perfect: processing,
            crossfade: processing,
            gapless: processing,
            lossless: Unknown,
            hi_res: Unknown,
            save_original: if internal { Unknown } else { Unavailable },
        }
    }
}

impl Playback {
    pub(crate) fn playback_mode(&self) -> Option<PlaybackMode> {
        (self.frame.generation == self.generation)
            .then_some(self.frame.mode)
            .flatten()
    }

    pub(crate) fn playback_capabilities(&self) -> PlaybackCapabilities {
        let Some(mode) = self.playback_mode() else {
            return PlaybackCapabilities::default();
        };
        let mut capabilities = mode.capabilities();
        let output = self.frame.output.as_deref();
        capabilities.seek = AudioSupport::observed(output.map(|_| self.frame.seekable));
        if self.video_holds_audio {
            capabilities.device_selection = AudioSupport::Unavailable;
            capabilities.volume = AudioSupport::Unavailable;
        }
        if mode == PlaybackMode::Internal {
            let processing = AudioSupport::observed(output.map(|_| true));
            capabilities.dsp = processing;
            capabilities.equalizer = processing;
            if output.is_some()
                && self.frame.output_mode == self.output_mode
                && self
                    .output_mode_request_sequence
                    .is_none_or(|requested| self.frame.sequence.wrapping_sub(requested) < (1 << 63))
            {
                capabilities.exclusive = self.frame.exclusive;
                capabilities.bit_perfect = self.frame.bit_perfect;
            }
            if cfg!(windows) {
                capabilities.fft = AudioSupport::observed(output.map(|name| name == "wasapi"));
            }
            capabilities.gapless = AudioSupport::observed(
                self.frame
                    .source
                    .map(|source| source == SoundSource::LocalFile && self.shared_room.is_none()),
            );
            capabilities.crossfade = AudioSupport::observed(self.frame.source.map(|source| {
                matches!(source, SoundSource::LocalFile | SoundSource::Cached)
                    && self.shared_room.is_none()
            }));
            if matches!(self.frame.source, Some(SoundSource::Download(_))) {
                capabilities.save_original = AudioSupport::Available;
            }
            if self.output_mode.exclusive() {
                capabilities.crossfade = AudioSupport::Unavailable;
            }
            if self.output_mode.bypasses_dsp() {
                capabilities.gapless = AudioSupport::Unavailable;
            }
            if self.bit_perfect() {
                capabilities.dsp = AudioSupport::Unavailable;
                capabilities.equalizer = AudioSupport::Unavailable;
            }
        }
        if let Some(quality) = &self.frame.sound.quality {
            (capabilities.lossless, capabilities.hi_res) = quality.source_quality_support();
        }
        capabilities
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        playback::{AudioQuality, OutputMode},
        providers::ProviderId,
    };

    #[test]
    fn confirmed_output_modes_keep_independent_capabilities() {
        use AudioSupport::{Available, Unavailable, Unknown};

        let mut playback = Playback::new();
        playback.frame.source = Some(SoundSource::Stream(ProviderId::YandexMusic));
        assert_eq!(
            playback.playback_capabilities(),
            PlaybackCapabilities::default()
        );

        playback.frame.mode = Some(PlaybackMode::Internal);
        playback.frame.output = Some("wasapi".into());
        playback.frame.sound.quality = Some(AudioQuality::new("mp3".into(), None, 96_000));
        let internal = playback.playback_capabilities();
        assert_eq!(internal.internal_playback, Available);
        assert_eq!(internal.external_playback, Unavailable);
        assert_eq!(internal.equalizer, Available);
        assert_eq!(internal.dsp, Available);
        assert_eq!(internal.fft, AudioSupport::known(cfg!(windows)));
        assert_eq!(internal.pcm, Unavailable);
        assert_eq!(internal.seek, Unavailable);
        assert_eq!(internal.lossless, Unavailable);
        assert_eq!(internal.hi_res, Unavailable);
        assert_eq!(internal.save_original, Unknown);
        assert_eq!(internal.crossfade, Unavailable);
        assert_eq!(internal.gapless, Unavailable);
        assert_eq!(internal.exclusive, Unknown);
        assert_eq!(internal.bit_perfect, Unknown);

        playback.frame.source = Some(SoundSource::LocalFile);
        playback.frame.sound.quality = Some(AudioQuality::new("flac".into(), None, 96_000));
        let local = playback.playback_capabilities();
        assert_eq!(local.lossless, Available);
        assert_eq!(local.hi_res, Unknown);
        assert_eq!(local.gapless, Available);
        assert_eq!(local.crossfade, Available);
        assert_eq!(local.save_original, Unknown);
        playback.frame.sound.quality = Some(AudioQuality::new("pcm_s24le".into(), None, 96_000));
        assert_eq!(playback.playback_capabilities().hi_res, Available);

        playback.frame.exclusive = Available;
        playback.frame.bit_perfect = Unavailable;
        let shared = playback.playback_capabilities();
        assert_eq!(shared.exclusive, Available);
        assert_eq!(shared.bit_perfect, Unavailable);
        playback.apply_output_mode(OutputMode::Exclusive);
        let pending = playback.playback_capabilities();
        assert_eq!(pending.exclusive, Unknown);
        assert_eq!(pending.bit_perfect, Unknown);
        assert_eq!(playback.frame.exclusive, Available);

        playback.frame.output_mode = OutputMode::Exclusive;
        let exclusive = playback.playback_capabilities();
        assert_eq!(exclusive.exclusive, Available);
        assert_eq!(exclusive.bit_perfect, Unavailable);
        playback.apply_output_mode(OutputMode::BitPerfect);
        let pending = playback.playback_capabilities();
        assert_eq!(pending.exclusive, Unknown);
        assert_eq!(pending.bit_perfect, Unknown);
        playback.frame.output_mode = OutputMode::BitPerfect;
        playback.frame.bit_perfect = Available;
        playback.output_mode_request_sequence = Some(0);
        playback.frame.sequence = u64::MAX;
        let stale_same_mode = playback.playback_capabilities();
        assert_eq!(stale_same_mode.exclusive, Unknown);
        assert_eq!(stale_same_mode.bit_perfect, Unknown);
        playback.frame.sequence = 0;
        let bypassed = playback.playback_capabilities();
        assert_eq!(bypassed.exclusive, Available);
        assert_eq!(bypassed.bit_perfect, Available);
        assert_eq!(bypassed.dsp, Unavailable);
        assert_eq!(bypassed.equalizer, Unavailable);
        assert!(playback.equalizer_output().is_some());
        assert_eq!(bypassed.crossfade, Unavailable);
        assert_eq!(bypassed.gapless, Unavailable);
        assert!(!playback.can_set_volume());
        assert_eq!(playback.output_mode, OutputMode::BitPerfect);
        playback.frame.output = None;
        let lost_output = playback.playback_capabilities();
        assert_eq!(lost_output.exclusive, Unknown);
        assert_eq!(lost_output.bit_perfect, Unknown);
        playback.apply_output_mode(OutputMode::Shared);
        assert!(playback.can_set_volume());

        playback.frame.mode = Some(PlaybackMode::External(ExternalPlayback::Delegated));
        playback.frame.output = Some("external".into());
        playback.frame.seekable = true;
        playback.frame.sound.quality = None;
        let delegate = playback.playback_capabilities();
        assert_eq!(delegate.internal_playback, Unavailable);
        assert_eq!(delegate.external_playback, Available);
        assert_eq!(delegate.seek, Available);
        assert_eq!(delegate.volume, Available);
        assert_eq!(delegate.fft, Unavailable);
        assert_eq!(delegate.equalizer, Unavailable);
        assert_eq!(delegate.exclusive, Unavailable);
        assert_eq!(delegate.bit_perfect, Unavailable);
        assert!(playback.equalizer_output().is_none());
        assert_eq!(delegate.device_selection, Unavailable);
        assert_eq!(delegate.lossless, Unknown);
        assert!(!playback.can_select_device());
        assert!(playback.can_set_volume());

        playback.apply_output_mode(OutputMode::BitPerfect);
        assert!(!playback.bit_perfect());
        assert!(playback.equalizer_output().is_none());
        assert!(playback.can_set_volume());
        playback.apply_output_mode(OutputMode::Shared);

        playback.frame.mode = Some(PlaybackMode::External(ExternalPlayback::Renderer {
            volume: false,
        }));
        assert_eq!(playback.playback_capabilities().volume, Unavailable);
        assert!(playback.equalizer_output().is_none());
        assert!(playback.can_select_device());
        assert!(!playback.can_set_volume());

        playback.frame.generation += 1;
        assert_eq!(
            playback.playback_capabilities(),
            PlaybackCapabilities::default()
        );
        assert!(playback.equalizer_output().is_some());
        playback.frame.renderer = Some("dlna:renderer".into());
        assert!(playback.equalizer_output().is_none());
    }
}
