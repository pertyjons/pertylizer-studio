//! External V1 field map checked against actual V2 serialized configurations.
//! This proves addresses, not value conversion, default reconstruction or audio.
#[path = "support/module_cases.rs"]
mod module_cases;
use module_cases::{defaulted, serialized_cases, tagged_cases};

use std::collections::{BTreeMap, BTreeSet};

use perty_project::{authoring::parameter_domains::ParameterDomain, graph::NodeDefinition};
use serde_json::{Value, json};

fn mapping() -> Value {
    serde_json::from_str(include_str!(
        "../../../fixtures/data/module-parameter-fields.json"
    ))
    .unwrap()
}
fn leaves(value: &Value, path: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) if !fields.is_empty() => {
            for (key, value) in fields {
                leaves(value, &format!("{path}/{key}"), out);
            }
        }
        Value::Array(values) if !values.is_empty() => {
            for (index, value) in values.iter().enumerate() {
                leaves(value, &format!("{path}/{index}"), out);
            }
        }
        _ => {
            out.insert(path.to_owned());
        }
    }
}
fn check_fields(map: &Value, cases: &BTreeMap<String, Value>) -> Result<(), String> {
    let mut visited = BTreeSet::new();
    for (kind, entry) in map["modules"].as_object().ok_or("missing module map")? {
        if entry["disposition"] != "retained" && entry["disposition"] != "observation" {
            continue;
        }
        let saved = cases
            .get(kind)
            .ok_or_else(|| format!("missing real serialized case: {kind}"))?;
        let variant = entry["v2_variant"].as_str().ok_or("missing V2 variant")?;
        let fields = saved
            .get(variant)
            .ok_or_else(|| format!("{kind}: wrong canonical variant {variant}"))?;
        visited.insert(kind.clone());
        let mut covered = BTreeSet::new();
        let params = entry["parameters"]
            .as_object()
            .ok_or("missing parameters")?;
        let pointers = params
            .values()
            .flat_map(|p| p["targets"].as_array().unwrap())
            .chain(
                entry["generated_fields"]
                    .as_array()
                    .ok_or("missing generated fields")?,
            )
            .chain(
                entry["outside_static_keys"]
                    .as_array()
                    .ok_or("missing outside-static-key fields")?,
            );
        for pointer in pointers {
            let pointer = pointer.as_str().ok_or("non-string pointer")?;
            let value = fields
                .pointer(pointer)
                .ok_or_else(|| format!("{kind}: missing serialized target {pointer}"))?;
            leaves(value, pointer, &mut covered);
        }
        let mut actual = BTreeSet::new();
        leaves(fields, "", &mut actual);
        if actual != covered {
            return Err(format!(
                "{kind}: uncovered serialized fields: {:?}",
                actual.difference(&covered).collect::<Vec<_>>()
            ));
        }
    }
    if visited != cases.keys().cloned().collect() {
        return Err("retained map and actual serialized cases differ".into());
    }
    for (kind, gap) in map["known_source_gaps"]
        .as_object()
        .ok_or("missing schema gaps")?
    {
        let variant = map["modules"][kind]["v2_variant"]
            .as_str()
            .ok_or("missing gap variant")?;
        let fields = &cases.get(kind).ok_or("missing gap case")?[variant];
        for role in ["value_target", "identity_target"] {
            let pointer = gap[role].as_str().ok_or("missing gap address")?;
            if fields.pointer(pointer).is_none() {
                return Err(format!("{kind}: missing schema-gap address {pointer}"));
            }
        }
    }
    Ok(())
}

/// The paths of a setting: one, or one for each entry of its list.
fn addresses_of(
    domain: &'static ParameterDomain,
) -> impl Iterator<Item = (&'static ParameterDomain, String)> {
    let entries = match domain.path {
        "/input_levels/*" => 8,
        path if path.starts_with("/bands/") => 6,
        path if path.starts_with("/ops/") => 4,
        _ if domain.in_list() => 16,
        _ => 1,
    };
    (0..entries).map(move |entry| (domain, domain.path_at(entry)))
}

#[test]
fn every_retained_parameter_address_exists_and_accounts_for_the_serialized_shape() {
    check_fields(&mapping(), &serialized_cases()).unwrap();
}

#[test]
fn missing_target_field_is_a_real_failure() {
    let mut map = mapping();
    map["modules"]["noise"]["parameters"]["level"]["targets"] = json!(["/not_a_real_field"]);
    assert!(
        check_fields(&map, &serialized_cases())
            .unwrap_err()
            .contains("missing serialized target")
    );
}

#[test]
fn deleted_and_added_canonical_fields_are_real_failures() {
    let mut cases = serialized_cases();
    assert!(
        cases
            .get_mut("noise")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .get_mut("noise")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("level")
            .is_some()
    );
    assert!(
        check_fields(&mapping(), &cases)
            .unwrap_err()
            .contains("missing serialized target")
    );
    let mut cases = serialized_cases();
    cases.get_mut("noise").unwrap()["noise"]["new_authored_field"] = json!(0.5);
    assert!(
        check_fields(&mapping(), &cases)
            .unwrap_err()
            .contains("uncovered serialized fields")
    );
}

#[test]
fn a_missing_retained_configuration_case_is_a_real_failure() {
    let mut cases = serialized_cases();
    cases.remove("sampler");
    assert!(
        check_fields(&mapping(), &cases)
            .unwrap_err()
            .contains("missing real serialized case")
    );
}

#[test]
fn a_wrong_canonical_variant_is_a_real_failure() {
    let mut map = mapping();
    map["modules"]["noise"]["v2_variant"] = json!("amplifier");
    assert!(
        check_fields(&map, &serialized_cases())
            .unwrap_err()
            .contains("wrong canonical variant")
    );
}

#[test]
fn segment_and_matrix_array_selectors_name_checked_fixed_roles() {
    let cases = serialized_cases();
    assert_eq!(
        cases["mseg"]["mseg"]["segments"].as_array().unwrap().len(),
        16
    );
    let entries = cases["mod_matrix"]["mod_matrix"]["slots"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 16);
    for (position, entry) in entries.iter().enumerate() {
        assert_eq!(entry["position"], json!(position));
    }
}

#[test]
fn dynamic_schema_gap_addresses_require_real_history_and_value_fields() {
    let cases = serialized_cases();
    for kind in ["script", "audio_script"] {
        let fields = &cases[kind]["script"]["parameter_state"];
        assert_eq!(fields["history"]["entries"][0]["name"], json!("knob"));
        assert_eq!(
            fields["history"]["entries"][0]["id"],
            fields["values"][0]["id"]
        );
        assert_eq!(fields["values"][0]["value"], json!(0.375));
    }
    let mut map = mapping();
    map["known_source_gaps"]["script"]["value_target"] = json!("/missing_values");
    assert!(
        check_fields(&map, &cases)
            .unwrap_err()
            .contains("missing schema-gap address")
    );
}

#[test]
fn registered_editor_values_survive_the_native_codec_for_every_static_field() {
    use perty_project::authoring::parameter_domains::REGISTER;
    use perty_project::authoring::parameter_fields::FieldChange;
    let cases = tagged_cases();
    let mut addresses = BTreeSet::new();
    for (domain, path) in REGISTER.iter().flat_map(addresses_of) {
        let path = path.as_str();
        let variant = domain.variant;
        assert!(addresses.insert((variant, path.to_owned())));
        let config = &cases[if variant == "wavetable_oscillator" {
            "wavetable_osc"
        } else {
            variant
        }];
        let typed: NodeDefinition =
            serde_json::from_str(&json!({variant:config}).to_string()).unwrap();
        let encoded = serde_json::to_string(&typed).unwrap();
        let canonical: Value = serde_json::from_str(&encoded).unwrap();
        let original = &canonical[variant];
        assert!(original.pointer(path).is_some(), "{variant}{path}");
        let mut rejected = typed.clone();
        assert!(
            FieldChange::new(path, "[]")
                .unwrap()
                .apply(&mut rejected)
                .is_err()
        );
        assert_eq!(rejected, typed);
        if let Some(range) = domain.native_bounds {
            let adjacent = |value: f64, above: bool| {
                if domain.is_integer() {
                    return (value + if above { 1.0 } else { -1.0 }).to_string();
                }
                let neighbor = if above {
                    (value as f32).next_up()
                } else {
                    (value as f32).next_down()
                };
                if neighbor.is_finite() {
                    neighbor.to_string()
                } else {
                    (value * 2.0).to_string()
                }
            };
            for (bound, included, above) in [
                (range.minimum, range.minimum_inclusive, false),
                (range.maximum, range.maximum_inclusive, true),
            ] {
                for (token, expected) in [
                    (bound.to_string(), included),
                    (adjacent(bound, above), false),
                ] {
                    let mut edited = typed.clone();
                    let result = FieldChange::new(path, &token).unwrap().apply(&mut edited);
                    assert_eq!(
                        result.is_ok(),
                        expected,
                        "{variant}{path} native {token}: {result:?}"
                    );
                    if !expected {
                        assert_eq!(typed, edited);
                    }
                }
            }
        }
        let mut values = domain
            .choices()
            .unwrap()
            .into_iter()
            .map(|(v, _)| v)
            .collect::<Vec<_>>();
        if let (Some(low), Some(high)) = (domain.minimum, domain.maximum) {
            for endpoint in [low, high] {
                let token = domain.display_token_to_native(&endpoint.to_string());
                if domain.upper_exclusive && endpoint == high {
                    assert!(token.is_err());
                    continue;
                }
                values.push(serde_json::from_str(&token.unwrap()).unwrap());
            }
        }
        values.push(original.pointer(path).unwrap().clone());
        for value in values {
            let mut decoded = typed.clone();
            FieldChange::new(path, &value.to_string())
                .unwrap()
                .apply(&mut decoded)
                .unwrap_or_else(|e| panic!("{variant}{path} {value}: {e}"));
            let saved = serde_json::to_string(&decoded).unwrap();
            let reopened: NodeDefinition = serde_json::from_str(&saved).unwrap();
            assert_eq!(decoded, reopened, "{variant}{path}");
            let mut preserved = serde_json::from_str::<Value>(&saved).unwrap();
            if domain
                .choices()
                .unwrap()
                .iter()
                .any(|(choice, _)| *choice == value)
            {
                assert_eq!(
                    preserved[variant].pointer(path),
                    Some(&value),
                    "{variant}{path} choice readback"
                );
            }
            *preserved[variant].pointer_mut(path).unwrap() =
                original.pointer(path).unwrap().clone();
            assert_eq!(
                &preserved[variant], original,
                "{variant}{path} changed siblings"
            );
        }
    }
    assert_eq!(addresses.len(), 662);
}

#[test]
fn exact_display_conversion_preserves_strict_boundaries_and_large_integers() {
    use perty_project::authoring::parameter_domains::field;
    let depth = field("lfo", "/depth").unwrap();
    let outside = depth
        .display_token_to_native("100.000000000000000000001")
        .unwrap();
    assert!(serde_json::from_str::<perty_project::sampling::UnitValue>(&outside).is_err());
    let phase = field("oscillator", "/phase").unwrap();
    assert!(
        phase
            .display_token_to_native("360.0000000000000000001")
            .is_err()
    );
    assert_eq!(phase.display_token_to_native("360").unwrap(), "1");
    let seed = field("random_gates", "/seed").unwrap();
    for distinct in ["16777216", "16777217", "4294967295"] {
        assert_eq!(seed.display_token_to_native(distinct).unwrap(), distinct);
    }
    let beats = field("lfo", "/sync_division").unwrap();
    assert_eq!(beats.display_token_to_native("1").unwrap(), "15625e-6");
}

#[test]
fn every_static_native_leaf_has_a_registered_editor_address() {
    use perty_project::authoring::parameter_domains::{REGISTER, fields};
    let mut variants = BTreeSet::new();
    for saved in serialized_cases().into_values() {
        let (variant, config) = saved.as_object().unwrap().iter().next().unwrap();
        if variant == "script" {
            continue;
        }
        variants.insert(variant.clone());
        let mut actual = BTreeSet::new();
        leaves(config, "", &mut actual);
        for slot in 0..16 {
            if variant.as_str() == "mod_matrix" {
                actual.remove("/next_slot");
                assert!(actual.remove(&format!("/slots/{slot}/position")));
                assert!(actual.remove(&format!("/slots/{slot}/script")));
            }
        }
        if matches!(
            variant.as_str(),
            "convolver" | "granular_osc" | "wavetable_oscillator"
        ) {
            actual.retain(|path| !path.starts_with("/source/"));
            actual.insert("/source".to_owned());
        }
        let registered = fields(variant)
            .flat_map(addresses_of)
            .map(|(_, path)| path)
            .collect::<BTreeSet<_>>();
        assert_eq!(registered, actual, "{variant}");
    }
    assert_eq!(
        variants,
        REGISTER.iter().map(|f| f.variant.to_owned()).collect()
    );
}

#[test]
fn registered_defaults_rebuild_native_creation_presets() {
    use perty_project::authoring::presentation::{filter, lfo, oscillator_preset};
    let mut compared = 0;
    for (kind, saved) in serialized_cases() {
        let expected = match kind.as_str() {
            "filter" => NodeDefinition::Filter(filter::creation_preset().unwrap()),
            "lfo" => NodeDefinition::Lfo(lfo::creation_preset().unwrap()),
            "oscillator" => NodeDefinition::Oscillator(oscillator_preset().unwrap()),
            _ => continue,
        };
        let node = defaulted(&kind, &saved);
        assert_eq!(node, expected, "{kind}");
        compared += 1;
    }
    assert_eq!(compared, 3);
}

#[test]
fn registered_defaults_are_not_among_the_renderers_refused_probes() {
    use perty_project::authoring::parameter_domains::REGISTER;
    // Tokens spell one number several ways (`0e-2`, `0.0`, `0`), so numbers
    // compare by value and anything else by its decoded JSON.
    let same = |a: &str, b: &str| {
        let (a, b): (Value, Value) = (
            serde_json::from_str(a).unwrap(),
            serde_json::from_str(b).unwrap(),
        );
        match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => a == b,
        }
    };
    assert!(same("0e-2", "0.0") && same("100e-2", "1") && !same("0e-2", "1.0"));
    let mut checked = 0;
    for field in REGISTER {
        if let (Some(default), Some(refused)) = (field.default_at(0), field.probe_refusals) {
            assert!(
                !refused.iter().any(|probe| same(probe, default)),
                "{}{}",
                field.variant,
                field.path
            );
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn choice_options_name_every_registered_choice() {
    use perty_project::authoring::parameter_domains::REGISTER;
    for field in REGISTER {
        let values: Vec<_> = field
            .choices()
            .unwrap()
            .into_iter()
            .map(|(v, _)| v)
            .collect();
        let options = field.choice_options().unwrap();
        assert_eq!(
            options.iter().map(|o| o.value.clone()).collect::<Vec<_>>(),
            values,
            "{}{}",
            field.variant,
            field.path
        );
        assert!(options.iter().all(|o| !o.label.trim().is_empty()));
    }
}

#[test]
fn playback_classifications_and_notes_cover_all_register_roles() {
    use perty_project::authoring::parameter_domains::{PlaybackClass, REGISTER, field};
    let mut counts = BTreeMap::new();
    for entry in REGISTER {
        let note = entry.playback_note();
        assert!(
            note.contains("Classification:"),
            "{}{} missing classification in playback_note",
            entry.variant,
            entry.path
        );
        let key = match entry.playback_class {
            PlaybackClass::Played => "played",
            PlaybackClass::Reference => "reference",
            PlaybackClass::Refused => "refused",
            PlaybackClass::DeclaredInert { .. } => "declared_inert",
            PlaybackClass::Observation => "observation",
        };
        *counts.entry(key).or_insert(0_usize) += 1;
    }
    assert_eq!(counts["played"], 452);
    assert_eq!(counts["reference"], 9);
    assert_eq!(counts.get("refused").copied().unwrap_or(0), 0);
    assert_eq!(counts.get("declared_inert").copied().unwrap_or(0), 0);
    assert_eq!(counts["observation"], 10);

    assert_eq!(
        field("filter", "/envelope_amount").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("filter", "/cutoff_mod").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("shimmer_reverb", "/decay").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("shimmer_reverb", "/damping").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("granular_osc", "/freeze").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("granular_osc", "/pan_spread").unwrap().playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("compressor", "/detector_source")
            .unwrap()
            .playback_class,
        PlaybackClass::Reference
    );
    assert_eq!(
        field("compressor", "/sidechain_filter")
            .unwrap()
            .playback_class,
        PlaybackClass::Played
    );
    assert_eq!(
        field("delay", "/sync_division").unwrap().playback_class,
        PlaybackClass::Played
    );
    for observer in [
        "oscilloscope",
        "signal_monitor",
        "spectrum_analyzer",
        "level_meter",
    ] {
        let mut seen = 0_usize;
        for entry in perty_project::authoring::parameter_domains::fields(observer) {
            assert_eq!(entry.playback_class, PlaybackClass::Observation);
            seen += 1;
        }
        assert!(seen > 0, "expected registered fields for {observer}");
    }

    // Pin the serialized descriptor JSON representation of PlaybackClass / CatalogueStage.
    for (variant, path, expected_json) in [
        ("oscillator", "/level", json!({"kind": "played"})),
        ("sampler", "/map", json!({"kind": "reference"})),
        ("delay", "/mode", json!({"kind": "played"})),
        ("compressor", "/sidechain_filter", json!({"kind": "played"})),
        ("oscilloscope", "/gain", json!({"kind": "observation"})),
    ] {
        let domain = field(variant, path).unwrap();
        let serialized = serde_json::to_value(domain).unwrap();
        assert_eq!(
            serialized["playback_class"], expected_json,
            "{variant}{path} playback_class JSON"
        );
    }
}
