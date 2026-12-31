//! Runs on the audio thread.
use super::Quantity;
use crate::{
    inserts::EqSettings,
    node::kernels::{ControlIndex, PreparedNode},
    quantities::{Decibels, Hertz, NormalizedValue, ParameterValue, Resonance, SampleRate},
    voice::FormantFilterSettings,
};

/// The values that the parameters of one node reach in this quantum.
struct Moved<'a> {
    ramps: &'a [f32],
    quantum: usize,
    rate: SampleRate,
}

impl Moved<'_> {
    fn reached<T: Quantity>(&self, control: usize, base: T, low: f32, high: f32) -> T {
        let end = control.saturating_add(1).saturating_mul(self.quantum);
        let Some(value) = self.ramps.get(end.saturating_sub(1)) else {
            return base;
        };
        let high = high.min(T::highest(self.rate));
        T::held(value.max(low).min(high)).unwrap_or(base)
    }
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

        /// The record for this quantum, or `None` while every parameter rests on its setting.
        pub(crate) fn record(
            prepared: &PreparedNode,
            ramps: &[f32],
            quantum: usize,
        ) -> Option<PreparedNode> {
            match prepared {
                $(PreparedNode::$kind { settings, rate, .. } => {
                    let moved = Moved { ramps, quantum, rate: *rate };
                    let mut next: $settings = *settings;
                    $(next.$field = moved.reached($index, settings.$field, $low, $high);)+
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
                $(PreparedNode::$kind { settings, .. } => match control.as_u8() {
                    $($index => Some(settings.$field.parameter()),)+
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

fn eq_sections(settings: EqSettings, rate: SampleRate) -> [[f64; 5]; 3] {
    let rate = f64::from(rate.as_f32());
    let shelf = |hz: f32, db: f32, high: bool| {
        let k = (std::f64::consts::PI * f64::from(hz) / rate).tan();
        let gain = 10.0_f64.powf(f64::from(db) / 20.0);
        let (lo, hi) = if high { (1.0, gain) } else { (gain, 1.0) };
        [
            (hi + k * lo) / (1.0 + k),
            (k * lo - hi) / (1.0 + k),
            0.0,
            (k - 1.0) / (k + 1.0),
            0.0,
        ]
    };
    let a = 10.0_f64.powf(f64::from(settings.mid_gain.as_f32()) / 40.0);
    let (s, c) =
        (std::f64::consts::TAU * f64::from(settings.mid_frequency.as_f32()) / rate).sin_cos();
    let alpha = s / (2.0 * f64::from(settings.mid_q.as_f32()));
    let denom = 1.0 + alpha / a;
    [
        shelf(
            settings.low_frequency.as_f32(),
            settings.low_gain.as_f32(),
            false,
        ),
        [
            (1.0 + alpha * a) / denom,
            -2.0 * c / denom,
            (1.0 - alpha * a) / denom,
            -2.0 * c / denom,
            (1.0 - alpha / a) / denom,
        ],
        shelf(
            settings.high_frequency.as_f32(),
            settings.high_gain.as_f32(),
            true,
        ),
    ]
}
