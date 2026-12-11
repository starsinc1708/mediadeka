use serde::{Deserialize, Serialize};

use super::AudioSupport;

mod decode;
pub(crate) use decode::{validate, validate_acquired_audio};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SignalFormat {
    pub sample_format: String,
    pub sample_rate_hz: u32,
    pub channels: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
}

impl SignalFormat {
    pub(super) fn software_match(decoded: Option<&Self>, output: Option<&Self>) -> AudioSupport {
        let (Some(decoded), Some(output)) = (decoded, output) else {
            return AudioSupport::Unknown;
        };
        if decoded.sample_format != output.sample_format
            || decoded.sample_rate_hz != output.sample_rate_hz
            || decoded.channels != output.channels
        {
            return AudioSupport::Unavailable;
        }
        let known_layout = |layout: &str| {
            !layout.trim().is_empty()
                && layout != "empty"
                && !layout.starts_with("unknown")
                && !layout
                    .split('-')
                    .any(|channel| channel == "na" || channel.starts_with("sp"))
        };
        match (
            decoded
                .channel_layout
                .as_deref()
                .filter(|s| known_layout(s)),
            output.channel_layout.as_deref().filter(|s| known_layout(s)),
        ) {
            (Some(left), Some(right)) => AudioSupport::known(left == right),
            _ => AudioSupport::Unknown,
        }
    }

    pub(crate) fn label(&self) -> String {
        crate::trf!(
            "player.signal-format",
            rate = sample_rate_label(self.sample_rate_hz),
            format = &self.sample_format,
            channels = crate::localization::active().integer(u64::from(self.channels))
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AudioQuality {
    pub codec: String,
    pub bitrate_bps: Option<u32>,
    pub sample_rate_hz: u32,
    #[serde(default)]
    spectral_bitrate_bps: Option<u32>,
}

impl AudioQuality {
    pub(crate) fn new(codec: String, bitrate_bps: Option<u32>, sample_rate_hz: u32) -> Self {
        Self {
            codec,
            bitrate_bps,
            sample_rate_hz,
            spectral_bitrate_bps: None,
        }
    }

    pub(crate) fn rank(&self) -> (bool, u32, u32) {
        let bitrate = self.bitrate_bps.unwrap_or_default();
        if let Some(estimated) = self.spectral_bitrate_bps {
            return (false, estimated, self.sample_rate_hz.min(48_000));
        }
        (
            self.lossless_support() == AudioSupport::Available,
            bitrate,
            self.sample_rate_hz,
        )
    }

    pub(crate) fn label(&self) -> String {
        let mut quality = self.codec_label();
        if let Some(bitrate) = self.bitrate_label() {
            quality.push_str(&format!(" · {bitrate}"));
        }
        if self.sample_rate_hz != 0 {
            quality.push_str(&format!(" · {}", self.sample_rate_label()));
        }
        quality
    }

    pub(crate) fn compact_label(&self) -> String {
        let codec = self.codec_label();
        let rate = self
            .bitrate_label()
            .or_else(|| (self.sample_rate_hz != 0).then(|| self.sample_rate_label()));
        match rate {
            Some(rate) => format!("{codec} · {rate}"),
            None => codec,
        }
    }

    fn is_lossless(&self) -> bool {
        matches!(
            self.codec.as_str(),
            "alac"
                | "als"
                | "ape"
                | "flac"
                | "mlp"
                | "shorten"
                | "tak"
                | "truehd"
                | "tta"
                | "wavpack"
                | "wmalossless"
        ) || ["pcm_s", "pcm_u", "pcm_f"]
            .iter()
            .any(|prefix| self.codec.starts_with(prefix))
    }

    pub(super) fn with_provenance(mut self, checked: Option<&Self>) -> Self {
        self.spectral_bitrate_bps = checked
            .filter(|checked| checked.codec == self.codec)
            .and_then(|checked| checked.spectral_bitrate_bps);
        self
    }

    fn lossless_support(&self) -> AudioSupport {
        use AudioSupport::{Available, Unavailable, Unknown};

        match self.codec.as_str() {
            "aac" | "aac_latm" | "ac3" | "eac3" | "mp2" | "mp3" | "opus" | "vorbis" | "wmav1"
            | "wmav2" => Unavailable,
            "wavpack" => Unknown,
            _ if self.is_lossless() && self.spectral_bitrate_bps.is_none() => Available,
            _ => Unknown,
        }
    }

    pub(super) fn source_quality_support(&self) -> (AudioSupport, AudioSupport) {
        use AudioSupport::{Available, Unavailable, Unknown};

        let lossless = self.lossless_support();
        let integer_pcm_depth = self
            .codec
            .strip_prefix("pcm_s")
            .or_else(|| self.codec.strip_prefix("pcm_u"))
            .and_then(|format| {
                format
                    .trim_end_matches("_planar")
                    .trim_end_matches("le")
                    .trim_end_matches("be")
                    .parse::<u32>()
                    .ok()
            });
        let hi_res = match (lossless, self.sample_rate_hz, integer_pcm_depth) {
            (Unavailable, _, _) | (_, 1..=48_000, _) | (Available, _, Some(..=23)) => Unavailable,
            (Available, 48_001.., Some(24..)) => Available,
            _ => Unknown,
        };
        (lossless, hi_res)
    }

    pub(crate) fn codec_label(&self) -> String {
        match self.codec.as_str() {
            "aac_latm" => "AAC".into(),
            codec if codec.starts_with("pcm_") => "PCM".into(),
            codec => codec.to_ascii_uppercase(),
        }
    }

    pub(crate) fn bitrate_label(&self) -> Option<String> {
        self.bitrate_bps.map(|bitrate| {
            let kilobits = (f64::from(bitrate) / 1000.).round() as u32;
            crate::trf!(
                "units.kilobits-per-second",
                value = crate::localization::active().integer(u64::from(kilobits))
            )
        })
    }

    pub(crate) fn sample_rate_label(&self) -> String {
        sample_rate_label(self.sample_rate_hz)
    }
}

fn sample_rate_label(rate: u32) -> String {
    let precision = if rate.is_multiple_of(1000) {
        0
    } else if rate.is_multiple_of(100) {
        1
    } else if rate.is_multiple_of(10) {
        2
    } else {
        3
    };
    let value = crate::localization::active().decimal(f64::from(rate) / 1000., precision);
    crate::trf!("units.kilohertz", value)
}

#[cfg(test)]
mod tests {
    use super::AudioQuality;

    #[test]
    fn software_signal_match_requires_known_ordered_speaker_layouts() {
        use super::{AudioSupport, SignalFormat};

        let signal = |channels, layout: Option<&str>| SignalFormat {
            sample_format: "s16".into(),
            sample_rate_hz: 48_000,
            channels,
            channel_layout: layout.map(str::to_owned),
        };
        let matching = |left: &SignalFormat, right: &SignalFormat| {
            SignalFormat::software_match(Some(left), Some(right))
        };
        let stereo = signal(2, Some("stereo"));
        let side = signal(6, Some("5.1(side)"));
        assert_eq!(matching(&stereo, &stereo), AudioSupport::Available);
        assert_eq!(matching(&side, &side), AudioSupport::Available);
        assert_eq!(
            matching(&side, &signal(6, Some("5.1"))),
            AudioSupport::Unavailable
        );
        assert_eq!(
            matching(&side, &signal(6, Some("5.1(alsa)"))),
            AudioSupport::Unavailable
        );
        for layout in [
            None,
            Some(""),
            Some("unknown6"),
            Some("empty"),
            Some("fl-fr-na"),
            Some("fl-sp28"),
        ] {
            let unidentified = signal(6, layout);
            assert_eq!(
                matching(&unidentified, &unidentified),
                AudioSupport::Unknown
            );
        }
        assert_eq!(
            SignalFormat::software_match(Some(&side), None),
            AudioSupport::Unknown
        );
    }

    #[test]
    fn ambiguous_wavpack_cannot_outrank_confirmed_lossless() {
        let wavpack = AudioQuality::new("wavpack".into(), Some(1_500_000), 96_000);
        let flac = AudioQuality::new("flac".into(), Some(600_000), 44_100);
        assert_eq!(
            wavpack.source_quality_support().0,
            super::AudioSupport::Unknown
        );
        assert!(flac.rank() > wavpack.rank());
    }

    #[test]
    fn ranks_actual_format_and_keeps_display_separate_from_spectral_estimate() {
        let lossy = AudioQuality::new("mp3".into(), Some(320_000), 48_000);
        let mut lossless = AudioQuality::new("flac".into(), Some(700_000), 44_100);
        assert!(lossless.rank() > lossy.rank());
        lossless.spectral_bitrate_bps = Some(128_000);
        assert!(lossless.rank() < lossy.rank());
        let opened = AudioQuality::new("flac".into(), Some(800_000), 44_100)
            .with_provenance(Some(&lossless));
        assert_eq!(
            opened.source_quality_support().0,
            super::AudioSupport::Unknown
        );
        assert_eq!(opened.bitrate_bps, Some(800_000));
        assert_eq!(lossless.label(), "FLAC · 700 кбит/с · 44,1 кГц");
        assert_eq!(lossless.compact_label(), "FLAC · 700 кбит/с");
    }
}
