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
        let mut key = key.split_whitespace();
        if !key
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("filter"))
            || key
                .next()
                .is_some_and(|index| !index.bytes().all(|b| b.is_ascii_digit()))
            || key.next().is_some()
        {
            continue;
        }
        let mut words = rest.split_whitespace();
        let first = words.next().ok_or(AutoEqError::InvalidValue)?;
        if first.eq_ignore_ascii_case("off") || first.eq_ignore_ascii_case("false") {
            continue;
        }
        let kind = if first.eq_ignore_ascii_case("on") || first.eq_ignore_ascii_case("true") {
            words.next().ok_or(AutoEqError::InvalidValue)?
        } else {
            first
        };
        if kind.eq_ignore_ascii_case("none") {
            continue;
        }
        if !kind.eq_ignore_ascii_case("PK") {
            return Err(AutoEqError::UnsupportedFilter);
        }
        if bands.len() == MAX_BANDS {
            return Err(AutoEqError::TooManyFilters);
        }
        let tokens: Vec<_> = words
            .take_while(|word| !word.starts_with(['#', ';']) && !word.starts_with("//"))
            .collect();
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

#[cfg(test)]
#[test]
fn rejects_partial_import_without_losing_rew_noop_slots() {
    let source = "Filter Settings: REW\nFilter 1: ON PK Fc 250 Hz Gain -2 dB Q 1";
    for active in ["ON HP Fc 20 Hz", "ON LP Fc 80 Hz Gain 2 dB Q 1 # PK"] {
        assert_eq!(
            parse(&format!("{source}\nFilter 2: {active}")),
            Err(AutoEqError::UnsupportedFilter)
        );
    }
    let complete = format!("{source}\nFilter 2: ON None\nFilter 3: OFF HP Fc 20 Hz");
    let expected = parse(source).unwrap();
    assert_eq!(expected.bands.len(), 1);
    assert_eq!(parse(&complete), Ok(expected));
}
