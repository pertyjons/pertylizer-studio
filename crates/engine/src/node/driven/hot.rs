//! Runs on the audio thread.
use super::Quantity;
use crate::{
    controller::BipolarValue,
    inserts::{EqSections, EqSettings},
    node::kernels::{ControlIndex, PreparedNode},
    quantities::{
        BitDepth, Decibels, FrequencyOffset, Gain, Hertz, MidiNote, Milliseconds, NormalizedValue,
        Octaves, ParameterValue, PitchCents, Ratio, Resonance, SampleRate, Seconds, Semitones,
    },
    voice::{
        EnvelopeTimeScale, PreparedMultimodeFilter, PreparedOscillator, SidFrequencyRegister,
        SidPulseWidthRegister, SidSequenceLength, SidSequenceRate, SidWaveformMask, StepCount,
    },
};

/// The value of a slot inside what the kernel can take, or `base` where it is no number.
fn held<T: Quantity>(value: f32, base: T, low: f32, high: f32) -> T {
    T::held(value.max(low).min(high)).unwrap_or(base)
}

/// A prepared record, and where it keeps its settings.
macro_rules! settings {
    (MultimodeFilter, $settings:ident) => {
        PreparedNode::MultimodeFilter(PreparedMultimodeFilter {
            settings: $settings,
            ..
        })
    };
    (Oscillator, $settings:ident) => {
        PreparedNode::Oscillator(PreparedOscillator {
            settings: $settings,
            ..
        })
    };
    ($kind:ident, $settings:ident) => {
        PreparedNode::$kind {
            settings: $settings,
            ..
        }
    };
}

/// The settings that every source can move, with one row for each: its number in its
/// kind, its name, its place in the record, its quantity, and the range that the kernel can take.
macro_rules! driven {
    ($($kind:ident {
        $($index:literal $name:ident ($($place:tt)+): $quantity:ty, $low:literal to $high:literal;)+
    })+) => {
        pub(in crate::node) const fn controls(
            kind: crate::node::NodeKindId,
        ) -> &'static [crate::node::ControlSpec<'static>] {
            match kind {
                $(crate::node::NodeKindId::$kind => const {
                    &[$(super::control::<$quantity>($index, stringify!($name)),)+]
                },)+
                _ => &[],
            }
        }

        /// The record for this quantum, or `None` while every slot rests on its setting.
        pub(crate) fn record(
            prepared: &PreparedNode,
            rate: SampleRate,
            slots: impl Iterator<Item = (ControlIndex, ParameterValue)>,
        ) -> Option<PreparedNode> {
            let mut moved = *prepared;
            match (prepared, &mut moved) {
                $((settings!($kind, settings), settings!($kind, next)) => {
                    for (control, value) in slots {
                        match control.as_driven() {
                            $(Some($index) => {
                                let value = value.as_f32();
                                next.$($place)+ =
                                    held::<$quantity>(value, settings.$($place)+, $low, $high);
                            })+
                            _ => {}
                        }
                    }
                    if next == settings {
                        return None;
                    }
                })+
                _ => return None,
            }
            derive(&mut moved, rate);
            Some(moved)
        }

        /// The first setting that lies outside the range of its kernel.
        pub(crate) fn outside(prepared: &PreparedNode) -> Option<&'static str> {
            match prepared {
                $(settings!($kind, settings) => {
                    $(if !($low..=$high).contains(&settings.$($place)+.parameter().as_f32()) {
                        return Some(stringify!($name));
                    })+
                    None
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
                $(settings!($kind, settings) => match control.as_driven() {
                    $(Some($index) => Some(settings.$($place)+.parameter()),)+
                    _ => None,
                },)+
                _ => None,
            }
        }
    };
}

include!("table.rs");

/// What else a record holds that follows from its settings.
fn derive(node: &mut PreparedNode, rate: SampleRate) {
    match node {
        PreparedNode::Eq { settings, sections } => *sections = eq_sections(*settings, rate),
        PreparedNode::Oscillator(prepared) => prepared.derive(),
        PreparedNode::MultimodeFilter(prepared) => prepared.derive(),
        PreparedNode::Euclidean {
            settings, pattern, ..
        } => *pattern = crate::voice::euclidean_pattern(*settings),
        PreparedNode::VoiceAmplifier {
            settings, gains, ..
        } => *gains = crate::dsp_math::pan_gains(settings.pan.as_f32()),
        _ => {}
    }
}

pub(crate) fn eq(settings: EqSettings, rate: SampleRate) -> PreparedNode {
    PreparedNode::Eq {
        settings,
        sections: eq_sections(settings, rate),
    }
}

fn eq_sections(settings: EqSettings, rate: SampleRate) -> EqSections {
    let rate = f64::from(rate.as_f32());
    // A corner that the sample rate cannot hold stops just below it.
    let warped = |hz: Hertz| {
        let turns = (f64::from(hz.as_f32()) / rate).min(0.499);
        (std::f64::consts::PI * turns).tan()
    };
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
