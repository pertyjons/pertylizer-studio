//! Runs on the audio thread.
use super::Quantity;
use crate::{
    inserts::{EqSections, EqSettings},
    node::kernels::{ControlIndex, PreparedNode},
    quantities::{Decibels, Hertz, NormalizedValue, ParameterValue, Resonance, SampleRate},
    voice::FormantFilterSettings,
};

/// The value of a slot inside what the kernel can take, or `base` where it is no number.
fn held<T: Quantity>(value: f32, base: T, low: f32, high: f32, rate: SampleRate) -> T {
    let high = high.min(T::highest(rate));
    T::held(value.max(low).min(high)).unwrap_or(base)
}

/// The settings that every source can move, with one row for each: its place among the
/// controls of the node, its field, its quantity, and the range that the kernel can take.
macro_rules! driven {
    ($($kind:ident($settings:ty) by $build:ident, $controls:ident {
        $($index:literal $field:ident: $quantity:ty, $low:literal to $high:literal;)+
    })+) => {
        $(pub(crate) const $controls: &[crate::node::ControlSpec<'static>] = &[
            $(super::control::<$quantity>($index, stringify!($field)),)+
        ];)+

        pub(super) const fn controls(
            kind: crate::node::NodeKindId,
        ) -> &'static [crate::node::ControlSpec<'static>] {
            match kind {
                $(crate::node::NodeKindId::$kind => $controls,)+
                _ => &[],
            }
        }

        /// The record for this quantum, or `None` while every slot rests on its setting.
        pub(crate) fn record(
            prepared: &PreparedNode,
            slots: impl Iterator<Item = (ControlIndex, ParameterValue)>,
        ) -> Option<PreparedNode> {
            match prepared {
                $(PreparedNode::$kind { settings, rate, .. } => {
                    let mut next: $settings = *settings;
                    for (control, value) in slots {
                        match control.as_driven() {
                            $(Some($index) => {
                                let value = value.as_f32();
                                next.$field = held(value, settings.$field, $low, $high, *rate);
                            })+
                            _ => {}
                        }
                    }
                    if next == *settings {
                        None
                    } else {
                        Some($build(next, *rate))
                    }
                })+
                _ => None,
            }
        }

        /// The setting that a control rests on.
        pub(crate) fn base(
            prepared: &PreparedNode,
            control: ControlIndex,
        ) -> Option<ParameterValue> {
            match prepared {
                $(PreparedNode::$kind { settings, .. } => match control.as_driven() {
                    $(Some($index) => Some(settings.$field.parameter()),)+
                    _ => None,
                },)+
                _ => None,
            }
        }
    };
}

driven! {
    Eq(EqSettings) by eq, EQ {
        0 low_frequency: Hertz, 1.0 to 96_000.0;
        1 low_gain: Decibels, -48.0 to 48.0;
        2 mid_frequency: Hertz, 1.0 to 96_000.0;
        3 mid_gain: Decibels, -48.0 to 48.0;
        4 mid_q: Resonance, 0.05 to 32.0;
        5 high_frequency: Hertz, 1.0 to 96_000.0;
        6 high_gain: Decibels, -48.0 to 48.0;
        7 mix: NormalizedValue, 0.0 to 1.0;
    }
    FormantFilter(FormantFilterSettings) by formant_filter, FORMANT_FILTER {
        0 vowel: NormalizedValue, 0.0 to 1.0;
        1 cutoff: Hertz, 200.0 to 5_000.0;
        2 resonance: NormalizedValue, 0.0 to 1.0;
        3 mix: NormalizedValue, 0.0 to 1.0;
    }
}

const fn formant_filter(settings: FormantFilterSettings, rate: SampleRate) -> PreparedNode {
    PreparedNode::FormantFilter { settings, rate }
}

pub(crate) fn eq(settings: EqSettings, rate: SampleRate) -> PreparedNode {
    PreparedNode::Eq {
        settings,
        rate,
        sections: eq_sections(settings, rate),
    }
}

fn eq_sections(settings: EqSettings, rate: SampleRate) -> EqSections {
    let rate = f64::from(rate.as_f32());
    let warped = |hz: Hertz| (std::f64::consts::PI * f64::from(hz.as_f32()) / rate).tan();
    let shelf = |hz: Hertz, db: Decibels, high: bool| {
        let k = warped(hz);
        let gain = 10.0_f64.powf(f64::from(db.as_f32()) / 20.0);
        let (lo, hi) = if high { (1.0, gain) } else { (gain, 1.0) };
        [
            (hi + k * lo) / (1.0 + k),
            (k * lo - hi) / (1.0 + k),
            (k - 1.0) / (k + 1.0),
        ]
    };
    let gain = 10.0_f64.powf(f64::from(settings.mid_gain.as_f32()) / 40.0);
    let g = warped(settings.mid_frequency);
    let k = 1.0 / (f64::from(settings.mid_q.as_f32()) * gain);
    let a1 = 1.0 / (1.0 + g * (g + k));
    EqSections {
        low: shelf(settings.low_frequency, settings.low_gain, false),
        mid: [a1, g * a1, g * g * a1, k * (gain * gain - 1.0)],
        high: shelf(settings.high_frequency, settings.high_gain, true),
    }
}
