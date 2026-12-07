use super::{Driver, Mpv};
use crate::playback::{EqBands, EqualizerSettings};

const LABEL: &str = "@mediadeka-equalizer";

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
        let changed =
            self.equalizer.bands_for(&self.frame.device) != settings.bands_for(&self.frame.device);
        if changed {
            self.cancel_transition();
        }
        self.equalizer = settings;
        if let Some(mpv) = &self.mpv {
            self.apply_equalizer(mpv)?;
        }
        Ok(())
    }

    pub(super) fn apply_equalizer(&self, mpv: &Mpv) -> Result<(), String> {
        let bands = (!self.output_mode.bypasses_dsp())
            .then(|| {
                self.equalizer
                    .bands_for(&self.frame.device)
                    .filter(|bands| bands.iter().any(|band| band.gain_db != 0.0))
            })
            .flatten();
        mpv.apply_equalizer(bands)
    }
}

impl Mpv {
    fn apply_equalizer(&self, bands: Option<EqBands>) -> Result<(), String> {
        if self.equalizer.get() == bands {
            return Ok(());
        }
        if let Some(bands) = bands {
            let filter = format!("{LABEL}:lavfi=[{}]", filter_graph(bands));
            if let Err(error) = self.command(&["af", "add", &filter]) {
                let _ = self.clear_equalizer();
                return Err(crate::trf!("playback.equalizer-apply-failed", error));
            }
            self.equalizer.set(Some(bands));
            return Ok(());
        }
        self.clear_equalizer()
    }

    fn clear_equalizer(&self) -> Result<(), String> {
        if self.equalizer.get().is_some() {
            self.command(&["af", "remove", LABEL])?;
            self.equalizer.set(None);
        }
        Ok(())
    }
}

fn filter_graph(bands: EqBands) -> String {
    let headroom: f64 = bands.iter().map(|band| band.gain_db.max(0.0)).sum();
    let mut filters = Vec::with_capacity(bands.len() + 1);
    if headroom > 0.0 {
        filters.push(format!("volume=-{headroom}dB"));
    }
    filters.extend(
        bands
            .into_iter()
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
