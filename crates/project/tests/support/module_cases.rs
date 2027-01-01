//! Shared native module examples and registered creation values.
#[path = "native_configurations.rs"]
pub mod native_configurations;
use perty_core::{
    oscillator::{AntiAliasMode, FmMode, Waveform},
    sampler::{PlayDirection, SamplerPlayMode},
};
use perty_project::graph::NodeDefinition;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn tagged_cases() -> BTreeMap<String, Value> {
    let mut result: BTreeMap<_, _> = native_configurations::cases()
        .into_iter()
        .map(|(kind, value)| {
            let kind = if kind == "wavetable_oscillator" {
                "wavetable_osc"
            } else {
                kind
            };
            (kind.to_owned(), value)
        })
        .collect();
    result.insert("oscillator".into(), json!({
        "waveform": Waveform::default(), "frequency":440.0,"detune":0.0,"octave":0.0,
        "pulse_width":0.5,"level":0.75,"phase":0.25,"fm_mode":FmMode::default(),
        "fm_amount":0.25,"unison_voices":3,"unison_detune":12.5,"unison_spread":0.625,
        "unison_phase_random":0.375,"cross_mod_amount":0.125,"anti_alias":AntiAliasMode::default(),"glide_time":0.125
    }));
    result.insert(
        "amplifier".into(),
        json!({"level":0.5,"pan":-0.25,"cv_bipolar":true}),
    );
    result.insert("sampler".into(), json!({
        "map":"1","pitch_tracking":true,"level":0.75,"play_mode":SamplerPlayMode::default(),
        "direction":PlayDirection::default(),"velocity_sensitivity":0.5,"fine_tune":-3.5,"start_offset":0.125
    }));
    result.insert("mod_matrix".into(), json!({
        "next_slot":16,"slots":(0..16).map(|position|json!({
            "position":position,"source":null,"destination":null,"amount":-0.25,"enabled":false,"script":null
        })).collect::<Vec<_>>()
    }));
    // Both domains share one canonical variant. Dynamic knob values are a known
    // gap in the default-module schema, separate from its static parameter keys.
    for kind in ["script", "audio_script"] {
        result.insert(kind.into(), json!({
            "version":2,"domain":if kind == "script" {"control"} else {"audio_mono"},
            "source":"param knob = 0.25\nout = knob","state":"1","parameter_state":{"history":{"next":"1","entries":[{"name":"knob","id":"0"}]},"values":[{"id":"0","value":0.375}]},
            "bindings":{"rows":[]}
        }));
    }
    // Supply declaration order opposite to the fixed domain roles. The checked
    // types must restore their own canonical role order before pointer lookup.
    result.get_mut("mseg").unwrap()["segments"]
        .as_array_mut()
        .unwrap()
        .reverse();
    result.get_mut("mod_matrix").unwrap()["slots"]
        .as_array_mut()
        .unwrap()
        .reverse();
    result
}
pub fn serialized_cases() -> BTreeMap<String, Value> {
    tagged_cases()
        .into_iter()
        .map(|(kind, fields)| {
            let variant = match kind.as_str() {
                "audio_script" => "script",
                "wavetable_osc" => "wavetable_oscillator",
                other => other,
            };
            let definition: NodeDefinition =
                serde_json::from_str(&json!({variant:fields}).to_string()).unwrap();
            let saved = serde_json::to_value(definition).unwrap();
            (kind, saved)
        })
        .collect()
}

/// Apply registered defaults to a configured node, retaining the sampler map.
pub fn defaulted(kind: &str, saved: &Value) -> NodeDefinition {
    use perty_project::authoring::{parameter_domains, parameter_fields::FieldChange};
    let variant = saved.as_object().unwrap().keys().next().unwrap();
    let mut node: NodeDefinition = serde_json::from_str(&saved.to_string()).unwrap();
    for field in parameter_domains::fields(variant) {
        let Some(token) = field.default_at(0) else {
            assert_eq!((kind, field.path), ("sampler", "/map"));
            continue;
        };
        let path = field.path_at(0);
        FieldChange::new(&path, token)
            .unwrap()
            .apply(&mut node)
            .unwrap_or_else(|e| panic!("{variant}{path} = {token}: {e}"));
    }
    node
}
