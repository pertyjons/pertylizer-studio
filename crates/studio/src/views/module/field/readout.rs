//! Formats values with their units.
use super::*;

/// How a native number is read and typed.
#[derive(Clone)]
pub(in crate::views::module) struct Readout {
    pub(super) scale: Scale,
    pub unit: Rc<str>,
}

#[derive(Clone, Copy)]
pub(super) enum Scale {
    Native,
    Percent,
    /// The position of an entry in a list, which is read as its number.
    Entry,
    Register(&'static ParameterDomain),
}

impl Readout {
    fn units(domain: &'static ParameterDomain) -> (Scale, &'static str) {
        match domain.display_unit {
            _ if domain.authored_type == "MsegSegmentSlot" => (Scale::Entry, ""),
            "% of unity gain" => (Scale::Register(domain), "%"),
            "integer" | "integer seed" => (Scale::Native, ""),
            "degrees" => (Scale::Register(domain), "°"),
            "semitones" => (Scale::Register(domain), "st"),
            "cents" => (Scale::Register(domain), "ct"),
            "octaves" => (Scale::Register(domain), "oct"),
            "ratio" => (Scale::Register(domain), ":1"),
            "1/64 beat" => (Scale::Register(domain), "/64"),
            unit => (Scale::Register(domain), unit),
        }
    }

    pub(super) fn of(domain: &'static ParameterDomain) -> Self {
        let (scale, unit) = Self::units(domain);
        Self {
            scale,
            unit: unit.into(),
        }
    }

    /// Module parameters store f32 values, while InlineDecimal formats f64.
    pub fn inspector_format(&self) -> pert_ui::NumberFormat<f64> {
        let display = self.clone();
        let parse = self.clone();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "The bound parameter supplies finite f32 values"
        )]
        pert_ui::NumberFormat::new(
            "-000000000.0000",
            move |value| display.exact(value as f32),
            move |text| {
                parse
                    .native_token(text.trim())
                    .and_then(|token| token.parse().ok())
                    .ok_or(pert_ui::NumberInputError::InvalidNumber)
            },
        )
    }

    /// One display step in native units. Shift gives a tenth of this.
    pub fn inspector_step(&self) -> f64 {
        match self.scale {
            Scale::Percent | Scale::Native | Scale::Entry => 0.01,
            Scale::Register(domain)
                if domain.display_unit == "s"
                    || domain.minimum.is_some_and(|min| min.fract() != 0.0) =>
            {
                domain.to_native(0.01)
            }
            Scale::Register(domain) => domain.to_native(1.0),
        }
    }

    /// Every authored digit.
    pub fn exact(&self, native: f32) -> String {
        match self.scale {
            Scale::Native if native != 0.0 && !(1e-6..1e9).contains(&native.abs()) => {
                format!("{native:e}")
            }
            Scale::Native | Scale::Entry => native.to_string(),
            Scale::Percent => parameter_domains::display_percent(native),
            Scale::Register(domain) => domain.display_text(native),
        }
    }

    /// A travel bound in display units.
    pub fn bound(&self, value: f64) -> String {
        let shifted = if matches!(self.scale, Scale::Entry) {
            value + 1.0
        } else {
            value
        };
        shifted.to_string()
    }

    /// A whole number.
    pub fn whole(&self, native: i64) -> String {
        let first = i64::from(matches!(self.scale, Scale::Entry));
        native.saturating_add(first).to_string()
    }

    /// Whole numbers in the Inspector.
    pub fn inspector_whole(&self) -> pert_ui::NumberFormat<i64> {
        let (display, parse) = (self.clone(), self.clone());
        pert_ui::NumberFormat::new(
            "-0000000000",
            move |value| display.whole(value),
            move |text| {
                parse
                    .native_token(text.trim())
                    .and_then(|token| token.parse().ok())
                    .ok_or(pert_ui::NumberInputError::InvalidNumber)
            },
        )
    }

    /// Four significant digits, for a readout that must fit its cell.
    pub fn compact(&self, native: f32) -> String {
        let exact = self.exact(native);
        let Ok(value) = exact.parse::<f64>() else {
            return exact;
        };
        let magnitude = value.abs();
        if magnitude != 0.0 && !(1e-4..1e6).contains(&magnitude) {
            return format!("{value:.2e}");
        }
        let decimals = match magnitude {
            m if m >= 1000.0 => 0,
            m if m >= 100.0 => 1,
            m if m >= 10.0 => 2,
            m if m >= 0.1 => 3,
            _ => 5,
        };
        let rounded = format!("{value:.decimals$}");
        if rounded.contains('.') {
            rounded
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        } else {
            rounded
        }
    }

    pub fn with_unit(&self, text: &str) -> String {
        match &*self.unit {
            "" => text.to_owned(),
            "°" | ":1" | "/64" | "%" => format!("{text}{}", self.unit),
            unit => format!("{text} {unit}"),
        }
    }

    /// The native JSON token for text typed in the readout's unit.
    pub fn native_token(&self, text: &str) -> Option<String> {
        match self.scale {
            Scale::Native => Some(text.to_owned()),
            Scale::Percent => parameter_domains::parse_percent(text).ok(),
            Scale::Entry => Some(text.parse::<i64>().ok()?.checked_sub(1)?.to_string()),
            Scale::Register(domain) => domain.display_token_to_native(text).ok(),
        }
    }
}

/// Native quantity per displayed unit, shared with automation entry.
pub(crate) fn automation_units(domain: &'static ParameterDomain) -> (f64, &'static str) {
    let (scale, unit) = Readout::units(domain);
    let factor = match scale {
        Scale::Register(domain) => domain.to_native(1.),
        _ => 1.,
    };
    (factor, unit)
}
