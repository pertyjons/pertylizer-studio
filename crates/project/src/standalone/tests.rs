use super::*;
use serde_json::{Value, json};

#[test]
fn strict_decoder_accepts_canonical_bodies_with_ordered_chain_origins() {
    let mut candidate = fixture::template();
    for role in [
        DspGraphRole::Channel,
        DspGraphRole::Master,
        DspGraphRole::Return,
    ] {
        candidate.origin = TemplateOrigin::Captured {
            role,
            processing_order: Some(candidate.graph.nodes.iter().map(|node| node.id).collect()),
        };
        let text = serde_json::to_string(&candidate).unwrap();
        let decoded: TemplateCandidate = crate::schema::json::from_str(&text).unwrap();
        assert_eq!(decoded, candidate);
    }
    let candidate = fixture::preset();
    let text = serde_json::to_string(&candidate).unwrap();
    assert_eq!(
        crate::schema::json::from_str::<PresetCandidate>(&text).unwrap(),
        candidate
    );
}

#[test]
fn strict_decoder_refuses_positional_bodies_contexts_graphs_and_metadata() {
    fn positional(object: &Value, fields: &[&str]) -> Value {
        Value::Array(fields.iter().map(|field| object[*field].clone()).collect())
    }
    let original = serde_json::to_value(fixture::template()).unwrap();
    for (path, fields) in [
        (
            "",
            &[
                "resources",
                "source_context",
                "metadata",
                "origin",
                "graph",
                "layout",
            ][..],
        ),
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
        ("/graph", &["id", "nodes", "edges", "output"][..]),
        (
            "/layout",
            &["version", "id", "scope", "nodes", "groups", "viewport"][..],
        ),
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(path).unwrap() = positional(original.pointer(path).unwrap(), fields);
        let text = invalid.to_string();
        assert!(
            serde_json::from_str::<TemplateCandidate>(&text).is_ok(),
            "ordinary decoder baseline: {path}"
        );
        assert!(
            crate::schema::json::from_str::<TemplateCandidate>(&text).is_err(),
            "{path}"
        );
    }
    let context = serde_json::to_value(fixture::preset().source_context.unwrap()).unwrap();
    let text = positional(
        &context,
        &["inherited_tuning", "inherited_glide", "seed_provenance"],
    )
    .to_string();
    assert!(serde_json::from_str::<SourceContextCandidate>(&text).is_ok());
    assert!(crate::schema::json::from_str::<SourceContextCandidate>(&text).is_err());
}

#[test]
fn strict_decoder_refuses_unknown_and_multikey_content_and_origin() {
    let preset = serde_json::to_value(fixture::preset()).unwrap();
    let instrument = preset["content"]["instrument"].clone();
    for content in [
        json!({"unknown":{}}),
        json!({"instrument":instrument,"patch":{}}),
    ] {
        let mut invalid = preset.clone();
        invalid["content"] = content;
        assert!(crate::schema::json::from_str::<PresetCandidate>(&invalid.to_string()).is_err());
    }
    let template = serde_json::to_value(fixture::template()).unwrap();
    for origin in [
        json!({"unknown":{}}),
        json!({"unhosted":{},"captured":{"role":"channel","processing_order":[]}}),
        json!({"unhosted":{"role":"patch"}}),
        json!({"captured":{"role":"channel"}}),
        json!({"captured":{"role":"channel","processing_order":[],"extra":true}}),
    ] {
        let mut invalid = template.clone();
        invalid["origin"] = origin;
        assert!(crate::schema::json::from_str::<TemplateCandidate>(&invalid.to_string()).is_err());
    }
}
