//! Number formats and text parsing for instrument settings.
use super::*;

pub(super) struct Formats {
    pub(super) percent: NumberFormat<f64>,
    pub(super) pan: NumberFormat<f64>,
    pub(super) decibels: NumberFormat<f64>,
    pub(super) key: NumberFormat<i64>,
}

impl Formats {
    pub(super) fn new() -> Self {
        let decibels = |value: f64| decimals(20.0 * value.log10());
        Self {
            percent: NumberFormat::new(
                "100.00",
                |value| decimals(value * 100.0),
                |text| Ok(number(text, "%")? / 100.0),
            )
            .unit(|_| "%".to_owned()),
            pan: NumberFormat::new(
                "R 100.00",
                |value: f64| match value {
                    v if v < 0.0 => format!("L {}", decimals(-v * 100.0)),
                    v if v > 0.0 => format!("R {}", decimals(v * 100.0)),
                    _ => "Center".to_owned(),
                },
                |text| {
                    let text = text.trim();
                    let side = |prefix: char| {
                        text.strip_prefix([prefix, prefix.to_ascii_lowercase()])
                            .map(|rest| number(rest, "%"))
                    };
                    let value = match (side('L'), side('R')) {
                        (Some(left), _) => -left?,
                        (_, Some(right)) => right?,
                        _ if text.eq_ignore_ascii_case("center") => 0.0,
                        _ => number(text, "%")?,
                    };
                    Ok(value / 100.0)
                },
            ),
            decibels: NumberFormat::new("-100.00", decibels, |text| {
                Ok(10_f64.powf(number(text, "dB")? / 20.0))
            })
            .unit(|_| "dB".to_owned()),
            key: NumberFormat::new(
                "127 · G♯-1",
                |value| match key(value) {
                    Ok(note) => format!("{value} · {}", note_name(note)),
                    Err(_) => value.to_string(),
                },
                |text| {
                    text.trim()
                        .parse()
                        .map_err(|_| NumberInputError::InvalidNumber)
                },
            )
            .edit_text(|value| value.to_string()),
        }
    }
}

/// Empty text removes an optional one.
pub(super) fn optional(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

pub(in crate::app::inspector) fn key(value: i64) -> Result<MidiNote, Error> {
    Ok(MidiNote::new(u8::try_from(value)?)?)
}

pub(super) fn gain(value: f32) -> Result<LinearGain, Error> {
    Ok(LinearGain::try_from(Gain::new(value)?)?)
}

pub(super) fn tags(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

/// At most two decimals, without trailing zeros.
pub(super) fn decimals(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

pub(super) fn number(text: &str, unit: &str) -> Result<f64, NumberInputError> {
    let text = text.trim();
    text.strip_suffix(unit)
        .unwrap_or(text)
        .trim()
        .parse()
        .map_err(|_| NumberInputError::InvalidNumber)
}
