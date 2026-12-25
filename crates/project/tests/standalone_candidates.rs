//! Body-schema controls only; these do not qualify body validation or import.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/standalone_fixture.rs"]
mod fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;
use fixture::{preset, source, template};
use perty_project::{
    format::{FormatError, FormatReadLimits, dispatch_envelope},
    graph::DspGraphRole,
    standalone::{
        PresetCandidate, PresetContent, SourceContextCandidate, SourceSeedProvenance,
        TemplateCandidate, TemplateOrigin,
    },
};
use serde_json::{Value, json};

#[test]
fn preset_variants_keep_the_exact_canonical_instrument_patch_and_graph_json() {
    let original = source();
    let instrument = preset();
    let text = serde_json::to_string(&instrument).unwrap();
    let round_trip: PresetCandidate = serde_json::from_str(&text).unwrap();
    assert_eq!(round_trip, instrument);
    let encoded: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        encoded["content"]["instrument"],
        serde_json::to_value(&original.data().instruments[0]).unwrap()
    );
    assert_eq!(
        encoded["content"]["instrument"]["patch"]["graph"],
        serde_json::to_value(&original.data().instruments[0].patch.graph).unwrap()
    );
    let mut bare = instrument;
    bare.content = PresetContent::Patch(Box::new(original.data().instruments[0].patch.clone()));
    bare.resources.tunings.clear();
    bare.source_context = None;
    let encoded = serde_json::to_string(&bare).unwrap();
    assert_eq!(
        serde_json::from_str::<PresetCandidate>(&encoded).unwrap(),
        bare
    );
    let encoded: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(
        encoded["content"]["patch"],
        serde_json::to_value(&original.data().instruments[0].patch).unwrap()
    );
}

#[test]
fn template_keeps_canonical_graph_layout_group_and_explicit_role_order() {
    let mut candidate = template();
    for origin in [
        TemplateOrigin::Unhosted {},
        TemplateOrigin::Captured {
            role: DspGraphRole::Patch,
            processing_order: None,
        },
        TemplateOrigin::Captured {
            role: DspGraphRole::Channel,
            processing_order: Some(candidate.graph.nodes.iter().map(|node| node.id).collect()),
        },
    ] {
        candidate.origin = origin;
        let text = serde_json::to_string(&candidate).unwrap();
        let decoded: TemplateCandidate = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded, candidate);
        let encoded: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            encoded["graph"],
            serde_json::to_value(&candidate.graph).unwrap()
        );
        assert_eq!(
            encoded["layout"],
            serde_json::to_value(&candidate.layout).unwrap()
        );
    }
}

#[test]
fn candidate_bodies_reject_unknown_missing_and_wrong_kind_fields() {
    let mut preset = serde_json::to_value(preset()).unwrap();
    for field in ["resources", "source_context", "content", "layouts"] {
        let mut missing = preset.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<PresetCandidate>(missing).is_err(),
            "{field}"
        );
    }
    preset["unexpected"] = json!(true);
    assert!(serde_json::from_value::<PresetCandidate>(preset).is_err());
    let template = serde_json::to_value(template()).unwrap();
    for field in [
        "resources",
        "source_context",
        "metadata",
        "origin",
        "graph",
        "layout",
    ] {
        let mut missing = template.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<TemplateCandidate>(missing).is_err(),
            "{field}"
        );
    }
    assert!(serde_json::from_value::<PresetCandidate>(template.clone()).is_err());
    for (parent, fields) in [
        ("/resources", &["allocation", "sampling", "tunings"][..]),
        (
            "/metadata",
            &[
                "name",
                "author_text",
                "description",
                "category",
                "tags",
                "color",
            ][..],
        ),
    ] {
        for field in fields {
            let mut missing = template.clone();
            missing
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(*field);
            assert!(
                serde_json::from_value::<TemplateCandidate>(missing).is_err(),
                "{parent}/{field}"
            );
        }
    }
    for (path, value) in [
        ("/metadata/category", json!("unknown")),
        ("/metadata/extra", json!(true)),
        ("/origin", json!({"unhosted":{"role":"patch"}})),
        ("/origin", json!({"captured":{"role":"patch"}})),
        (
            "/origin",
            json!({"captured":{"role":"unknown","processing_order":null}}),
        ),
        ("/graph/extra", json!(true)),
    ] {
        let mut invalid = template.clone();
        if let Some(slot) = invalid.pointer_mut(path) {
            *slot = value;
        } else {
            let (parent, key) = path.rsplit_once('/').unwrap();
            invalid
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(key.into(), value);
        }
        assert!(
            serde_json::from_value::<TemplateCandidate>(invalid).is_err(),
            "{path}"
        );
    }
}

#[test]
fn context_preserves_missing_versus_null_and_closed_seed_provenance() {
    let context = preset().source_context.unwrap();
    let encoded = serde_json::to_value(&context).unwrap();
    for field in ["inherited_tuning", "inherited_glide", "seed_provenance"] {
        let mut missing = encoded.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<SourceContextCandidate>(missing).is_err());
    }
    let mut nulls = encoded;
    nulls["inherited_tuning"] = Value::Null;
    nulls["inherited_glide"] = Value::Null;
    assert!(serde_json::from_value::<SourceContextCandidate>(nulls).is_ok());
    for seed in [
        json!({"kind":"unseeded","extra":true}),
        json!({"kind":"value"}),
        json!({"kind":"redacted","value":"12"}),
        json!({"kind":"unknown"}),
    ] {
        assert!(serde_json::from_value::<SourceSeedProvenance>(seed).is_err());
    }
    for seed in [
        SourceSeedProvenance::Unseeded,
        context.seed_provenance,
        SourceSeedProvenance::Redacted,
    ] {
        assert_eq!(
            serde_json::from_str::<SourceSeedProvenance>(&serde_json::to_string(&seed).unwrap())
                .unwrap(),
            seed
        );
    }
}

#[test]
fn candidate_dtos_do_not_enable_project_dispatch_for_standalone_envelopes() {
    for kind in ["pertylizer-preset", "pertylizer-template"] {
        let text = json!({"format":kind,"version":1,"body":{},"assets":[]}).to_string();
        assert!(matches!(
            dispatch_envelope(&text, FormatReadLimits::DEFAULT),
            Err(FormatError::Unsupported { .. })
        ));
    }
}

#[test]
fn every_package_object_rejects_unknown_fields() {
    let mut preset = serde_json::to_value(preset()).unwrap();
    for path in ["", "/resources", "/source_context"] {
        let mut invalid = preset.clone();
        invalid
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        assert!(
            serde_json::from_value::<PresetCandidate>(invalid).is_err(),
            "{path}"
        );
    }
    preset["source_context"] = Value::Null;
    assert!(serde_json::from_value::<PresetCandidate>(preset).is_ok());
    let template = serde_json::to_value(template()).unwrap();
    for path in ["", "/resources", "/metadata"] {
        let mut invalid = template.clone();
        invalid
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        assert!(
            serde_json::from_value::<TemplateCandidate>(invalid).is_err(),
            "{path}"
        );
    }
}

#[test]
fn nullable_metadata_requires_the_field_even_when_null_is_valid() {
    let original = serde_json::to_value(template()).unwrap();
    for path in [
        "/source_context",
        "/metadata/author_text",
        "/metadata/description",
        "/metadata/category",
        "/metadata/color",
    ] {
        let mut explicit = original.clone();
        *explicit.pointer_mut(path).unwrap() = Value::Null;
        assert!(
            serde_json::from_value::<TemplateCandidate>(explicit.clone()).is_ok(),
            "{path}"
        );
        let (parent, field) = path.rsplit_once('/').unwrap();
        explicit
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(
            serde_json::from_value::<TemplateCandidate>(explicit).is_err(),
            "{path}"
        );
    }
}
