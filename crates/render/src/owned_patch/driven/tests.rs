use super::{ValueMap, automation};
use perty_project::test_fixtures::module_cases;

/// A lane from bottom to top is the travel of the dial, in what the engine counts in.
#[test]
fn a_lane_covers_the_dial() {
    let mut covered = 0;
    for (kind, saved) in module_cases::serialized_cases() {
        let node = module_cases::defaulted(&kind, &saved);
        let module = saved.as_object().unwrap().keys().next().unwrap();
        for (owner, key, ends) in [
            ("filter", "cutoff", (20.0, 20_000.0)),
            ("eq", "band_3_q", (0.1, 18.0)),
            ("eq", "band_5_gain", (-24.0, 24.0)),
            ("oscillator", "level", (0.0, 2.0)),
            ("sid_oscillator", "pw_reg", (0.0, 4_095.0)),
        ] {
            if owner != module {
                continue;
            }
            let Some((_, map)) = automation(&node, key) else {
                continue;
            };
            let (scale, _) = super::AutomationScale::for_parameter(&node, key).unwrap();
            for level in [0., 0.1, 0.5, 0.9, 1.] {
                let value = perty_project::sampling::UnitValue::try_from(level).unwrap();
                let native = scale.native(value);
                assert_eq!(native, map.map(level));
                let back = scale.normalized(f64::from(native)).unwrap();
                assert!((back.as_normalized().as_f32() - level).abs() < 0.00001);
            }
            assert!(scale.normalized(f64::NAN).is_none());
            assert!(scale.normalized(f64::from(ends.1) + 1.).is_none());
            covered += 1;
            assert_eq!((map.map(0.0), map.map(1.0)), ends, "{key}");
            assert_eq!(
                matches!(map, ValueMap::LogRange { .. }),
                matches!(key, "cutoff" | "band_3_q")
            );
        }
    }
    assert_eq!(covered, 5);
}
