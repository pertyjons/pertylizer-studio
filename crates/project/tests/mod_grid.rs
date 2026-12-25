#[path = "support/native_configurations.rs"]
mod native_configurations;
use perty_project::{
    editor::GraphLayout,
    identity::{EntityOrdinal, NodeId, TrackId},
    mod_grid::*,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    json!({
        "id": "1", "name": "Control garden", "description": "Authored routing",
        "color": null, "version":2,"scope":"track", "assigned_tracks": ["200", "100"],
        "nodes": [
            {"id":"2", "description":"Hosted clock", "config":{"module":{
                "definition":{"lfo":{"waveform":"Triangle", "rate":0.5, "depth":0.625,
                    "phase":0.125, "tempo_sync":false, "sync_division":0.25, "retrigger":true}},
                "seed":"18446744073709551615"}}},
            {"id":"3", "description":"Macro note", "config":{"macro":{"name":"Amount", "value":0.375}}},
            {"id":"4", "description":"Beat clock", "config":{"transport":{"source":"beat_phase"}}},
            {"id":"5", "description":"External control", "config":{"midi_cc":{"version":2,"cc":127, "channel":{"channel_request":255}}}},
            {"id":"6", "description":"Explicit source-channel tap", "config":{"audio_tap":{"source":{"track_source_channel":{"track":"300","position":"pre_fader"}}}}},
            {"id":"7", "description":"Host pitch", "config":{"target":{"target":{"relative":"this_track_pitch"}, "amount":12.5, "combine":"add"}}},
            {"id":"8", "description":"Another instrument", "config":{"target":{"target":{"absolute":{"owner":{"node":"900"}, "parameter":{"native":"cutoff"}}}, "amount":-24.0, "combine":"add"}}},
            {"id":"9", "description":"Concrete bus point", "config":{"audio_tap":{"source":{"point":{"owner":{"bus":"400"},"position":"pre_fader"}}}}},
            {"id":"10", "description":"Omni", "config":{"midi_cc":{"version":2,"cc":0, "channel":{"omni":{}}}}}
        ],
        "edges": [
            {"id":"20", "from":{"node":"2", "port":"out"}, "to":{"node":"7", "port":"in"}},
            {"id":"21", "from":{"node":"3", "port":"out"}, "to":{"node":"2", "port":"rate_cv"}},
            {"id":"22", "from":{"node":"6", "port":"out"}, "to":{"node":"8", "port":"in"}}
        ]
    })
}
fn decode(value: &Value) -> Result<ModGridDefinition, serde_json::Error> {
    serde_json::from_str(&value.to_string())
}
fn structure_error(value: Value) -> ModGridDataError {
    ModGridDefinition::try_from(serde_json::from_value::<ModGridCandidate>(value).unwrap())
        .unwrap_err()
}

#[test]
fn all_six_kinds_retain_typed_intent_full_seeds_references_and_separate_editor_positions() {
    let value = fixture();
    let definition = decode(&value).unwrap();
    let saved = serde_json::to_value(&definition).unwrap();
    assert_eq!(saved["nodes"], value["nodes"]);
    assert_eq!(saved["name"], "Control garden");
    assert_eq!(saved["description"], "Authored routing");
    assert_eq!(saved["color"], Value::Null);
    assert_eq!(saved["assigned_tracks"], json!(["200", "100"]));
    assert_eq!(decode(&saved).unwrap(), definition);
    let ModGridConfig::Module {
        seed: Some(seed), ..
    } = &definition.data().nodes[0].config
    else {
        panic!("hosted seed")
    };
    assert_eq!(seed.as_u64(), u64::MAX);
    assert_eq!(
        definition.data().nodes[4].config,
        ModGridConfig::AudioTap {
            source: ModGridAudioTap::TrackSourceChannel {
                track: TrackId::try_from(300).unwrap(),
                position: perty_project::document::TapPosition::PreFader
            }
        }
    );
    let layout: GraphLayout = serde_json::from_value(json!({
        "version":2, "id":"800", "scope":{"kind":"graph","graph":"1"}, "nodes":[{"node":"2", "position":{"x":-12.5,"y":37.25}}],
        "groups":[], "viewport":null
    }))
    .unwrap();
    assert_eq!(layout.scope.graph(), Some(definition.data().id));
    assert_eq!(layout.nodes[0].node, definition.data().nodes[0].id);
    assert_eq!(
        serde_json::from_slice::<GraphLayout>(&serde_json::to_vec(&layout).unwrap()).unwrap(),
        layout
    );
    assert!(saved.get("node_positions").is_none());
    // Global storage retains dormant assignments and host-relative intent.
    let mut global = value;
    global["scope"] = json!("global");
    let global = decode(&global).unwrap();
    assert_eq!(global.data().assigned_tracks.len(), 2);
    assert!(matches!(
        global.data().nodes[5].config,
        ModGridConfig::Target {
            target: ModGridTarget::Relative(
                perty_project::timeline::RelativeTarget::ThisTrackPitch
            ),
            ..
        }
    ));
}

#[test]
fn closed_shapes_require_every_member_and_reject_runtime_or_misspelled_fields() {
    let base = fixture();
    for path in [
        "",
        "/nodes/0",
        "/nodes/0/config/module",
        "/nodes/1/config/macro",
        "/nodes/2/config/transport",
        "/nodes/3/config/midi_cc",
        "/nodes/4/config/audio_tap",
        "/nodes/5/config/target",
        "/nodes/6/config/target/target/absolute",
        "/nodes/4/config/audio_tap/source/track_source_channel",
        "/nodes/7/config/audio_tap/source/point",
        "/nodes/7/config/audio_tap/source/point/owner",
        "/nodes/8/config/midi_cc/channel/omni",
        "/edges/0",
        "/edges/0/from",
        "/edges/0/to",
    ] {
        let object = base.pointer(path).unwrap().as_object().unwrap();
        for field in object.keys() {
            let mut changed = base.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(decode(&changed).is_err(), "missing {path}/{field}");
        }
        for field in [
            "unknown",
            "runtime_instances",
            "tap_samples",
            "processing_order",
        ] {
            let mut changed = base.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(field.to_owned(), json!(0));
            assert!(decode(&changed).is_err(), "unknown {path}/{field}");
        }
    }
    for invalid in [
        json!({"macro":{"name":"x","value":0.5},"target":{}}),
        json!({"unknown":{}}),
    ] {
        let mut changed = base.clone();
        changed["nodes"][0]["config"] = invalid;
        assert!(decode(&changed).is_err());
    }
}

#[test]
fn quantities_midi_choices_and_decimal_id_seed_boundaries_refuse_without_clamps() {
    let base = fixture();
    for (path, invalid) in [
        ("/nodes/1/config/macro/value", json!(-0.001)),
        ("/nodes/1/config/macro/value", json!(1.001)),
        ("/nodes/3/config/midi_cc/cc", json!(128)),
        ("/nodes/3/config/midi_cc/cc", json!(-1)),
        ("/nodes/3/config/midi_cc/cc", json!(1.5)),
        ("/nodes/3/config/midi_cc/channel/channel_request", json!(-1)),
        (
            "/nodes/3/config/midi_cc/channel/channel_request",
            json!(256),
        ),
        ("/nodes/2/config/transport/source", json!("unknown")),
        ("/nodes/5/config/target/target/relative", json!("unknown")),
        ("/nodes/5/config/target/combine", json!("replace")),
        ("/nodes/5/config/target/amount", Value::Null),
        ("/id", json!("0")),
        ("/nodes/0/id", json!(2)),
    ] {
        let mut changed = base.clone();
        *changed.pointer_mut(path).unwrap() = invalid;
        assert!(decode(&changed).is_err(), "{path}");
    }
    for seed in [
        json!(1),
        json!("01"),
        json!("+1"),
        json!("1.0"),
        json!("1e0"),
        json!("-1"),
        json!("18446744073709551616"),
    ] {
        let mut changed = base.clone();
        changed["nodes"][0]["config"]["module"]["seed"] = seed;
        assert!(decode(&changed).is_err());
    }
    for amount in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(TargetRelativeDepth::try_from(amount).is_err());
    }
    for amount in [-24.0, -0.0, 0.0, 32768.5, f32::MAX] {
        let depth = TargetRelativeDepth::try_from(amount).unwrap();
        assert_eq!(depth.as_f32().to_bits(), amount.to_bits());
    }
    // Parsing directly avoids rounding an out-of-domain lexeme through Value.
    for fragment in ["\"value\":0.375", "\"depth\":0.625"] {
        let raw = base.to_string().replace(
            fragment,
            &format!(
                "{}:1.0000000000000000001",
                fragment.split(':').next().unwrap()
            ),
        );
        assert!(serde_json::from_str::<ModGridDefinition>(&raw).is_err());
    }
    assert_eq!(ModModuleSeed::new(u64::MAX).as_u64(), u64::MAX);
}

#[test]
fn local_identity_ownership_endpoints_assignments_and_single_input_law_are_checked() {
    let base = fixture();
    for path in ["/nodes/0/id", "/edges/0/id"] {
        let mut changed = base.clone();
        *changed.pointer_mut(path).unwrap() = json!("1");
        assert_eq!(
            structure_error(changed),
            ModGridDataError::DuplicateIdentity(EntityOrdinal::try_from(1).unwrap())
        );
    }
    let mut changed = base.clone();
    changed["assigned_tracks"] = json!(["200", "100", "200"]);
    assert_eq!(
        decode(&changed).unwrap().data().assigned_tracks,
        [200_u64, 100, 200].map(|id| TrackId::try_from(id).unwrap())
    );
    for endpoint in ["from", "to"] {
        let mut changed = base.clone();
        changed["edges"][0][endpoint]["node"] = json!("99");
        assert!(
            matches!(structure_error(changed), ModGridDataError::MissingEndpoint { node, .. } if node == NodeId::try_from(99).unwrap())
        );
    }
    let mut changed = base.clone();
    let mut repeated = changed["edges"][0].clone();
    repeated["id"] = json!("23");
    changed["edges"].as_array_mut().unwrap().push(repeated);
    assert!(
        matches!(structure_error(changed), ModGridDataError::RepeatedInput { node, .. } if node == NodeId::try_from(7).unwrap())
    );
    for source in ["3", "4", "5", "6", "7", "9", "10"] {
        let mut changed = base.clone();
        changed["edges"][0]["from"] = json!({"node":source,"port":"missing"});
        assert!(matches!(
            structure_error(changed),
            ModGridDataError::SourcePort { .. }
        ));
    }
    for target in ["3", "4", "5", "6", "9", "10"] {
        let mut changed = base.clone();
        changed["edges"][0]["to"] = json!({"node":target,"port":"in"});
        assert!(matches!(
            structure_error(changed),
            ModGridDataError::TargetPort { .. }
        ));
    }
    for (path, ordinal) in [("/nodes/0/id", "3"), ("/edges/0/id", "3")] {
        let mut changed = base.clone();
        *changed.pointer_mut(path).unwrap() = json!(ordinal);
        assert_eq!(
            structure_error(changed),
            ModGridDataError::DuplicateIdentity(EntityOrdinal::try_from(3).unwrap())
        );
    }
    let mut changed = base.clone();
    changed["edges"][0]["from"] = json!({"node":"7", "port":"out"});
    assert!(matches!(
        structure_error(changed),
        ModGridDataError::SourcePort { .. }
    ));
    let mut changed = base;
    changed["edges"][0]["to"]["port"] = json!("out");
    assert!(matches!(
        structure_error(changed),
        ModGridDataError::TargetPort { .. }
    ));
}

#[test]
fn declaration_assignment_and_edge_permutations_preserve_explicit_order_beyond_v1_cap() {
    let mut base = fixture();
    for ordinal in 30..80 {
        base["nodes"].as_array_mut().unwrap().push(
            json!({"id":ordinal.to_string(), "description":"No positional identity",
            "config":{"macro":{"name":"Same label","value":0.125}}}),
        );
    }
    assert!(base["nodes"].as_array().unwrap().len() > 32);
    let expected = serde_json::to_vec(&decode(&base).unwrap()).unwrap();
    let mut changed = base.clone();
    for key in ["nodes", "edges", "assigned_tracks"] {
        changed[key].as_array_mut().unwrap().reverse();
    }
    let reordered = decode(&changed).unwrap();
    assert_eq!(serde_json::to_value(&reordered).unwrap(), changed);
    assert_ne!(serde_json::to_vec(&reordered).unwrap(), expected);
    let mut changed = base;
    changed["id"] = json!(u64::MAX.to_string());
    assert_eq!(decode(&changed).unwrap().data().id.as_u64(), u64::MAX);
}

#[test]
fn all_transport_and_track_parameter_choices_round_trip_and_hosted_admission_is_not_faked() {
    for source in ["beat_phase", "bar_phase", "tempo", "position_beats"] {
        let mut value = fixture();
        value["nodes"][2]["config"]["transport"]["source"] = json!(source);
        assert_eq!(
            serde_json::to_value(decode(&value).unwrap()).unwrap()["nodes"][2]["config"]["transport"]
                ["source"],
            source
        );
    }
    for target in [
        json!({"this_track_performance_mix":"volume"}),
        json!({"this_track_performance_mix":"pan"}),
        json!({"this_track_performance_mix":"mute"}),
        json!("this_track_pitch"),
    ] {
        let mut value = fixture();
        value["nodes"][5]["config"]["target"]["target"]["relative"] = target.clone();
        assert_eq!(
            serde_json::to_value(decode(&value).unwrap()).unwrap()["nodes"][5]["config"]["target"]
                ["target"]["relative"],
            target
        );
    }
    let mut value = fixture();
    value["edges"] = json!([
        {"id":"20","from":{"node":"2","port":"unknown_output"},"to":{"node":"2","port":"unknown_input"}}
    ]);
    // Local storage preserves the hosted self-cycle and unknown hosted interfaces.
    // A future compiler must diagnose both; this check cannot admit either.
    let definition = decode(&value).unwrap();
    assert_eq!(definition.data().edges.len(), 1);
    let mut candidate = definition.candidate();
    candidate.nodes.reverse();
    let expected_nodes = candidate.nodes.clone();
    let reordered = ModGridDefinition::try_from(candidate).unwrap();
    assert_eq!(reordered.data().nodes, expected_nodes);
    assert_ne!(reordered, definition);
}

#[test]
fn hosted_reference_free_configurations_round_trip_without_flat_f32_maps_or_defaults() {
    for (tag, config) in native_configurations::cases() {
        let mut value = fixture();
        value["nodes"][0]["config"]["module"]["definition"] = json!({tag: config});
        value["nodes"][0]["config"]["module"]["seed"] = Value::Null;
        let definition = decode(&value).unwrap();
        let independent: perty_project::graph::NodeDefinition =
            serde_json::from_str(&value["nodes"][0]["config"]["module"]["definition"].to_string())
                .unwrap();
        let ModGridConfig::Module {
            definition: hosted,
            seed,
        } = &definition.data().nodes[0].config
        else {
            panic!("hosted configuration")
        };
        assert_eq!(hosted.as_ref(), &independent, "{tag}");
        assert!(seed.is_none());
        assert_eq!(
            decode(&serde_json::to_value(&definition).unwrap()).unwrap(),
            definition
        );
    }
}

#[test]
fn depth_json_has_single_rounding_nonzero_underflow_refusal_and_bit_exact_signed_zero() {
    for raw in [
        "1e-50", "-1e-50", "1e999", "-1e999", "null", "true", "\"1\"",
    ] {
        assert!(
            serde_json::from_str::<TargetRelativeDepth>(raw).is_err(),
            "{raw}"
        );
    }
    for raw in ["1e-50", "-1e-50", "1e999", "-1e999"] {
        let base = fixture().to_string();
        let encoded = base.replace("\"amount\":12.5", &format!("\"amount\":{raw}"));
        assert_ne!(base, encoded);
        assert!(
            serde_json::from_str::<ModGridDefinition>(&encoded).is_err(),
            "nested {raw}"
        );
    }
    let raw = "1.0000000596046447753906250000000001";
    let expected = TargetRelativeDepth::try_from(f32::from_bits(0x3f80_0001)).unwrap();
    assert_eq!(
        serde_json::from_str::<TargetRelativeDepth>(raw).unwrap(),
        expected
    );
    let encoded = fixture().to_string();
    let replaced = encoded.replace("\"amount\":12.5", &format!("\"amount\":{raw}"));
    assert_ne!(encoded, replaced);
    let definition: ModGridDefinition = serde_json::from_str(&replaced).unwrap();
    assert!(
        matches!(definition.data().nodes[5].config, ModGridConfig::Target { amount, .. } if amount == expected)
    );
    let mut definitions = Vec::new();
    for raw in ["0.0", "-0.0"] {
        let encoded = encoded.replace("\"amount\":12.5", &format!("\"amount\":{raw}"));
        let definition: ModGridDefinition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            serde_json::from_slice::<ModGridDefinition>(&serde_json::to_vec(&definition).unwrap())
                .unwrap(),
            definition
        );
        definitions.push(definition);
    }
    assert_ne!(definitions[0], definitions[1]);
}

#[test]
fn relative_targets_use_the_existing_typed_clip_vocabulary_without_an_invented_key_resolver() {
    use perty_project::{
        timeline::{MixParameter, RelativeTarget},
        values::ParameterKey,
    };
    for relative in [
        RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume),
        RelativeTarget::ThisTrackPerformanceMix(MixParameter::Pan),
        RelativeTarget::ThisTrackPerformanceMix(MixParameter::Mute),
        RelativeTarget::ThisTrackPitch,
    ] {
        let mut value = fixture();
        value["nodes"][5]["config"]["target"]["target"] =
            serde_json::to_value(ModGridTarget::Relative(relative.clone())).unwrap();
        let definition = decode(&value).unwrap();
        assert!(
            matches!(&definition.data().nodes[5].config, ModGridConfig::Target {
            target: ModGridTarget::Relative(actual), .. } if actual == &relative)
        );
    }
    for relative in [
        RelativeTarget::ThisSourceChannelMix(MixParameter::Volume),
        RelativeTarget::ThisSourceInstanceTrim,
        RelativeTarget::ThisSourcePatchTrim,
        RelativeTarget::ThisTarget(ParameterKey::try_from("cutoff".to_owned()).unwrap().into()),
        RelativeTarget::Node {
            slot: perty_project::identity::NodeBindingSlotId::try_from(400).unwrap(),
            parameter: ParameterKey::try_from("cutoff".to_owned()).unwrap().into(),
        },
    ] {
        let mut value = fixture();
        value["nodes"][5]["config"]["target"]["target"] =
            serde_json::to_value(ModGridTarget::Relative(relative)).unwrap();
        assert_eq!(
            structure_error(value),
            ModGridDataError::RelativeContext {
                node: NodeId::try_from(7).unwrap()
            }
        );
    }
}

#[test]
fn positioned_concrete_bus_and_channel_taps_retain_the_exact_typed_owner_without_root_claims() {
    use perty_project::{
        document::{AudioTap, AudioTapOwner, TapPosition},
        identity::{BusId, ChannelId},
    };
    for owner in [
        AudioTapOwner::Bus(BusId::try_from(400).unwrap()),
        AudioTapOwner::Channel(ChannelId::try_from(500).unwrap()),
    ] {
        for position in [
            TapPosition::PreEffects,
            TapPosition::PostEffects,
            TapPosition::PreFader,
            TapPosition::PostFader,
        ] {
            let expected = ModGridConfig::AudioTap {
                source: ModGridAudioTap::Point(AudioTap { owner, position }),
            };
            let mut value = fixture();
            value["nodes"][7]["config"] = serde_json::to_value(&expected).unwrap();
            assert_eq!(decode(&value).unwrap().data().nodes[7].config, expected);
        }
    }
    // These are explicit stored points. A root converter must still establish
    // which real BusId is master and whether its signal law reproduces V1.
}

#[test]
fn hosted_control_references_round_trip_locally_and_audio_domains_remain_refused() {
    let script = json!({"script":{"version":2,"domain":"control","source":"out = 0", "state":"80",
        "parameter_state":{"history":{"next":"0","entries":[]},"values":[]},"bindings":{"rows":[]}}});
    let matrix = json!({"mod_matrix":{"grid_size":"Grid1x1", "slots":(0..16).map(|position| json!({
        "position":position,"source":null,"destination":null,"amount":0.0,"enabled":false,"script":null
    })).collect::<Vec<_>>()}});
    for definition in [script.clone(), matrix] {
        let mut value = fixture();
        value["nodes"][0]["config"]["module"]["definition"] = definition;
        let parsed = decode(&value).unwrap();
        assert_eq!(
            decode(&serde_json::to_value(&parsed).unwrap()).unwrap(),
            parsed
        );
    }
    for domain in ["audio_mono", "audio_stereo"] {
        let mut value = fixture();
        value["nodes"][0]["config"]["module"]["definition"] = script.clone();
        value["nodes"][0]["config"]["module"]["definition"]["script"]["domain"] = json!(domain);
        assert_eq!(
            structure_error(value),
            ModGridDataError::HostedReferences {
                node: NodeId::try_from(2).unwrap(),
                kind: HostedReferenceKind::Script,
            }
        );
    }
}

#[test]
fn required_version_two_rejects_unversioned_old_null_unknown_and_invalid_integer_contracts() {
    let mut missing = fixture();
    missing.as_object_mut().unwrap().remove("version");
    assert!(
        decode(&missing)
            .unwrap_err()
            .to_string()
            .contains("missing field `version`")
    );
    for value in [
        json!(null),
        json!(0),
        json!(1),
        json!(3),
        json!(-1),
        json!(2.0),
        json!("2"),
        json!(true),
        json!(4_294_967_296_u64),
    ] {
        let mut invalid = fixture();
        invalid["version"] = value.clone();
        assert!(decode(&invalid).is_err(), "version {value}");
    }
    let mut unknown = fixture();
    unknown["execution_order"] = json!([]);
    assert!(
        decode(&unknown)
            .unwrap_err()
            .to_string()
            .contains("unknown field")
    );
    assert_eq!(
        serde_json::to_value(decode(&fixture()).unwrap()).unwrap()["version"],
        json!(2)
    );
}
