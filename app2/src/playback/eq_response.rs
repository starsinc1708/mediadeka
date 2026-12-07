use std::f64::consts::PI;

use super::sound_preferences::EqBand;

pub(crate) const PLOT_MIN_HZ: f64 = 20.0;
pub(crate) const PLOT_MAX_HZ: f64 = 20_000.0;
pub(crate) const PLOT_POINTS: usize = 160;

const SAMPLE_RATE: f64 = 48_000.0;

pub(crate) fn magnitude_db(bands: &[EqBand], frequency_hz: f64) -> f64 {
    bands
        .iter()
        .map(|band| band_db(*band, frequency_hz, SAMPLE_RATE))
        .sum()
}

pub(crate) fn curve(bands: &[EqBand], points: usize) -> impl Iterator<Item = f64> + '_ {
    let ratio = PLOT_MAX_HZ / PLOT_MIN_HZ;
    (0..points).map(move |index| {
        let fraction = index as f64 / (points.max(2) - 1) as f64;
        magnitude_db(bands, PLOT_MIN_HZ * ratio.powf(fraction))
    })
}

pub(crate) fn peak_db(bands: &[EqBand]) -> f64 {
    curve(bands, PLOT_POINTS * 2)
        .chain(
            bands
                .iter()
                .map(|band| magnitude_db(bands, band.frequency_hz)),
        )
        .fold(f64::NEG_INFINITY, f64::max)
}

fn band_db(band: EqBand, frequency_hz: f64, sample_rate: f64) -> f64 {
    let omega = 2.0 * PI * band.frequency_hz / sample_rate;
    let amplitude = 10f64.powf(band.gain_db / 40.0);
    let alpha = omega.sin() / (2.0 * band.q);
    let cosine = omega.cos();
    let (b0, b1, b2) = (
        1.0 + alpha * amplitude,
        -2.0 * cosine,
        1.0 - alpha * amplitude,
    );
    let (a0, a1, a2) = (
        1.0 + alpha / amplitude,
        -2.0 * cosine,
        1.0 - alpha / amplitude,
    );
    let phase = 2.0 * PI * frequency_hz / sample_rate;
    let (cosine, sine) = (phase.cos(), phase.sin());
    let (cosine_2, sine_2) = ((2.0 * phase).cos(), (2.0 * phase).sin());
    let numerator = (b0 + b1 * cosine + b2 * cosine_2).powi(2) + (b1 * sine + b2 * sine_2).powi(2);
    let denominator =
        (a0 + a1 * cosine + a2 * cosine_2).powi(2) + (a1 * sine + a2 * sine_2).powi(2);
    10.0 * (numerator / denominator.max(f64::MIN_POSITIVE)).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(frequency_hz: f64, gain_db: f64, q: f64) -> EqBand {
        EqBand {
            frequency_hz,
            gain_db,
            q,
        }
    }

    #[test]
    fn peaking_band_reaches_its_gain_at_the_centre() {
        let bands = [band(1_000.0, 6.0, 1.0)];
        assert!((magnitude_db(&bands, 1_000.0) - 6.0).abs() < 1e-6);
        let cut = [band(1_000.0, -6.0, 1.0)];
        assert!((magnitude_db(&cut, 1_000.0) + 6.0).abs() < 1e-6);
        assert!(magnitude_db(&bands, 500.0) < 2.5);
        assert!(magnitude_db(&bands, 20.0) > -0.01);
    }

    #[test]
    fn narrow_band_leaks_less_into_neighbours() {
        let wide = [band(1_000.0, 6.0, 1.0)];
        let narrow = [band(1_000.0, 6.0, 6.0)];
        assert!(magnitude_db(&narrow, 700.0) < magnitude_db(&wide, 700.0));
    }

    #[test]
    fn flat_bands_sum_to_unity_and_peak_tracks_the_sum() {
        let flat = EqBand::default_bands();
        assert!(magnitude_db(&flat, 500.0).abs() < 1e-9);
        assert!(peak_db(&flat).abs() < 1e-9);
        let paired = [band(1_000.0, 6.0, 1.0), band(1_000.0, 6.0, 1.0)];
        assert!((peak_db(&paired) - 12.0).abs() < 1e-6);
        assert!(peak_db(&[band(1_000.0, -6.0, 1.0)]) > -6.1);
    }

    #[test]
    fn curve_samples_the_whole_audible_range() {
        let bands = [band(20.0, 12.0, 12.0)];
        let points: Vec<f64> = curve(&bands, PLOT_POINTS).collect();
        assert_eq!(points.len(), PLOT_POINTS);
        assert!(points.iter().all(|value| value.is_finite()));
        assert!(points[0] > 11.0);
        assert!(points[PLOT_POINTS - 1] < 1.0);
    }
}
