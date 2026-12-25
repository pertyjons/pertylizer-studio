//! Cent and semitone domains.
use super::*;

#[test]
fn cents_and_semitones_domain_conversions_and_exact_zero() {
    let neg_zero_c = Cents::new(-0.0).unwrap();
    assert_eq!(neg_zero_c.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_c.total_cmp(&Cents::ZERO), Ordering::Less);
    assert_eq!(neg_zero_c.to_semitones().as_f32().to_bits(), NEG_ZERO_BITS);

    let neg_zero_st = Semitones::new(-0.0).unwrap();
    assert_eq!(neg_zero_st.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_st.total_cmp(&Semitones::ZERO), Ordering::Less);
    assert_eq!(
        neg_zero_st.to_cents().unwrap().as_f32().to_bits(),
        NEG_ZERO_BITS
    );

    assert_eq!(Cents::OCTAVE.to_semitones(), Semitones::OCTAVE);
    assert_eq!(
        Semitones::from(Cents::SEMITONE),
        Semitones::new(1.0).unwrap()
    );
    assert_eq!(Semitones::OCTAVE.to_cents(), Ok(Cents::OCTAVE));
    assert_eq!(Cents::try_from(Semitones::OCTAVE), Ok(Cents::OCTAVE));
    assert_eq!(-Cents::SEMITONE, Cents::new(-100.0).unwrap());
    assert_eq!(-Semitones::OCTAVE, Semitones::new(-12.0).unwrap());

    assert_eq!(
        Cents::SEMITONE.checked_add(Cents::SEMITONE),
        Ok(Cents::new(200.0).unwrap())
    );
    assert_eq!(
        Semitones::OCTAVE.checked_sub(Semitones::new(5.0).unwrap()),
        Ok(Semitones::new(7.0).unwrap())
    );

    assert!(matches!(
        Semitones::new(f32::MAX).unwrap().to_cents(),
        Err(UnitError::NotFinite { unit: "Cents", value }) if value.is_infinite()
    ));
    assert!(matches!(
        Cents::new(f32::MAX)
            .unwrap()
            .checked_add(Cents::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite { unit: "Cents", .. })
    ));
    assert!(matches!(
        Semitones::new(f32::MAX)
            .unwrap()
            .checked_add(Semitones::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite {
            unit: "Semitones",
            ..
        })
    ));

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(
            Cents::new(bad),
            Err(UnitError::NotFinite { unit: "Cents", .. })
        ));
        assert!(matches!(
            Semitones::new(bad),
            Err(UnitError::NotFinite {
                unit: "Semitones",
                ..
            })
        ));
    }

    assert_eq!(Cents::SEMITONE.to_string(), "100 cents");
    assert_eq!(Semitones::OCTAVE.to_string(), "12 st");
}
