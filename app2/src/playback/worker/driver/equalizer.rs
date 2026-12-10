use super::{Driver, Mpv};
use crate::playback::{EqPreset, EqualizerSettings, Normalization};

const EQUALIZER: &str = "@mediadeka-equalizer";
const LOUDNESS: &str = "@mediadeka-loudness";

impl Driver {
    pub(super) fn sync_equalizer_for_output(&mut self, device: String) {
        if device != self.frame.device {
            self.cancel_transition();
            self.frame.device = device;
            if let Some(mpv) = &self.mpv
                && let Err(error) = self.apply_equalizer(mpv)
            {
                self.frame.error = Some(error);
            }
        }
    }

    pub(super) fn set_equalizer(&mut self, settings: EqualizerSettings) -> Result<(), String> {
        let changed = self.equalizer.profile_for(&self.frame.device)
            != settings.profile_for(&self.frame.device);
        if changed {
            self.cancel_transition();
        }
        self.equalizer = settings;
        if let Some(mpv) = &self.mpv {
            self.apply_equalizer(mpv)?;
        }
        Ok(())
    }

    pub(super) fn set_normalization(&mut self, normalization: Normalization) -> Result<(), String> {
        if self.normalization == normalization {
            return Ok(());
        }
        self.cancel_transition();
        self.normalization = normalization;
        if let Some(mpv) = &self.mpv {
            self.apply_level_processing(mpv)?;
        }
        Ok(())
    }

    pub(super) fn apply_equalizer(&self, mpv: &Mpv) -> Result<(), String> {
        let profile = (!self.output_mode.bypasses_dsp())
            .then(|| self.equalizer.profile_for(&self.frame.device))
            .flatten();
        mpv.apply_equalizer(profile)
    }

    pub(super) fn apply_level_processing(&self, mpv: &Mpv) -> Result<(), String> {
        if self.normalization == Normalization::Loudness && !self.output_mode.bypasses_dsp() {
            mpv.set_option(c"replaygain", c"no")?;
            if let Err(error) = mpv.apply_loudness(Normalization::Loudness) {
                if mpv.loudness.get() != Some(Normalization::Loudness) {
                    mpv.set_option(c"replaygain", self.replaygain_option())?;
                }
                return Err(error);
            }
            Ok(())
        } else {
            mpv.apply_loudness(Normalization::Off)?;
            mpv.set_option(c"replaygain", self.replaygain_option())
        }
    }
}

impl Mpv {
    fn apply_equalizer(&self, profile: Option<&EqPreset>) -> Result<(), String> {
        if self.equalizer.borrow().as_ref() == profile {
            return Ok(());
        }
        self.clear_equalizer()?;
        let Some(profile) = profile else {
            return Ok(());
        };
        let graph = filter_graph(profile);
        if graph.is_empty() {
            return Ok(());
        }
        let filter = format!("{EQUALIZER}:lavfi=[{graph}]");
        if let Err(error) = self.command(&["af", "add", &filter]) {
            let _ = self.command(&["af", "remove", EQUALIZER]);
            return Err(crate::trf!("playback.equalizer-apply-failed", error));
        }
        *self.equalizer.borrow_mut() = Some(profile.clone());
        Ok(())
    }

    fn clear_equalizer(&self) -> Result<(), String> {
        if self.equalizer.borrow().is_some() {
            self.command(&["af", "remove", EQUALIZER])?;
            *self.equalizer.borrow_mut() = None;
        }
        Ok(())
    }

    fn apply_loudness(&self, normalization: Normalization) -> Result<(), String> {
        if self.loudness.get() == Some(normalization) {
            return Ok(());
        }
        if self.loudness.get() == Some(Normalization::Loudness) {
            self.command(&["af", "remove", LOUDNESS])?;
        }
        if let Some(graph) = normalization.label() {
            let filter = format!("{LOUDNESS}:{}", graph.to_string_lossy());
            if let Err(error) = self.command(&["af", "add", &filter]) {
                let _ = self.command(&["af", "remove", LOUDNESS]);
                self.loudness.set(Some(Normalization::Off));
                return Err(crate::trf!("playback.equalizer-apply-failed", error));
            }
        }
        self.loudness.set(Some(normalization));
        Ok(())
    }
}

fn filter_graph(profile: &EqPreset) -> String {
    let headroom = profile.headroom_db();
    let mut filters = Vec::with_capacity(profile.bands.len() + 1);
    if headroom != 0.0 {
        filters.push(format!("volume={headroom:.2}dB"));
    }
    filters.extend(
        profile
            .bands
            .iter()
            .filter(|band| band.gain_db != 0.0)
            .map(|band| {
                format!(
                    "equalizer=f={}:t=q:w={}:g={}",
                    band.frequency_hz, band.q, band.gain_db
                )
            }),
    );
    filters.join(",")
}

#[cfg(test)]
#[test]
fn positive_preamp_keeps_the_band_headroom() {
    let band = |gain_db| crate::playback::EqBand {
        frequency_hz: 1_000.0,
        gain_db,
        q: 1.0,
    };
    let preset = EqPreset {
        preamp_db: 6.0,
        bands: vec![band(4.0)],
    };
    assert!(filter_graph(&preset).starts_with("volume=2.00dB,"));
    let flat = EqPreset {
        preamp_db: 6.0,
        bands: vec![band(0.0)],
    };
    assert_eq!(filter_graph(&flat), "volume=6.00dB");
}
