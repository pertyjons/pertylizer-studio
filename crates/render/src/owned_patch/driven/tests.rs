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
            ("eq", "mid_q", (0.1, 10.0)),
            ("eq", "high_gain", (-12.0, 12.0)),
            ("oscillator", "level", (0.0, 2.0)),
            ("sid_oscillator", "pw_reg", (0.0, 4_095.0)),
        ] {
            if owner != module {
                continue;
            }
            let Some((_, map)) = automation(&node, key) else {
                continue;
            };
            covered += 1;
            assert_eq!((map.map(0.0), map.map(1.0)), ends, "{key}");
            assert_eq!(matches!(map, ValueMap::LogRange { .. }), key == "cutoff");
        }
    }
    assert_eq!(covered, 5);
}
