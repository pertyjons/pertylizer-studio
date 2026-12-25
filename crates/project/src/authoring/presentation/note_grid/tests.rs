use super::*;
use std::collections::BTreeSet;

#[test]
fn every_editable_property_has_one_description_in_its_own_namespace() {
    let mut variants = BTreeSet::new();
    let configs = creation_presets().unwrap();
    assert_eq!(configs.len(), MODULES.len());
    for config in configs {
        let item = module(&config).unwrap();
        assert!(variants.insert(item.variant));
        let encoded = serde_json::to_value(&config).unwrap();
        let object = encoded[item.variant].as_object().unwrap();
        let mut keys = BTreeSet::new();
        for text in item.groups.iter().flat_map(|group| group.fields) {
            assert!(keys.insert(text.key), "{} {}", item.variant, text.key);
            assert!(
                object.contains_key(text.key),
                "{} {}",
                item.variant,
                text.key
            );
        }
        for key in object.keys() {
            if item.variant == "delay" && key == "version" {
                assert!(item.field(key).is_none());
            } else {
                assert!(item.field(key).is_some(), "{} {key}", item.variant);
            }
        }
        let ports: &[&str] = match config {
            NoteGridConfig::ProbabilityGate { .. } => &["threshold"],
            NoteGridConfig::Script { .. } => &["in1", "in2", "in3", "in4"],
            _ => &[],
        };
        assert_eq!(config.control_inputs(), ports);
    }
}
