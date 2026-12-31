use super::{ValueMap, automation};
use perty_project::test_fixtures::module_cases;

/// A lane from bottom to top is the travel of the dial, in what the engine counts in.
#[test]
fn a_lane_covers_the_dial() {
    let mut covered = 0;
    for (kind, saved) in module_cases::serialized_cases() {
        let node = module_cases::defaulted(&kind, &saved);
        for (key, ends) in [
            ("cutoff", (200.0, 5_000.0)),
            ("mid_q", (0.1, 10.0)),
            ("high_gain", (-12.0, 12.0)),
            ("vowel", (0.0, 1.0)),
        ] {
            let Some((_, map)) = automation(&node, key) else {
                continue;
            };
            covered += 1;
            assert_eq!((map.map(0.0), map.map(1.0)), ends, "{key}");
            assert_eq!(matches!(map, ValueMap::LogRange { .. }), key == "cutoff");
        }
    }
    assert_eq!(covered, 4);
}
