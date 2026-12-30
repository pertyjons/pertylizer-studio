//! Public canonical JSON admission without Project's engine/frontend development oracles.
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        revision::{OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
    },
    document::ProjectDocument,
    identity::{GroupId, PersistentId},
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonError, CanonicalJsonLimits},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn limits() -> CanonicalJsonLimits {
    CanonicalJsonLimits {
        bytes: CanonicalJsonBytes::new(2_000_000),
        depth: CanonicalJsonDepth::MAX,
    }
}
fn fixture() -> (ProjectDocument, CanonicalAssets) {
    let (document, assets) = super::instrument_ownership::fixture();
    let mut candidate = document.candidate();
    candidate.metadata.author = Some(
        serde_json::from_value(
            json!({"name":"Ω\0","email":"","website":"inert / path","license":""}),
        )
        .unwrap(),
    );
    candidate.metadata.description =
        "inert braces { [ ] } and duplicate-looking \"kind\":1,\"kind\":2".into();
    candidate.instruments[0].patch.metadata.description = Some(String::new());
    candidate.instruments[0].patch.metadata.notes = Some("uncompiled script {)\0".into());
    candidate.instruments[0].patch.metadata.author = candidate.metadata.author.clone();
    candidate.instruments[0].patch.metadata.tags =
        vec!["z".into(), "".into(), "z".into(), "a".into()];
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let node = candidate.instruments[0].patch.graph.nodes[0].id;
    let layout = candidate
        .editor
        .layouts
        .iter_mut()
        .find(|layout| layout.nodes.iter().any(|entry| entry.node == node))
        .unwrap();
    layout.groups.push(serde_json::from_value(json!({"id":mint::<GroupId>(&mut batch),"name":"Plain group","color":[1,2,3,128],"position":{"x":-17.0,"y":23.0},"collapsed":true,"members":[node],"inputs":[],"outputs":[{"label":"Output","node":node,"port":"out"}]})).unwrap());
    layout.viewport =
        Some(serde_json::from_value(json!({"origin":{"x":-30.0,"y":40.0},"zoom":0.75})).unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate.validate(&assets).unwrap(), assets)
}
fn paths(value: &Value, path: &str, result: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            result.push(path.into());
            for (key, value) in fields {
                paths(
                    value,
                    &format!("{}/{}", path, key.replace('~', "~0").replace('/', "~1")),
                    result,
                );
            }
        }
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                paths(value, &format!("{path}/{index}"), result);
            }
        }
        _ => {}
    }
}
fn depth(value: &Value) -> usize {
    match value {
        Value::Object(fields) => 1 + fields.values().map(depth).max().unwrap_or(0),
        Value::Array(values) => 1 + values.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}
fn token(value: &Value, path: &str, raw: &str) -> String {
    let mut value = value.clone();
    *value.pointer_mut(path).unwrap() = json!("__canonical_raw_number_probe__");
    let text = value.to_string();
    assert!(text.contains("\"__canonical_raw_number_probe__\""));
    text.replacen("\"__canonical_raw_number_probe__\"", raw, 1)
}
#[test]
fn all_native_kinds_hidden_scripts_and_named_authoring_reload_through_public_json() {
    let (document, assets) = fixture();
    let data = document.data();
    let mut kinds = BTreeSet::new();
    for node in data
        .master
        .effects
        .nodes
        .iter()
        .chain(data.instruments.iter().flat_map(|instance| {
            instance
                .patch
                .graph
                .nodes
                .iter()
                .chain(&instance.channel.inserts.nodes)
        }))
    {
        let value = serde_json::to_value(&node.definition).unwrap();
        kinds.insert(value.as_object().unwrap().keys().next().unwrap().clone());
    }
    assert_eq!(kinds.len(), 74);
    let text = serde_json::to_string(&document).unwrap();
    let restored = ProjectDocument::decode_json(&text, &assets, limits()).unwrap();
    assert_eq!(restored, document);
    assert_eq!(serde_json::to_string(&restored).unwrap(), text);
    drop(assets);
    assert_eq!(serde_json::to_string(&restored).unwrap(), text);
}
#[test]
fn every_populated_object_refuses_positional_sequences_including_named_payloads() {
    let (document, assets) = fixture();
    let complete = serde_json::to_value(&document).unwrap();
    let mut all = Vec::new();
    paths(&complete, "", &mut all);
    assert!(all.len() > 100);
    println!("canonical_json_object_cases={}", all.len());
    for path in &all {
        let mut value = complete.clone();
        let object = value.pointer(path).unwrap().as_object().unwrap();
        let array = Value::Array(object.values().cloned().collect());
        *value.pointer_mut(path).unwrap() = array;
        assert!(
            ProjectDocument::decode_json(&value.to_string(), &assets, limits()).is_err(),
            "positional object {path}"
        );
    }
    for (path, raw) in [
        (
            "/instruments/0/performance/tuning",
            r#"["project_default"]"#,
        ),
        ("/tunings/0/scale/period", r#"["ratio",2,1]"#),
        ("/sampling/samples/0/source/origin", r#"["generated"]"#),
    ] {
        if complete.pointer(path).is_some() {
            assert!(
                ProjectDocument::decode_json(&token(&complete, path, raw), &assets, limits())
                    .is_err(),
                "tagged sequence {path}"
            );
        }
    }
}
#[test]
fn every_source_object_rejects_duplicate_and_escaped_equivalent_keys_before_typed_decode() {
    let (document, assets) = fixture();
    let complete = serde_json::to_value(&document).unwrap();
    let mut all = Vec::new();
    paths(&complete, "", &mut all);
    assert!(all.len() > 100);
    println!("canonical_json_object_cases={}", all.len());
    for path in &all {
        let mut value = complete.clone();
        let object = value.pointer_mut(path).unwrap().as_object_mut().unwrap();
        assert!(!object.contains_key("__canonical_duplicate_probe__"));
        let (key, body) = object
            .iter()
            .next()
            .map(|(key, value)| (key.clone(), value.clone()))
            .unwrap_or_else(|| ("__empty_object_probe__".into(), json!(0)));
        object.insert(key.clone(), body.clone());
        object.insert("__canonical_duplicate_probe__".into(), body);
        let text = value.to_string().replacen(
            "\"__canonical_duplicate_probe__\":",
            &format!("{}:", serde_json::to_string(&key).unwrap()),
            1,
        );
        assert!(
            matches!(ProjectDocument::decode_json(&text,&assets,limits()),Err(CanonicalJsonError::DuplicateKey {path:found,key:found_key}) if found==*path&&found_key==key),
            "duplicate {path}/{key}"
        );
    }
    let mut value = complete.clone();
    value["__canonical_duplicate_probe__"] = complete["metadata"].clone();
    let escaped = value.to_string().replacen(
        "\"__canonical_duplicate_probe__\":",
        r#""\u006detadata":"#,
        1,
    );
    assert!(
        matches!(ProjectDocument::decode_json(&escaped,&assets,limits()),Err(CanonicalJsonError::DuplicateKey {key,..}) if key=="metadata")
    );
}
#[test]
fn raw_scalar_lexemes_seed_ids_and_inert_text_keep_existing_meaning() {
    let (document, assets) = fixture();
    let complete = serde_json::to_value(&document).unwrap();
    assert_eq!(complete["default_glide"], json!(0.0));
    for zero in [
        "0e9999999999999999999999999999",
        "0e-9999999999999999999999999999",
    ] {
        let text = token(&complete, "/default_glide", zero);
        let restored = ProjectDocument::decode_json(&text, &assets, limits()).unwrap();
        assert_eq!(restored, document);
    }
    for (path, raw) in [
        ("/default_glide", "-1e-9999"),
        ("/default_glide", "1e99999"),
        (
            "/instruments/0/channel/mix/volume",
            "1.000000000000000000000001",
        ),
        ("/allocation/high_water", "0"),
        ("/allocation/high_water", r#""00""#),
        ("/seed", "18446744073709551615"),
        ("/seed", r#""18446744073709551616""#),
        ("/metadata/name", "0"),
    ] {
        assert!(
            ProjectDocument::decode_json(&token(&complete, path, raw), &assets, limits()).is_err(),
            "{path}={raw}"
        );
    }
    let negative_zero = token(
        &complete,
        "/instruments/0/performance/transpose",
        "-0e999999999999999999999",
    );
    let restored = ProjectDocument::decode_json(&negative_zero, &assets, limits()).unwrap();
    assert_eq!(
        restored.data().instruments[0]
            .performance
            .transpose
            .as_semitones()
            .as_f32()
            .to_bits(),
        (-0.0_f32).to_bits()
    );
    let high_water = token(
        &complete,
        "/allocation/high_water",
        r#""18446744073709551615""#,
    );
    let restored = ProjectDocument::decode_json(&high_water, &assets, limits()).unwrap();
    assert_eq!(restored.data().allocation.high_water().as_u64(), u64::MAX);
    // Master gain is a headroom value, not a normalized channel fader.
    let headroom = token(&complete, "/master/volume", "1.000000000000000000000001");
    assert!(ProjectDocument::decode_json(&headroom, &assets, limits()).is_ok());
    let text = token(&complete, "/seed", r#""18446744073709551615""#);
    let restored = ProjectDocument::decode_json(&text, &assets, limits()).unwrap();
    assert_eq!(
        serde_json::to_value(restored.data().seed).unwrap(),
        json!("18446744073709551615")
    );
}
#[test]
fn exact_byte_and_container_depth_limits_refuse_before_unqualified_admission() {
    let (document, assets) = fixture();
    let complete = serde_json::to_value(&document).unwrap();
    let text = complete.to_string();
    let actual = depth(&complete);
    assert!(actual > 8 && actual <= 64);
    println!("canonical_json_fixture_depth={actual} bytes={}", text.len());
    let exact = CanonicalJsonLimits {
        bytes: CanonicalJsonBytes::new(text.len()),
        depth: actual.try_into().unwrap(),
    };
    assert_eq!(
        ProjectDocument::decode_json(&text, &assets, exact).unwrap(),
        document
    );
    assert!(
        matches!(ProjectDocument::decode_json(&text,&assets,CanonicalJsonLimits {bytes:CanonicalJsonBytes::new(text.len()-1),..exact}),Err(CanonicalJsonError::Bytes {required,limit}) if required.get()==text.len()&&limit.get()==text.len()-1)
    );
    assert!(matches!(
        ProjectDocument::decode_json(
            &text,
            &assets,
            CanonicalJsonLimits {
                depth: (actual - 1).try_into().unwrap(),
                ..exact
            }
        ),
        Err(CanonicalJsonError::Depth { .. })
    ));
    assert!(
        matches!(ProjectDocument::decode_json(&text,&assets,CanonicalJsonLimits {depth:0_usize.try_into().unwrap(),..exact}),Err(CanonicalJsonError::Depth {path,..}) if path.is_empty())
    );
    assert!(CanonicalJsonDepth::try_from(129_usize).is_err());
    assert!(matches!(
        ProjectDocument::decode_json(
            "not JSON",
            &assets,
            CanonicalJsonLimits {
                bytes: CanonicalJsonBytes::new(0),
                ..limits()
            }
        ),
        Err(CanonicalJsonError::Bytes { .. })
    ));
}
#[test]
fn whole_root_assets_and_references_validate_before_explicit_live_publication() {
    let (document, assets) = fixture();
    let text = serde_json::to_string(&document).unwrap();
    assert!(matches!(
        ProjectDocument::decode_json(&text, &CanonicalAssets::default(), limits()),
        Err(CanonicalJsonError::Document(_))
    ));
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
    let mut owner = registry
        .open_with(document.candidate(), assets.clone(), |bytes| {
            bytes.fill(31);
            Ok(())
        })
        .unwrap();
    let captured = owner.snapshot();
    let before = serde_json::to_vec(captured.document()).unwrap();
    let mut bad = serde_json::to_value(&document).unwrap();
    bad["default_tuning"] = json!(document.data().master.id);
    assert!(matches!(
        ProjectDocument::decode_json(&bad.to_string(), &assets, limits()),
        Err(CanonicalJsonError::Document(_))
    ));
    for key in ["name", "description", "song_author", "author"] {
        let mut missing = serde_json::to_value(&document).unwrap();
        missing["metadata"].as_object_mut().unwrap().remove(key);
        assert!(ProjectDocument::decode_json(&missing.to_string(), &assets, limits()).is_err());
    }
    let mut unknown = serde_json::to_value(&document).unwrap();
    unknown["metadata"]["unknown"] = json!(1);
    assert!(ProjectDocument::decode_json(&unknown.to_string(), &assets, limits()).is_err());
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        before
    );
    assert_eq!(owner.snapshot().revision(), captured.revision());
    let mut value = serde_json::to_value(&document).unwrap();
    value["metadata"]["name"] = json!("Decoded candidate; not auto-published");
    let decoded = ProjectDocument::decode_json(&value.to_string(), &assets, limits()).unwrap();
    assert_eq!(
        serde_json::to_vec(owner.snapshot().document()).unwrap(),
        before
    );
    let prepared = owner
        .prepare(captured.revision().expected(), decoded.candidate(), assets)
        .unwrap();
    let published = owner.commit(prepared).unwrap();
    assert_eq!(published.effect(), SnapshotEffect::Published);
    assert_eq!(*published.snapshot().document(), decoded);
    assert_eq!(
        published.snapshot().document().data().allocation,
        captured.document().data().allocation
    );
}
#[test]
fn generic_dto_traits_remain_separate_and_raw_note_reparse_is_guarded() {
    let position: perty_project::editor::CanvasPosition =
        serde_json::from_str("[1.0,2.0]").unwrap();
    assert_eq!(
        serde_json::to_string(&position).unwrap(),
        r#"{"x":1.0,"y":2.0}"#
    );
    let selection: perty_project::tuning::TuningSelection =
        serde_json::from_str(r#"["project_default"]"#).unwrap();
    assert_eq!(
        serde_json::to_string(&selection).unwrap(),
        r#"{"kind":"project_default"}"#
    );
    let text = r#"{"id":"7","description":"","config":{"scale_quantize":[0,4095]}}"#;
    let error = serde_json::from_str::<perty_project::note_grid::NoteGridNode>(text).unwrap_err();
    assert!(error.to_string().contains("note node 7"));
    let (document, assets) = fixture();
    let complete = serde_json::to_value(&document).unwrap();
    let path = "/note_graphs/0/nodes/0/config";
    assert!(complete.pointer(path).is_some());
    assert!(
        ProjectDocument::decode_json(
            &token(&complete, path, r#"{"scale_quantize":[0,4095]}"#),
            &assets,
            limits()
        )
        .is_err()
    );
}
