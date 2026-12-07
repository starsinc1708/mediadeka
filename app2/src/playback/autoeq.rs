use super::sound_preferences::{EqBand, EqPreset, MAX_BANDS};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AutoEqError {
    Empty,
    UnsupportedFilter,
    TooManyFilters,
    InvalidValue,
}

pub(crate) fn parse(text: &str) -> Result<EqPreset, AutoEqError> {
    let mut preamp_db = 0.0;
    let mut bands = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("preamp") {
            preamp_db = number(rest)?;
            continue;
        }
        if !key.to_ascii_lowercase().starts_with("filter") {
            continue;
        }
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.first().is_some_and(|enabled| {
            enabled.eq_ignore_ascii_case("off") || enabled.eq_ignore_ascii_case("false")
        }) {
            continue;
        }
        let kind = tokens
            .iter()
            .find(|token| matches!(token.to_ascii_uppercase().as_str(), "PK" | "LS" | "HS"));
        let Some(kind) = kind else {
            continue;
        };
        if !kind.eq_ignore_ascii_case("PK") {
            return Err(AutoEqError::UnsupportedFilter);
        }
        if bands.len() == MAX_BANDS {
            return Err(AutoEqError::TooManyFilters);
        }
        let gain_db = value_after(&tokens, "gain").ok_or(AutoEqError::InvalidValue)?;
        let q = value_after(&tokens, "q").ok_or(AutoEqError::InvalidValue)?;
        let frequency_hz = value_after(&tokens, "fc").ok_or(AutoEqError::InvalidValue)?;
        let band = EqBand {
            frequency_hz,
            gain_db,
            q,
        };
        if !(20.0..=20_000.0).contains(&frequency_hz)
            || !(-12.0..=12.0).contains(&gain_db)
            || !(0.1..=12.0).contains(&q)
        {
            return Err(AutoEqError::InvalidValue);
        }
        bands.push(band);
    }
    if bands.is_empty() {
        return Err(AutoEqError::Empty);
    }
    if !(-30.0..=12.0).contains(&preamp_db) {
        return Err(AutoEqError::InvalidValue);
    }
    Ok(EqPreset { preamp_db, bands })
}

fn value_after(tokens: &[&str], key: &str) -> Option<f64> {
    let position = tokens
        .iter()
        .position(|token| token.eq_ignore_ascii_case(key))?;
    number(tokens.get(position + 1)?).ok()
}

fn number(text: &str) -> Result<f64, AutoEqError> {
    let value = text
        .split_whitespace()
        .next()
        .ok_or(AutoEqError::InvalidValue)?
        .replace(',', ".");
    value.parse().map_err(|_| AutoEqError::InvalidValue)
}

#[cfg(test)]
#[test]
fn parses_autoeq_parametric_profile() {
    let text = "# AutoEQ profile\nPreamp: -6.2 dB\n\
        Filter 1: ON PK Fc 105 Hz Gain 5.8 dB Q 0.70\n\
        Filter 2: ON PK Fc 1000 Hz Gain -2.4 dB Q 1.41\n\
        Filter 3: ON PK Fc 8000 Hz Gain 3.0 dB Q 2.00\n";
    let preset = parse(text).unwrap();
    assert_eq!(preset.preamp_db, -6.2);
    assert_eq!(preset.bands.len(), 3);
    assert_eq!(preset.bands[0].frequency_hz, 105.0);
    assert_eq!(preset.bands[1].gain_db, -2.4);
    assert_eq!(preset.bands[2].q, 2.0);
}

#[cfg(test)]
#[test]
fn skips_disabled_filters_and_rejects_shelves_and_overflow() {
    let disabled = "Filter 1: OFF PK Fc 105 Hz Gain 5.8 dB Q 0.70\n\
        Filter 2: ON PK Fc 1000 Hz Gain -2.4 dB Q 1.41\n";
    assert_eq!(parse(disabled).unwrap().bands.len(), 1);

    let shelf = "Filter 1: ON LS Fc 105 Hz Gain 5.8 dB Q 0.70\n";
    assert_eq!(parse(shelf), Err(AutoEqError::UnsupportedFilter));

    let out_of_range = "Filter 1: ON PK Fc 105 Hz Gain 40 dB Q 0.70\n";
    assert_eq!(parse(out_of_range), Err(AutoEqError::InvalidValue));

    assert_eq!(parse("# empty\n"), Err(AutoEqError::Empty));

    let mut many = String::new();
    for index in 0..=MAX_BANDS {
        many.push_str(&format!(
            "Filter {index}: ON PK Fc 1000 Hz Gain 1 dB Q 1.0\n"
        ));
    }
    assert_eq!(parse(&many), Err(AutoEqError::TooManyFilters));
}
