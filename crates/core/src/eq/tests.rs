use super::*;
use crate::effects::EqShape;
use std::f64::consts::TAU;

#[test]
fn disabled_band_is_identity() {
    let stages = band_sections(
        EqBandSpec {
            enabled: false,
            shape: EqShape::Bell,
            frequency_hz: 1000.0,
            gain_db: 12.0,
            q: 2.0,
        },
        48_000.0,
    );
    assert_eq!(stages, [SvfSection::IDENTITY; 2]);
}

#[test]
fn flat_bell_and_shelves_have_unity_response() {
    for shape in [EqShape::LowShelf, EqShape::Bell, EqShape::HighShelf] {
        let spec = EqBandSpec {
            enabled: true,
            shape,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: FRAC_1_SQRT_2,
        };
        for freq in [20.0, 200.0, 1000.0, 5000.0, 18_000.0] {
            let db = band_response_db(spec, freq, 48_000.0);
            assert!(db.abs() < 1e-9, "{shape:?} at {freq} Hz was {db} dB");
        }
    }
}

#[test]
fn bell_hits_exact_gain_at_center() {
    let spec = EqBandSpec {
        enabled: true,
        shape: EqShape::Bell,
        frequency_hz: 1000.0,
        gain_db: 6.0,
        q: 1.5,
    };
    let at_center = band_response_db(spec, 1000.0, 48_000.0);
    assert!((at_center - 6.0).abs() < 1e-6, "center gain {at_center} dB");
    let far = band_response_db(spec, 20.0, 48_000.0);
    assert!(far.abs() < 0.05, "far gain {far} dB");
}

#[test]
fn notch_deeply_attenuates_center() {
    let spec = EqBandSpec {
        enabled: true,
        shape: EqShape::Notch,
        frequency_hz: 2000.0,
        gain_db: 0.0,
        q: 4.0,
    };
    let at_center = band_response_db(spec, 2000.0, 48_000.0);
    assert!(at_center < -100.0, "notch center {at_center} dB");
    let far = band_response_db(spec, 100.0, 48_000.0);
    assert!(far.abs() < 0.05, "notch far {far} dB");
}

#[test]
fn shelves_reach_target_gain_at_extremes() {
    let low = EqBandSpec {
        enabled: true,
        shape: EqShape::LowShelf,
        frequency_hz: 200.0,
        gain_db: -6.0,
        q: FRAC_1_SQRT_2,
    };
    assert!((band_response_db(low, 20.0, 48_000.0) - (-6.0)).abs() < 0.05);
    assert!(band_response_db(low, 10_000.0, 48_000.0).abs() < 0.02);

    let high = EqBandSpec {
        enabled: true,
        shape: EqShape::HighShelf,
        frequency_hz: 4000.0,
        gain_db: 6.0,
        q: FRAC_1_SQRT_2,
    };
    assert!(band_response_db(high, 50.0, 48_000.0).abs() < 0.02);
    assert!((band_response_db(high, 20_000.0, 48_000.0) - 6.0).abs() < 0.2);
}

#[test]
fn butterworth_cuts_have_expected_cutoff_and_slopes() {
    let lc12 = EqBandSpec {
        enabled: true,
        shape: EqShape::LowCut12,
        frequency_hz: 1000.0,
        gain_db: 0.0,
        q: FRAC_1_SQRT_2,
    };
    assert!((band_response_db(lc12, 1000.0, 48_000.0) - (-3.0103)).abs() < 0.05);
    let slope_12 =
        band_response_db(lc12, 125.0, 48_000.0) - band_response_db(lc12, 250.0, 48_000.0);
    assert!(
        (slope_12 - (-12.0)).abs() < 0.3,
        "12 dB/oct slope was {slope_12}"
    );

    let lc24 = EqBandSpec {
        shape: EqShape::LowCut24,
        ..lc12
    };
    assert!((band_response_db(lc24, 1000.0, 48_000.0) - (-3.0103)).abs() < 0.05);
    let slope_24 =
        band_response_db(lc24, 125.0, 48_000.0) - band_response_db(lc24, 250.0, 48_000.0);
    assert!(
        (slope_24 - (-24.0)).abs() < 0.5,
        "24 dB/oct slope was {slope_24}"
    );

    let hc24 = EqBandSpec {
        enabled: true,
        shape: EqShape::HighCut24,
        frequency_hz: 1000.0,
        gain_db: 0.0,
        q: FRAC_1_SQRT_2,
    };
    assert!((band_response_db(hc24, 1000.0, 48_000.0) - (-3.0103)).abs() < 0.05);
    assert!(band_response_db(hc24, 4000.0, 48_000.0) < -45.0);
}

#[test]
fn analytical_response_matches_time_domain_sine_measurement() {
    let rate = 48_000.0;
    for (shape, fc, gain_db, q, probe_hz) in [
        (EqShape::LowShelf, 250.0, 6.0, FRAC_1_SQRT_2, 120.0),
        (EqShape::Bell, 1200.0, -9.0, 2.0, 1200.0),
        (EqShape::HighShelf, 3500.0, 4.5, FRAC_1_SQRT_2, 7000.0),
        (EqShape::LowCut24, 500.0, 0.0, FRAC_1_SQRT_2, 250.0),
        (EqShape::HighCut12, 2000.0, 0.0, 1.2, 4000.0),
        (EqShape::Notch, 1000.0, 0.0, 3.0, 1500.0),
    ] {
        let spec = EqBandSpec {
            enabled: true,
            shape,
            frequency_hz: fc,
            gain_db,
            q,
        };
        let stages = band_sections(spec, rate);
        let mut st = [[0.0_f64; 2]; 2];
        let mut in_sq = 0.0_f64;
        let mut out_sq = 0.0_f64;
        for n in 0..9600 {
            let x = (TAU * probe_hz * n as f64 / rate).sin();
            let mut y = x;
            for (s, z) in stages.iter().zip(st.iter_mut()) {
                if s.is_identity() {
                    continue;
                }
                let v3 = y - z[1];
                let v1 = s.a1 * z[0] + s.a2 * v3;
                let v2 = z[1] + s.a2 * z[0] + s.a3 * v3;
                z[0] = 2.0 * v1 - z[0];
                z[1] = 2.0 * v2 - z[1];
                y = s.m0 * y + s.m1 * v1 + s.m2 * v2;
            }
            if n >= 4800 {
                in_sq += x * x;
                out_sq += y * y;
            }
        }
        let measured_db = 10.0 * (out_sq / in_sq).log10();
        let predicted_db = band_response_db(spec, probe_hz, rate);
        assert!(
            (measured_db - predicted_db).abs() < 1e-3,
            "{shape:?}: measured {measured_db:.6} dB vs predicted {predicted_db:.6} dB"
        );
    }
}

#[test]
fn stable_coefficients_at_20hz_and_192khz() {
    for shape in [
        EqShape::LowCut12,
        EqShape::LowCut24,
        EqShape::LowShelf,
        EqShape::Bell,
        EqShape::Notch,
        EqShape::HighShelf,
        EqShape::HighCut12,
        EqShape::HighCut24,
    ] {
        let stages = band_sections(
            EqBandSpec {
                enabled: true,
                shape,
                frequency_hz: 20.0,
                gain_db: 12.0,
                q: 8.0,
            },
            192_000.0,
        );
        for stage in stages {
            assert!(stage.is_finite());
            if !stage.is_identity() {
                assert!(stage.g > 0.0 && stage.k > 0.0 && stage.a1 > 0.0 && stage.a1 < 1.0);
            }
        }
    }
}

#[test]
fn combined_response_adds_output_trim() {
    let bands = [
        EqBandSpec {
            enabled: true,
            shape: EqShape::Bell,
            frequency_hz: 1000.0,
            gain_db: 4.0,
            q: 1.0,
        },
        EqBandSpec {
            enabled: false,
            shape: EqShape::Bell,
            frequency_hz: 1000.0,
            gain_db: 12.0,
            q: 1.0,
        },
    ];
    let total = response_db(&bands, -2.5, 1000.0, 48_000.0);
    assert!((total - 1.5).abs() < 1e-6, "combined response {total} dB");
}
