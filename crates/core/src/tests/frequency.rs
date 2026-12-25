//! Frequency and sample-rate domains.
use super::*;

#[test]
fn hertz_domain_exact_zero_arithmetic_and_errors() {
    for valid in [-20_000.0_f32, -0.0, 0.0, 440.0, f32::MAX, f32::MIN] {
        let hz = Hertz::new(valid).expect("finite frequency");
        assert_eq!(hz.as_f32().to_bits(), valid.to_bits());
        assert_eq!(
            Hertz::try_from(valid).unwrap().as_f32().to_bits(),
            valid.to_bits()
        );
    }

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = Hertz::new(bad).unwrap_err();
        assert!(matches!(err, UnitError::NotFinite { unit: "Hertz", .. }));
        let msg = err.to_string();
        assert!(msg.contains("Hertz"), "{msg}");
        assert!(msg.contains(&bad.to_string()), "{msg}");
    }

    let neg_zero = Hertz::new(-0.0).unwrap();
    let pos_zero = Hertz::ZERO;
    assert_eq!(neg_zero, pos_zero);
    assert_eq!(neg_zero.total_cmp(&pos_zero), Ordering::Less);
    assert_eq!((-pos_zero).as_f32().to_bits(), NEG_ZERO_BITS);
    assert_eq!((-neg_zero).as_f32().to_bits(), POS_ZERO_BITS);

    assert_eq!(
        Hertz::A4.checked_add(Hertz::ONE),
        Ok(Hertz::new(441.0).unwrap())
    );
    assert_eq!(Hertz::A4.checked_sub(Hertz::A4), Ok(Hertz::ZERO));
    assert!(matches!(
        Hertz::new(f32::MAX).unwrap().checked_add(Hertz::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite { unit: "Hertz", value }) if value.is_infinite()
    ));
    assert!(matches!(
        Hertz::new(f32::MIN).unwrap().checked_sub(Hertz::new(f32::MAX).unwrap()),
        Err(UnitError::NotFinite { unit: "Hertz", value }) if value.is_infinite()
    ));
    assert_eq!(Hertz::A4.to_string(), "440 Hz");
}

#[test]
fn sample_rate_domain_properties_and_errors() {
    for valid in [
        f32::MIN_POSITIVE,
        1.0,
        44_100.0,
        48_000.0,
        192_000.0,
        f32::MAX,
    ] {
        let rate = SampleRate::new(valid).expect("positive finite rate");
        assert_eq!(rate.as_f32().to_bits(), valid.to_bits());
        assert_eq!(SampleRate::try_from(valid), Ok(rate));
    }

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = SampleRate::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotFinite {
                unit: "SampleRate",
                ..
            }
        ));
        assert!(err.to_string().contains("SampleRate"));
    }

    for bad in [-48_000.0_f32, -0.0, 0.0] {
        let err = SampleRate::new(bad).unwrap_err();
        assert!(matches!(
            err,
            UnitError::NotPositive {
                unit: "SampleRate",
                ..
            }
        ));
        assert!(err.to_string().contains("SampleRate"));
    }

    assert_eq!(
        SampleRate::DVD_QUALITY.nyquist(),
        Hertz::new(24_000.0).unwrap()
    );
    assert!(
        SampleRate::new(f32::from_bits(1))
            .unwrap()
            .nyquist()
            .as_f32()
            .is_finite()
    );
    let period = SampleRate::new(1000.0).unwrap().period().unwrap();
    assert_eq!(period, Seconds::new(0.001).unwrap());
    // Subnormal positive rate whose reciprocal overflows f32 must refuse cleanly.
    let tiny = SampleRate::new(f32::from_bits(1)).unwrap();
    assert!(matches!(
        tiny.period(),
        Err(UnitError::NotFinite { unit: "Seconds", value }) if value.is_infinite()
    ));
    assert_eq!(
        SampleRate::CD_QUALITY.total_cmp(&SampleRate::DVD_QUALITY),
        Ordering::Less
    );
    assert_eq!(SampleRate::DVD_QUALITY.to_string(), "48000 Hz");
}

#[test]
fn device_sample_rate_domain_and_conversions() {
    let err = DeviceSampleRate::new(0).unwrap_err();
    assert_eq!(
        err,
        UnitError::ZeroInteger {
            unit: "DeviceSampleRate"
        }
    );
    assert!(err.to_string().contains("DeviceSampleRate"));
    assert!(err.to_string().contains('0'));
    assert!(DeviceSampleRate::try_from(0).is_err());

    for valid in [
        1_u32,
        8_000,
        44_100,
        48_000,
        96_000,
        192_000,
        384_000,
        u32::MAX,
    ] {
        let rate = DeviceSampleRate::new(valid).expect("positive u32 rate");
        assert_eq!(rate.as_u32(), valid);
        assert_eq!(u32::from(rate), valid);
        assert_eq!(DeviceSampleRate::try_from(valid), Ok(rate));
        assert_eq!(rate.as_f64(), f64::from(valid));
        assert!(rate.to_sample_rate().as_f32().is_finite());
        assert!(rate.to_sample_rate().as_f32() > 0.0);
    }

    assert_eq!(DeviceSampleRate::CD_QUALITY.as_u32(), 44_100);
    assert_eq!(DeviceSampleRate::DVD_QUALITY.as_u32(), 48_000);
    assert_eq!(DeviceSampleRate::STUDIO_QUALITY.as_u32(), 96_000);
    assert_eq!(DeviceSampleRate::MAX_SUPPORTED.as_u32(), 192_000);
    assert_eq!(
        DeviceSampleRate::MAX_SUPPORTED.to_sample_rate(),
        SampleRate::MAX_SUPPORTED
    );
    assert_eq!(DeviceSampleRate::DVD_QUALITY.to_string(), "48000 Hz");
}
