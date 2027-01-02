//! Runs on the audio thread.
use super::Quantity;
use crate::{
    controller::BipolarValue,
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
            _rate: SampleRate,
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
            derive(&mut moved);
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
fn derive(node: &mut PreparedNode) {
    match node {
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
