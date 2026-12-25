//! Normalized and bipolar domains.
use super::*;

#[test]
fn normalized_and_bipolar_checked_saturating_and_conversions() {
    // NormalizedValue checked
    for valid in [-0.0_f32, 0.0, 0.25, 0.5, 1.0] {
        let n = NormalizedValue::new(valid).expect("valid normalized");
        assert_eq!(n.as_f32().to_bits(), valid.to_bits());
        assert_eq!(
            NormalizedValue::try_from(valid).unwrap().as_f32().to_bits(),
            valid.to_bits()
        );
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = NormalizedValue::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotFinite {
                unit: "NormalizedValue",
                ..
            }
        ));
        assert!(err.to_string().contains("NormalizedValue"));
    }
    for bad in [-0.0001_f32, -1.0, 1.0001, 5.0] {
        let err = NormalizedValue::new(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutsideRange {
                unit: "NormalizedValue",
                value: bad,
                min: 0.0,
                max: 1.0
            }
        );
        assert!(err.to_string().contains("NormalizedValue"));
    }

    // NormalizedValue saturating
    assert_eq!(
        NormalizedValue::saturating(f32::NAN).as_f32().to_bits(),
        POS_ZERO_BITS
    );
    assert_eq!(
        NormalizedValue::saturating(f32::NEG_INFINITY),
        NormalizedValue::MIN
    );
    assert_eq!(NormalizedValue::saturating(-0.5), NormalizedValue::MIN);
    assert_eq!(NormalizedValue::saturating(1.5), NormalizedValue::MAX);
    assert_eq!(
        NormalizedValue::saturating(f32::INFINITY),
        NormalizedValue::MAX
    );
    assert_eq!(
        NormalizedValue::saturating(-0.0).as_f32().to_bits(),
        NEG_ZERO_BITS
    );
    assert_eq!(NormalizedValue::saturating(0.5), NormalizedValue::CENTER);

    // NormalizedValue conversions & ordering
    assert_eq!(NormalizedValue::MIN.to_bipolar(), BipolarValue::MIN);
    assert_eq!(NormalizedValue::CENTER.to_bipolar(), BipolarValue::ZERO);
    assert_eq!(NormalizedValue::MAX.to_bipolar(), BipolarValue::MAX);
    assert_eq!(NormalizedValue::MIN.invert(), NormalizedValue::MAX);
    assert_eq!(NormalizedValue::MAX.invert(), NormalizedValue::MIN);
    assert_eq!(
        NormalizedValue::new(-0.0)
            .unwrap()
            .total_cmp(&NormalizedValue::ZERO),
        Ordering::Less
    );
    assert_eq!(NormalizedValue::CENTER.to_string(), "0.5");

    // BipolarValue checked
    for valid in [-1.0_f32, -0.5, -0.0, 0.0, 0.5, 1.0] {
        let b = BipolarValue::new(valid).expect("valid bipolar");
        assert_eq!(b.as_f32().to_bits(), valid.to_bits());
        assert_eq!(
            BipolarValue::try_from(valid).unwrap().as_f32().to_bits(),
            valid.to_bits()
        );
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = BipolarValue::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotFinite {
                unit: "BipolarValue",
                ..
            }
        ));
        assert!(err.to_string().contains("BipolarValue"));
    }
    for bad in [-1.0001_f32, -5.0, 1.0001, 5.0] {
        let err = BipolarValue::new(bad).unwrap_err();
        assert_eq!(
            err,
            UnitError::OutsideRange {
                unit: "BipolarValue",
                value: bad,
                min: -1.0,
                max: 1.0
            }
        );
        assert!(err.to_string().contains("BipolarValue"));
    }

    // BipolarValue saturating
    assert_eq!(
        BipolarValue::saturating(f32::NAN).as_f32().to_bits(),
        POS_ZERO_BITS
    );
    assert_eq!(
        BipolarValue::saturating(f32::NEG_INFINITY),
        BipolarValue::MIN
    );
    assert_eq!(BipolarValue::saturating(-2.0), BipolarValue::MIN);
    assert_eq!(BipolarValue::saturating(2.0), BipolarValue::MAX);
    assert_eq!(BipolarValue::saturating(f32::INFINITY), BipolarValue::MAX);
    assert_eq!(
        BipolarValue::saturating(-0.0).as_f32().to_bits(),
        NEG_ZERO_BITS
    );
    assert_eq!(
        BipolarValue::saturating(-0.25),
        BipolarValue::new(-0.25).unwrap()
    );

    // BipolarValue conversions, Neg & ordering
    assert_eq!(BipolarValue::MIN.to_normalized(), NormalizedValue::MIN);
    assert_eq!(BipolarValue::ZERO.to_normalized(), NormalizedValue::CENTER);
    assert_eq!(BipolarValue::MAX.to_normalized(), NormalizedValue::MAX);
    assert_eq!(-BipolarValue::MAX, BipolarValue::MIN);
    assert_eq!((-BipolarValue::ZERO).as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(
        BipolarValue::new(-0.0)
            .unwrap()
            .total_cmp(&BipolarValue::ZERO),
        Ordering::Less
    );
    assert_eq!(BipolarValue::MIN.to_string(), "-1");
}
