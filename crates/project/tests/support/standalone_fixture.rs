//! Shared body-schema fixture; not a package admission witness.
use super::sample_map_fixture;

use perty_project::{
    assets::CanonicalAssets,
    authoring::AllocationAuthority,
    document::{InstrumentInstance, PatchDefinition, ProjectDocument},
    editor::ModuleGroup,
    graph::GraphDefinition,
    identity::{ChannelId, GraphId, GroupId, InstrumentId, PatchId},
    standalone::{
        PackageResources, PresetCandidate, PresetContent, SourceContextCandidate,
        SourceSeedProvenance, TemplateCandidate, TemplateCategory, TemplateMetadata,
        TemplateOrigin,
    },
};
use serde_json::json;

pub fn source() -> ProjectDocument {
    source_with_assets().0
}

pub fn source_with_assets() -> (ProjectDocument, CanonicalAssets) {
    let (mut data, assets) = sample_map_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = std::mem::replace(
        &mut data.master.effects,
        GraphDefinition {
            id: batch.allocate::<GraphId>().unwrap(),
            nodes: vec![],
            edges: vec![],
            output: None,
        },
    );
    data.master.effect_order.clear();
    let patch = PatchDefinition {
        id: batch.allocate::<PatchId>().unwrap(),
        metadata: serde_json::from_value(json!({"name":"Source patch","version":"1","description":null,"notes":null,"author":null,"color":null,"tags":[]})).unwrap(),
        graph,
        output_trim: serde_json::from_str("1.0").unwrap(),
    };
    let instrument: InstrumentInstance = serde_json::from_value(json!({
        "id":batch.allocate::<InstrumentId>().unwrap(),"name":"Instrument","description":"","category":"keys","color":null,
        "performance":{"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":8,"allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null},
        "trim":1.0,"patch":patch,
        "channel":{"id":batch.allocate::<ChannelId>().unwrap(),"mix":{"volume":1.0,"pan":0.0,"mute":false},
            "inserts":{"id":batch.allocate::<GraphId>().unwrap(),"nodes":[],"edges":[],"output":null},"insert_order":[]}
    })).unwrap();
    data.instruments.push(instrument);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    (data.validate(&assets).unwrap(), assets)
}

pub fn preset() -> PresetCandidate {
    let source = source();
    let data = source.data();
    PresetCandidate {
        resources: PackageResources {
            allocation: data.allocation.clone(),
            sampling: data.sampling.clone(),
            tunings: data.tunings.clone(),
        },
        source_context: Some(SourceContextCandidate {
            inherited_tuning: Some(data.default_tuning),
            inherited_glide: Some(data.default_glide),
            seed_provenance: data
                .seed
                .map_or(SourceSeedProvenance::Unseeded, SourceSeedProvenance::Value),
        }),
        content: PresetContent::Instrument(Box::new(data.instruments[0].clone())),
        layouts: data.editor.layouts.clone(),
    }
}

pub fn template() -> TemplateCandidate {
    let source = source();
    let data = source.data();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = data.instruments[0].patch.graph.clone();
    let mut layout = data.editor.layouts[0].clone();
    layout.groups = vec![ModuleGroup {
        id: batch.allocate::<GroupId>().unwrap(),
        name: "Group".into(),
        color: None,
        position: layout.nodes[0].position,
        collapsed: false,
        members: graph.nodes.iter().map(|node| node.id).collect(),
        inputs: vec![],
        outputs: vec![],
    }];
    TemplateCandidate {
        resources: PackageResources {
            allocation: batch.candidate_snapshot(&authority).unwrap(),
            sampling: data.sampling.clone(),
            tunings: vec![],
        },
        source_context: None,
        metadata: TemplateMetadata {
            name: "Template".into(),
            author_text: Some("Unstructured author".into()),
            description: None,
            category: Some(TemplateCategory::Utility),
            tags: vec![],
            color: None,
        },
        origin: TemplateOrigin::Unhosted {},
        graph,
        layout,
    }
}
