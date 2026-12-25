//! MIDI identity and velocity domains.
use super::*;

#[test]
fn midi_identities_and_velocity_domains_and_errors() {
    // MidiNote
    for n in 0..=127_u8 {
        let note = MidiNote::new(n).expect("valid 7-bit note");
        assert_eq!(note.as_u8(), n);
        assert_eq!(u8::from(note), n);
        assert_eq!(note.as_index(), usize::from(n));
        assert_eq!(MidiNote::try_from(n), Ok(note));
    }
    for n in 128..=255_u8 {
        let err = MidiNote::new(n).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutOfRangeU8 {
                unit: "MidiNote",
                value: n,
                min: 0,
                max: 127
            }
        );
        assert!(err.to_string().contains("MidiNote"));
        assert!(err.to_string().contains(&n.to_string()));
    }
    assert_eq!(MidiNote::MIN.octave(), -1);
    assert_eq!(MidiNote::A0.as_u8(), 21);
    assert_eq!(MidiNote::A0.octave(), 0);
    assert_eq!(MidiNote::A0.pitch_class(), 9);
    assert_eq!(MidiNote::C4.as_u8(), 60);
    assert_eq!(MidiNote::C4.octave(), 4);
    assert_eq!(MidiNote::C4.pitch_class(), 0);
    assert_eq!(MidiNote::A4.as_u8(), 69);
    assert_eq!(MidiNote::A4.pitch_class(), 9);
    assert_eq!(MidiNote::C8.as_u8(), 108);
    assert_eq!(MidiNote::C8.octave(), 8);
    assert_eq!(MidiNote::C8.pitch_class(), 0);
    assert_eq!(MidiNote::MAX.octave(), 9);
    assert_eq!(MidiNote::A4.to_string(), "note 69");

    // MidiChannel
    for ch in 1..=16_u8 {
        let channel = MidiChannel::new(ch).expect("valid MIDI channel");
        assert_eq!(channel.as_u8(), ch);
        assert_eq!(u8::from(channel), ch);
        assert_eq!(channel.as_zero_based(), ch - 1);
        assert_eq!(channel.as_index(), usize::from(ch - 1));
        assert_eq!(MidiChannel::from_zero_based(ch - 1), Ok(channel));
        assert_eq!(MidiChannel::try_from(ch), Ok(channel));
    }
    for bad in [0_u8, 17, 255] {
        let err = MidiChannel::new(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutOfRangeU8 {
                unit: "MidiChannel",
                value: bad,
                min: 1,
                max: 16
            }
        );
        assert!(err.to_string().contains("MidiChannel"));
        assert!(err.to_string().contains(&bad.to_string()));
    }
    for bad in [16_u8, 17, 255] {
        let err = MidiChannel::from_zero_based(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutOfRangeU8 {
                unit: "MidiChannel",
                value: bad,
                min: 0,
                max: 15
            }
        );
    }
    assert_eq!(MidiChannel::CH1.to_string(), "Ch 1");
    assert_eq!(MidiChannel::DRUMS.as_u8(), 10);

    // MidiCcNumber
    for cc in 0..=127_u8 {
        let num = MidiCcNumber::new(cc).expect("valid 7-bit CC");
        assert_eq!(num.as_u8(), cc);
        assert_eq!(u8::from(num), cc);
        assert_eq!(num.as_index(), usize::from(cc));
        assert_eq!(MidiCcNumber::try_from(cc), Ok(num));
    }
    for bad in 128..=255_u8 {
        let err = MidiCcNumber::new(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutOfRangeU8 {
                unit: "MidiCcNumber",
                value: bad,
                min: 0,
                max: 127
            }
        );
        assert!(err.to_string().contains("MidiCcNumber"));
    }
    assert_eq!(MidiCcNumber::MOD_WHEEL.as_u8(), 1);
    assert_eq!(MidiCcNumber::MOD_WHEEL.to_string(), "CC 1");

    // Velocity
    for valid in [-0.0_f32, 0.0, 0.5, 1.0] {
        let v = Velocity::new(valid).expect("valid velocity");
        assert_eq!(v.as_f32().to_bits(), valid.to_bits());
        assert_eq!(
            Velocity::try_from(valid).unwrap().as_f32().to_bits(),
            valid.to_bits()
        );
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = Velocity::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotFinite {
                unit: "Velocity",
                ..
            }
        ));
        assert!(err.to_string().contains("Velocity"));
    }
    for bad in [-0.01_f32, 1.01, 2.0] {
        let err = Velocity::new(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutsideRange {
                unit: "Velocity",
                value: bad,
                min: 0.0,
                max: 1.0
            }
        );
        assert!(err.to_string().contains("Velocity"));
    }
    assert_eq!(
        Velocity::saturating(f32::NAN).as_f32().to_bits(),
        POS_ZERO_BITS
    );
    assert_eq!(Velocity::saturating(f32::NEG_INFINITY), Velocity::SILENT);
    assert_eq!(Velocity::saturating(-0.2), Velocity::SILENT);
    assert_eq!(Velocity::saturating(1.2), Velocity::FULL);
    assert_eq!(Velocity::saturating(f32::INFINITY), Velocity::FULL);
    assert_eq!(Velocity::saturating(-0.0).as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(Velocity::from_midi_u7(0), Ok(Velocity::SILENT));
    assert_eq!(Velocity::from_midi_u7(127), Ok(Velocity::FULL));
    assert_eq!(Velocity::from_midi_u7(64).unwrap().to_midi_u7(), 64);
    assert_eq!(Velocity::new(-0.0).unwrap().to_midi_u7(), 0);
    assert_eq!(
        Velocity::from_midi_u7(128),
        Err(UnitError::OutOfRangeU8 {
            unit: "Velocity",
            value: 128,
            min: 0,
            max: 127
        })
    );
    assert_eq!(
        Velocity::new(-0.0).unwrap().total_cmp(&Velocity::SILENT),
        Ordering::Less
    );
    assert_eq!(Velocity::FULL.to_string(), "1");
}
