use std::cmp::Ordering;

use crate::{midi::*, units::*};

mod amplitude;
mod choices;
mod frequency;
mod midi;
mod normalized;
mod pitch;
mod samples;
mod time;

const NEG_ZERO_BITS: u32 = (-0.0_f32).to_bits();
const POS_ZERO_BITS: u32 = 0.0_f32.to_bits();

fn assert_value_traits<T: Copy + Send + Sync + std::fmt::Debug + std::fmt::Display + 'static>() {}

#[test]
fn all_eighteen_types_and_error_are_copy_send_sync_display() {
    assert_value_traits::<Hertz>();
    assert_value_traits::<Seconds>();
    assert_value_traits::<Milliseconds>();
    assert_value_traits::<Gain>();
    assert_value_traits::<Decibels>();
    assert_value_traits::<Cents>();
    assert_value_traits::<Semitones>();
    assert_value_traits::<Ratio>();
    assert_value_traits::<NormalizedValue>();
    assert_value_traits::<BipolarValue>();
    assert_value_traits::<SampleRate>();
    assert_value_traits::<DeviceSampleRate>();
    assert_value_traits::<Bpm>();
    assert_value_traits::<MidiNote>();
    assert_value_traits::<MidiChannel>();
    assert_value_traits::<MidiCcNumber>();
    assert_value_traits::<Velocity>();
    assert_value_traits::<SampleCount>();
    assert_value_traits::<UnitError>();
}
