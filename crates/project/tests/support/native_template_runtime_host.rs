//! Explicit native host infrastructure, independent of imported template fields.
use super::{
    native_template_runtime_controls::filter_definition, owned_patch_cases,
    standalone_runtime_probe as preset_probe, template_runtime_protocol::TemplateRuntimeHost,
};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority, AllocationBatch,
        copy::{DefaultTuningCopy, InheritedGlideCopy},
        revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry},
        save::prepare_fresh_project_root,
    },
    graph::{GraphDefinition, GraphEdge, GraphEndpoint, GraphNode, NodeDefinition},
    identity::{GraphId, InstrumentId, NodeId, ProjectNamespace},
    values::{LinearGain, ProjectSeed},
};
use std::sync::Arc;

pub(super) struct NativeTemplateHost {
    pub(super) registry: OpenInstanceRegistry,
    pub(super) owner: DocumentRevisionOwner,
    pub(super) instrument: InstrumentId,
    pub(super) patch: GraphId,
    pub(super) channel: GraphId,
    pub(super) sampler: Option<NodeId>,
    pub(super) amplifier: Option<NodeId>,
    pub(super) second_amplifier: Option<NodeId>,
    pub(super) filter: Option<NodeId>,
}

pub(super) fn endpoint(node: NodeId, port: &str) -> GraphEndpoint {
    GraphEndpoint {
        node,
        port: port.to_owned().try_into().unwrap(),
    }
}

pub(super) fn connect(
    batch: &mut AllocationBatch,
    graph: &mut GraphDefinition,
    from: GraphEndpoint,
    to: GraphEndpoint,
) {
    graph.edges.push(GraphEdge {
        id: batch.allocate().unwrap(),
        from,
        to,
    });
}

pub(super) fn prepare(host: &TemplateRuntimeHost) -> NativeTemplateHost {
    // The Sampler fixture's own tuning is intentionally not this host's tuning.
    // Import its actual native instrument into the fresh 12-TET destination.
    let mut root = prepare_fresh_project_root(ProjectNamespace::from_bytes([221; 16])).unwrap();
    root.candidate.seed = Some(ProjectSeed::new(42));
    root.candidate.master.volume = LinearGain::try_from(perty_core::Gain::UNITY).unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(root.candidate, CanonicalAssets::default(), |bytes| {
            bytes.fill(222);
            Ok(())
        })
        .unwrap();
    let package = voice_package();
    let plan = owner
        .plan_package_copy(Arc::clone(&package), preset_probe::selected_roots(&package))
        .unwrap();
    let perty_project::format::package::ValidatedPackage::Preset(preset) = package.as_ref() else {
        panic!("native host preset")
    };
    let perty_project::standalone::PresetContent::Instrument(source) = &preset.body().content
    else {
        panic!("native host instrument")
    };
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(source.id, DefaultTuningCopy::FollowDestinationDefault)
        .unwrap();
    bindings
        .bind_inherited_glide(source.id, InheritedGlideCopy::FollowDestination)
        .unwrap();
    let prepared = owner
        .prepare_instrument_package_import(&plan, &bindings, preset_probe::copy_limits())
        .unwrap();
    let (prepared, report) = prepared.into_parts();
    let committed = owner.commit(prepared).unwrap();
    assert_eq!(
        committed.snapshot().document().data().instruments[0].id,
        report.destination_instrument
    );
    let before = owner.snapshot();
    let mut data = before.document().candidate();
    assert!(data.patterns.is_empty() && data.tracks.is_empty() && data.placements.is_empty());
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let instance = &mut data.instruments[0];
    let graph = &mut instance.patch.graph;
    let sampler = graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .clone();
    let envelope = graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Envelope(_)))
        .unwrap()
        .clone();
    let amplifier = graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Amplifier(_)))
        .unwrap()
        .clone();
    let mut selected_sampler = Some(sampler.id);
    let mut selected_amp = Some(amplifier.id);
    let mut selected_second_amp = None;
    let mut selected_filter = None;
    match host {
        TemplateRuntimeHost::PatchOutput { .. } => {
            graph.nodes.clear();
            graph.edges.clear();
            graph.output = None;
            selected_sampler = None;
            selected_amp = None;
        }
        TemplateRuntimeHost::ChannelEnd { .. } => {}
        TemplateRuntimeHost::FilterInput { .. } => {
            graph.nodes = vec![sampler];
            graph.edges.clear();
            graph.output = None;
            selected_amp = None;
        }
        TemplateRuntimeHost::ModulatedFilter { .. } => {
            let filter = GraphNode {
                id: batch.allocate().unwrap(),
                description: "Explicit native host Filter".into(),
                definition: filter_definition(),
            };
            selected_filter = Some(filter.id);
            graph.nodes = vec![
                sampler.clone(),
                envelope.clone(),
                amplifier.clone(),
                filter.clone(),
            ];
            graph.edges.clear();
            connect(
                &mut batch,
                graph,
                endpoint(sampler.id, "out"),
                endpoint(filter.id, "in"),
            );
            connect(
                &mut batch,
                graph,
                endpoint(filter.id, "out"),
                endpoint(amplifier.id, "in"),
            );
            connect(
                &mut batch,
                graph,
                endpoint(envelope.id, "out"),
                endpoint(amplifier.id, "cv"),
            );
            graph.output = Some(endpoint(amplifier.id, "out"));
        }
        TemplateRuntimeHost::DualEnvelope { .. } => {
            let second = GraphNode {
                id: batch.allocate().unwrap(),
                description: "Second explicit native host Amplifier".into(),
                definition: amplifier.definition.clone(),
            };
            selected_second_amp = Some(second.id);
            graph.nodes = vec![sampler.clone(), amplifier.clone(), second.clone()];
            graph.edges.clear();
            connect(
                &mut batch,
                graph,
                endpoint(sampler.id, "out"),
                endpoint(amplifier.id, "in"),
            );
            connect(
                &mut batch,
                graph,
                endpoint(amplifier.id, "out"),
                endpoint(second.id, "in"),
            );
            graph.output = Some(endpoint(second.id, "out"));
        }
    }
    let instrument = instance.id;
    let patch = graph.id;
    let channel = instance.channel.inserts.id;
    data.editor.layouts.clear();
    data.editor.note_lanes.clear();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let prepared = owner
        .prepare(before.revision().expected(), data, before.assets().clone())
        .unwrap();
    let committed = owner.commit(prepared).unwrap();
    assert_eq!(
        committed.snapshot().document().data().seed,
        Some(ProjectSeed::new(42))
    );
    assert_eq!(registry.registered_count().get(), 1);
    NativeTemplateHost {
        registry,
        owner,
        instrument,
        patch,
        channel,
        sampler: selected_sampler,
        amplifier: selected_amp,
        second_amplifier: selected_second_amp,
        filter: selected_filter,
    }
}

fn voice_package() -> Arc<perty_project::format::package::ValidatedPackage> {
    use perty_project::{
        assets::{
            CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate,
        },
        sampling::{SampleAsset, SampleOrigin, SampleSource, SamplingData},
    };
    let (mut data, mut assets) = owned_patch_cases::fixture();
    let mut stimulus = Vec::with_capacity(4096);
    for frame in 0_u16..4096 {
        let phase = std::f32::consts::TAU * f32::from(frame) / 44_100.0;
        stimulus.push(0.125 * (100.0 * phase).sin() + 0.125 * (1800.0 * phase).sin());
    }
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(4096).unwrap(),
                ),
                &stimulus,
            )
            .unwrap(),
        )
        .unwrap();
    let old = &data.sampling.samples()[0];
    let sample = SampleAsset::new(
        old.id(),
        "Explicit native two-tone host stimulus".into(),
        "4096 mono frames at 44100 Hz; equal 100/1800 Hz components".into(),
        pcm,
        old.defaults(),
        SampleSource::new(SampleOrigin::Generated {}, None),
    );
    data.sampling = SamplingData::new(vec![sample], data.sampling.maps().to_vec()).unwrap();
    let source = owned_patch_cases::capture(data, assets);
    preset_probe::positive_control_package_from(&source)
}
