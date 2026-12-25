//! Duration and tempo domains.
use super::*;

#[test]
fn seconds_and_milliseconds_domain_conversions_and_exact_zero() {
    let neg_zero_s = Seconds::new(-0.0).unwrap();
    assert_eq!(neg_zero_s.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_s, Seconds::ZERO);
    assert_eq!(neg_zero_s.total_cmp(&Seconds::ZERO), Ordering::Less);
    assert_eq!(
        neg_zero_s.to_milliseconds().unwrap().as_f32().to_bits(),
        NEG_ZERO_BITS
    );

    let neg_zero_ms = Milliseconds::new(-0.0).unwrap();
    assert_eq!(neg_zero_ms.as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!(neg_zero_ms, Milliseconds::ZERO);
    assert_eq!(neg_zero_ms.total_cmp(&Milliseconds::ZERO), Ordering::Less);
    assert_eq!(neg_zero_ms.to_seconds().as_f32().to_bits(), NEG_ZERO_BITS);

    assert_eq!(
        Seconds::ONE.to_milliseconds(),
        Ok(Milliseconds::new(1000.0).unwrap())
    );
    assert_eq!(
        Milliseconds::try_from(Seconds::ONE),
        Ok(Milliseconds::new(1000.0).unwrap())
    );
    assert_eq!(
        Seconds::from(Milliseconds::new(250.0).unwrap()),
        Seconds::new(0.25).unwrap()
    );
    assert_eq!(
        Seconds::from_milliseconds(Milliseconds::new(500.0).unwrap()),
        Seconds::new(0.5).unwrap()
    );

    // Overflowing seconds -> milliseconds refuses instead of returning infinity.
    assert!(matches!(
        Seconds::new(f32::MAX).unwrap().to_milliseconds(),
        Err(UnitError::NotFinite { unit: "Milliseconds", value }) if value.is_infinite()
    ));
    assert!(matches!(
        Seconds::new(f32::MAX)
            .unwrap()
            .checked_add(Seconds::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite {
            unit: "Seconds",
            ..
        })
    ));
    assert!(matches!(
        Milliseconds::new(f32::MAX)
            .unwrap()
            .checked_add(Milliseconds::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite {
            unit: "Milliseconds",
            ..
        })
    ));

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(
            Seconds::new(bad),
            Err(UnitError::NotFinite {
                unit: "Seconds",
                ..
            })
        ));
        assert!(matches!(
            Milliseconds::new(bad),
            Err(UnitError::NotFinite {
                unit: "Milliseconds",
                ..
            })
        ));
    }

    let err_s = Seconds::new(-0.001).unwrap_err();
    assert!(matches!(
        err_s,
        UnitError::Negative {
            unit: "Seconds",
            ..
        }
    ));
    assert!(err_s.to_string().contains("Seconds"));
    assert!(err_s.to_string().contains("-0.001"));

    let err_ms = Milliseconds::new(-1.0).unwrap_err();
    assert!(matches!(
        err_ms,
        UnitError::Negative {
            unit: "Milliseconds",
            ..
        }
    ));
    assert!(err_ms.to_string().contains("Milliseconds"));
    assert!(err_ms.to_string().contains("-1"));

    assert_eq!(Seconds::ONE.to_string(), "1 s");
    assert_eq!(Milliseconds::new(12.5).unwrap().to_string(), "12.5 ms");
}

#[test]
fn bpm_enforces_f64_domain_and_adr0049_finite_period() {
    assert_eq!(Bpm::DEFAULT.as_f64(), 120.0);
    assert_eq!(Bpm::DEFAULT.beat_period_seconds(), 0.5);
    assert_eq!(Bpm::try_from(120.0), Ok(Bpm::DEFAULT));

    for valid in [1e-300_f64, 20.0, 120.0, 300.0, f64::MAX] {
        let bpm = Bpm::new(valid).expect("valid bpm");
        assert_eq!(bpm.as_f64().to_bits(), valid.to_bits());
        assert!(bpm.beat_period_seconds().is_finite());
        assert!(bpm.beat_period_seconds() > 0.0);
    }

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let err = Bpm::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotFiniteF64 { unit: "Bpm", .. }));
        assert!(err.to_string().contains("Bpm"));
    }

    for bad in [-120.0_f64, -0.0, 0.0] {
        let err = Bpm::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotPositiveF64 { unit: "Bpm", .. }));
        assert!(err.to_string().contains("Bpm"));
    }

    // ADR-0049: both normal values below 60.0 / f64::MAX (e.g. 3.0e-308) and
    // subnormals (e.g. 1e-308) overflow 60.0 / bpm to infinity and must refuse.
    for tiny_bpm in [3.0e-308_f64, 1e-308_f64] {
        assert!(tiny_bpm > 0.0 && tiny_bpm.is_finite());
        assert!(!(60.0 / tiny_bpm).is_finite());
        let err = Bpm::new(tiny_bpm).unwrap_err();
        assert_eq!(err, UnitError::NonFiniteBeatPeriod { bpm: tiny_bpm });
        let msg = err.to_string();
        assert!(msg.contains("Bpm"), "{msg}");
        assert!(msg.contains(&tiny_bpm.to_string()), "{msg}");
    }

    assert_eq!(
        Bpm::new(90.0).unwrap().total_cmp(&Bpm::DEFAULT),
        Ordering::Less
    );
    assert_eq!(Bpm::DEFAULT.to_string(), "120 BPM");
}
