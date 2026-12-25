//! What a prepared tuning guarantees.
//!
//! `SOUND-INV-021` requires it to be total over the key range, deterministic, digested, and
//! refusing of any key that does not resolve usably. These check each of those on its own.

use crate::quantities::{Hertz, MidiNote};
use crate::tuning::{PreparedTuning, TuningError, TuningTable};

fn twelve_tet_reference_hz(midi_note: u8) -> f32 {
    440.0 * 2.0_f32.powf((f32::from(midi_note) - 69.0) / 12.0)
}

#[test]
fn every_key_in_range_resolves() {
    let tuning = PreparedTuning::equal_temperament().expect("equal temperament prepares");
    for raw in 0..=127_u8 {
        let key = MidiNote::new(raw).expect("a keyboard position");
        let hz = tuning.frequency_of(key).as_f32();
        assert!(
            hz.is_finite() && hz > 0.0,
            "{key} resolved to {hz}, and a prepared tuning is total over the range"
        );
    }
}

#[test]
fn a_key_outside_the_keyboard_cannot_be_built() {
    assert!(
        MidiNote::new(128).is_err(),
        "128 is not a keyboard position, and refusing it is what stops it becoming 127"
    );
    assert!(MidiNote::new(127).is_ok());
}

/// Out-of-range keys are refused rather than silently clamped to key 127.
#[test]
fn an_out_of_range_key_is_refused_rather_than_becoming_a_different_note() {
    assert!(MidiNote::new(200).is_err());
    assert!(MidiNote::new(255).is_err());
}

#[test]
fn equal_temperament_puts_a4_at_440_hz() {
    let tuning = PreparedTuning::equal_temperament().expect("prepares");
    let a4 = MidiNote::new(69).expect("A4 is a keyboard position");
    let hz = tuning.frequency_of(a4).as_f32();
    assert!(
        (hz - 440.0).abs() < 0.01,
        "A4 is the reference pitch equal temperament is defined against; got {hz}"
    );
}

/// Two preparations of one definition are the same table, which is what the digest asserts.
#[test]
fn preparation_is_deterministic() {
    let first = PreparedTuning::equal_temperament().expect("prepares");
    let second = PreparedTuning::equal_temperament().expect("prepares");
    assert_eq!(first.digest(), second.digest());
    assert_eq!(first, second);
}

/// And two different scales are two different digests, or the digest says nothing.
#[test]
fn two_scales_do_not_share_a_digest() {
    let equal = PreparedTuning::equal_temperament().expect("prepares");
    let just = PreparedTuning::prepare(&TuningTable::just_intonation()).expect("prepares");
    let pythagorean = PreparedTuning::prepare(&TuningTable::pythagorean()).expect("prepares");
    let et31 = PreparedTuning::prepare(&TuningTable::equal_temperament_31()).expect("prepares");
    assert_ne!(
        equal.digest(),
        just.digest(),
        "just intonation and equal temperament are audibly different and must not report as one"
    );
    assert_ne!(equal.digest(), pythagorean.digest());
    assert_ne!(just.digest(), pythagorean.digest());
    assert_ne!(equal.digest(), et31.digest());
}

/// A scale with more than twelve notes to the octave prepares like any other.
///
/// This is the case the whole decision exists for: under option A the producer would resolve
/// it and V2 would never see a key at all.
#[test]
fn a_non_twelve_tone_scale_prepares() {
    let nineteen =
        PreparedTuning::prepare(&TuningTable::equal_temperament_19()).expect("19-TET prepares");
    let equal = PreparedTuning::equal_temperament().expect("prepares");
    assert_ne!(nineteen.digest(), equal.digest());

    // Its steps are smaller, so a semitone up from A4 is a smaller interval than in 12-TET.
    let a4 = MidiNote::new(69).expect("a key");
    let next = MidiNote::new(70).expect("a key");
    let step_19 = nineteen.frequency_of(next).as_f32() / nineteen.frequency_of(a4).as_f32();
    let step_12 = equal.frequency_of(next).as_f32() / equal.frequency_of(a4).as_f32();
    assert!(
        step_19 < step_12,
        "19 steps to the octave is a smaller step than 12: {step_19} against {step_12}"
    );
}

/// A key that does not resolve usably is refused where a diagnostic is still possible.
#[test]
fn a_table_with_an_unusable_key_is_refused_and_names_it() {
    let mut values = [Hertz::A4; 128];
    values[60] = Hertz::ZERO;
    match PreparedTuning::from_frequencies(values) {
        Err(TuningError::KeyNotUsable { key, frequency }) => {
            assert_eq!(key.as_u8(), 60);
            assert!(
                !frequency.is_finite() || frequency <= 0.0,
                "the refusal must name a frequency that is actually unusable; got {frequency}"
            );
        }
        Ok(_) => panic!("a table resolving a key to zero hertz must not prepare"),
    }
}

#[test]
fn velocity_refuses_what_it_cannot_represent() {
    use crate::quantities::Velocity;

    assert!(Velocity::new(0.0).is_ok(), "a silent note is representable");
    assert!(Velocity::new(1.0).is_ok());
    assert!(Velocity::new(0.5).is_ok());
    assert!(Velocity::new(-0.1).is_err());
    assert!(Velocity::new(1.1).is_err());
    assert!(Velocity::new(1.5).is_err());
    assert!(Velocity::new(f32::NAN).is_err());
    assert!(Velocity::new(f32::INFINITY).is_err());
}

/// `PreparedTuning::from_frequencies` validates numeric usability of all 128 entries, not
/// whether an authored mapping intentionally defined every key (authored completeness belongs
/// to `perty_project::tuning`).
#[test]
fn preparation_validates_values_and_not_definedness() {
    let mut values = [Hertz::A4; 128];
    let tiny = Hertz::new(7.5e-19).expect("positive finite frequency");
    values[0] = tiny;
    let prepared =
        PreparedTuning::from_frequencies(values).expect("positive finite table prepares");
    let unmapped = MidiNote::new(0).expect("a key");
    assert!(
        prepared.frequency_of(unmapped).as_f32() < 1.0,
        "a tiny positive frequency passes numeric validation without claiming authored definedness"
    );
}

/// ADR-0026 clause 6: a lowered project's root and its notes resolve through V2's twelve-tone
/// table, which matches the `440 * 2^((key - 69) / 12)` `f32` formula bit for bit over every
/// key.
#[test]
fn the_twelve_tone_table_is_v1s_formula_bit_for_bit() {
    let tuning = PreparedTuning::equal_temperament().expect("equal temperament prepares");
    for raw in 0..=127_u8 {
        let key = MidiNote::new(raw).expect("a keyboard position");
        let v2 = tuning.frequency_of(key).as_f32();
        let expected = twelve_tet_reference_hz(raw);
        assert_eq!(
            v2.to_bits(),
            expected.to_bits(),
            "{key}: V2 resolves {v2} where 12-TET formula computes {expected}"
        );
    }
}

#[test]
fn complete_derived_tables_preserve_the_existing_digest_and_refuse_unusable_keys() {
    let authored = TuningTable::equal_temperament_19();
    let mut values = [Hertz::ZERO; 128];
    for key in 0..128_u8 {
        values[usize::from(key)] = authored.note_to_freq(MidiNote::new(key).unwrap());
    }
    let expected = PreparedTuning::prepare(&authored).unwrap();
    assert_eq!(PreparedTuning::from_frequencies(values).unwrap(), expected);
    for invalid in [0.0, -1.0] {
        let mut broken = values;
        broken[37] = Hertz::new(invalid).unwrap();
        assert!(matches!(
            PreparedTuning::from_frequencies(broken),
            Err(TuningError::KeyNotUsable { key, .. }) if key.as_u8() == 37
        ));
    }
    for non_finite in [f32::NAN, f32::INFINITY] {
        assert!(Hertz::new(non_finite).is_err());
    }
}
