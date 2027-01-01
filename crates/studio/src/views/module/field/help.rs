//! Captions and help text.
use super::*;

/// A sentence-case caption for an address without authored text.
pub(in crate::views::module) fn caption(key: &str) -> String {
    let words: Vec<String> = key
        .split('_')
        .enumerate()
        .map(|(index, word)| match word {
            "fm" | "ir" | "er" | "dc" | "fft" | "cv" | "pw" | "q" => word.to_uppercase(),
            "freq" => "frequency".into(),
            "reg" => "register".into(),
            "len" => "length".into(),
            "vel" => "velocity".into(),
            "sens" => "sensitivity".into(),
            "pos" => "position".into(),
            "seq" => "sequence".into(),
            _ if index == 0 && word.len() == 1 => word.to_uppercase(),
            _ => word.into(),
        })
        .collect();
    let text = words.join(" ");
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// The register's note on a field, shown under its description.
pub(in crate::views::module) fn help(domain: &'static ParameterDomain) -> String {
    let mut lines = Vec::new();
    if let Some(bounds) = domain.native_bounds {
        let bound_text = |value: f64| {
            if !domain.is_integer() && value != 0. && !(1e-8..1e12).contains(&value.abs()) {
                format!("{value:e}")
            } else {
                value.to_string()
            }
        };
        lines.push(format!(
            "Native range: {}{}, {}{} {}",
            if bounds.minimum_inclusive { "[" } else { "(" },
            bound_text(bounds.minimum),
            bound_text(bounds.maximum),
            if bounds.maximum_inclusive { "]" } else { ")" },
            domain.native_unit
        ));
    } else {
        lines.push(format!(
            "{} {}",
            domain.authored_type, domain.authored_domain
        ));
    }
    lines.extend(travel_note(domain));
    lines.push(domain.playback_note());
    lines.join("\n")
}

/// Where a field's control travels, and why its ends are there.
pub(super) fn travel_note(domain: &'static ParameterDomain) -> Option<String> {
    let (Some(min), Some(max)) = (domain.minimum, domain.maximum) else {
        return None;
    };
    let end = if domain.upper_exclusive {
        " (upper limit excluded)"
    } else {
        ""
    };
    let readout = Readout::of(domain);
    let (min, max) = (readout.whole(min), readout.whole(max));
    Some(format!(
        "Preferred travel: {min}–{max} {}{end}. {} {}",
        domain.display_unit, domain.minimum_reason, domain.maximum_reason
    ))
}
