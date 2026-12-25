//! Gain, decibel and ratio domains.
use super::*;

#[test]
fn gain_decibels_and_ratio_domains_and_errors() {
    // Gain
    let neg_zero_g = Gain::new(-0.0).unwrap();
    assert_eq!(neg_zero_g.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_g.total_cmp(&Gain::SILENT), Ordering::Less);
    assert_eq!((-Gain::UNITY), Gain::new(-1.0).unwrap());
    assert_eq!(
        Gain::new(2.0)
            .unwrap()
            .checked_mul(Gain::new(-0.5).unwrap()),
        Ok(Gain::new(-1.0).unwrap())
    );
    assert!(matches!(
        Gain::new(f32::MAX)
            .unwrap()
            .checked_mul(Gain::new(2.0).unwrap()),
        Err(UnitError::NotFinite { unit: "Gain", .. })
    ));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = Gain::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotFinite { unit: "Gain", .. }));
        assert!(err.to_string().contains("Gain"));
    }
    assert_eq!(Gain::UNITY.to_string(), "x1");

    // Decibels (rejects -inf unlike V1)
    let neg_zero_db = Decibels::new(-0.0).unwrap();
    assert_eq!(neg_zero_db.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_db.total_cmp(&Decibels::ZERO), Ordering::Less);
    assert_eq!((-Decibels::new(6.0).unwrap()), Decibels::new(-6.0).unwrap());
    assert_eq!(
        Decibels::new(-6.0)
            .unwrap()
            .checked_add(Decibels::new(6.0).unwrap()),
        Ok(Decibels::ZERO)
    );
    assert_eq!(
        Decibels::new(3.0)
            .unwrap()
            .checked_sub(Decibels::new(9.0).unwrap()),
        Ok(Decibels::new(-6.0).unwrap())
    );
    assert!(matches!(
        Decibels::new(f32::MAX)
            .unwrap()
            .checked_add(Decibels::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite {
            unit: "Decibels",
            ..
        })
    ));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = Decibels::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotFinite {
                unit: "Decibels",
                ..
            }
        ));
        assert!(err.to_string().contains("Decibels"));
    }
    assert_eq!(Decibels::new(-6.0).unwrap().to_string(), "-6 dB");

    // Ratio (strictly positive)
    assert_eq!(Ratio::try_from(4.0), Ok(Ratio::new(4.0).unwrap()));
    assert_eq!(
        Ratio::UNITY.total_cmp(&Ratio::new(2.0).unwrap()),
        Ordering::Less
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = Ratio::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotFinite { unit: "Ratio", .. }));
        assert!(err.to_string().contains("Ratio"));
    }
    for bad in [-2.0_f32, -0.0, 0.0] {
        let err = Ratio::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotPositive { unit: "Ratio", .. }));
        assert!(err.to_string().contains("Ratio"));
    }
    assert_eq!(Ratio::new(4.0).unwrap().to_string(), "4:1");
}
