use super::*;
use crate::authoring::parameter_domains::REGISTER;
use serde_json::json;
use std::collections::BTreeSet;

#[test]
fn creation_presets_hold_the_authored_values() {
    assert_eq!(
        serde_json::to_value(lfo::creation_preset().unwrap()).unwrap(),
        json!({"waveform":"Sine","rate":1.0,"depth":1.0,"phase":0.0,"tempo_sync":false,"sync_division":1.0,"retrigger":false,"seed":42})
    );
    let expected = json!({"mode":"Lowpass","model":"Standard","cutoff":2400.0,"resonance":0.24,"key_tracking":0.0,"drive":1.0,"envelope_amount":0.0,"cutoff_mod":0.0,"morph":0.0});
    assert_eq!(
        filter::creation_preset().unwrap(),
        serde_json::from_value(expected).unwrap()
    );
}

#[test]
fn every_registered_type_and_field_has_one_text() {
    let mut variants: BTreeSet<_> = REGISTER.iter().map(|field| field.variant).collect();
    variants.insert("script");
    let described: Vec<_> = modules().map(|module| module.variant).collect();
    assert_eq!(described.len(), variants.len());
    assert_eq!(described.into_iter().collect::<BTreeSet<_>>(), variants);
    let mut used = BTreeSet::new();
    for field in REGISTER {
        let module = module(field.variant).unwrap();
        let matching = module
            .groups
            .iter()
            .flat_map(|group| group.fields)
            .filter(|text| matches_address(text.key, field.path.trim_start_matches('/')))
            .count();
        assert_eq!(matching, 1, "{}{}", field.variant, field.path);
        let placed = module.field(field.path).unwrap();
        used.insert((field.variant, placed.text.key));
    }
    // No text survives the field it described.
    for module in modules() {
        for text in module.groups.iter().flat_map(|group| group.fields) {
            assert!(
                used.contains(&(module.variant, text.key)),
                "{} {}",
                module.variant,
                text.key
            );
        }
    }
}

#[test]
fn texts_are_complete_sentences_and_captions_are_distinct() {
    for module in modules().chain(note_grid::MODULES) {
        let at = module.variant;
        assert!(module.description.ends_with('.'), "{at}");
        assert!(!module.tags.is_empty(), "{at}");
        for (index, group) in module.groups.iter().enumerate() {
            // Only the opening group may go without a title.
            assert!(index == 0 || !group.title.is_empty(), "{at}");
            assert!(!group.fields.is_empty(), "{at} {}", group.title);
            let mut captions = BTreeSet::new();
            for text in group.fields {
                let at = format!("{at} {}", text.key);
                assert!(text.description.ends_with('.'), "{at}");
                assert!(captions.insert(text.caption), "{at}: {}", text.caption);
                for words in [text.label, text.caption] {
                    assert!(words.starts_with(|c: char| c.is_uppercase()), "{at}");
                    assert!(!words.contains('_'), "{at}");
                }
            }
        }
        assert!(
            module
                .groups
                .first()
                .is_none_or(|group| group.tier == Tier::Primary),
            "{at} opens with an advanced group"
        );
        let labels: Vec<_> = module
            .groups
            .iter()
            .flat_map(|g| g.fields)
            .map(|f| f.label)
            .collect();
        assert_eq!(
            labels.len(),
            labels.iter().collect::<BTreeSet<_>>().len(),
            "{at} labels"
        );
    }
}
