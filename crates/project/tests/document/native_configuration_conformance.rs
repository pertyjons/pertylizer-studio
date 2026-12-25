use super::*;
use perty_project::authoring::{
    copy::{
        CopyPolicies, DefaultTuningCopy, EditorProjectIntentCopy, MasterBusCopy,
        RootProjectIntentCopy, TransportClockCopy,
    },
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
};
fn definitions() -> Vec<NodeDefinition> {
    native_configurations::cases()
        .into_iter()
        .map(|(kind, body)| {
            let value = Value::Object([(kind.to_owned(), body)].into_iter().collect());
            serde_json::from_str(&value.to_string()).unwrap()
        })
        .collect()
}
fn is_native(definition: &NodeDefinition) -> bool {
    match definition {
        NodeDefinition::Script(_)
        | NodeDefinition::Oscillator(_)
        | NodeDefinition::Amplifier(_)
        | NodeDefinition::Sampler(_)
        | NodeDefinition::ModMatrix(_) => false,
        NodeDefinition::AudioInput(_)
        | NodeDefinition::Chorus(_)
        | NodeDefinition::Compressor(_)
        | NodeDefinition::Delay(_)
        | NodeDefinition::Waveshaper(_)
        | NodeDefinition::Phaser(_)
        | NodeDefinition::Univibe(_)
        | NodeDefinition::Flanger(_)
        | NodeDefinition::EnsembleChorus(_)
        | NodeDefinition::TransientShaper(_)
        | NodeDefinition::CrossoverSplitter(_)
        | NodeDefinition::FrequencyShifter(_)
        | NodeDefinition::ModalResonator(_)
        | NodeDefinition::BbdDelay(_)
        | NodeDefinition::ReverseGateReverb(_)
        | NodeDefinition::GranularFx(_)
        | NodeDefinition::ShimmerReverb(_)
        | NodeDefinition::Vocoder(_)
        | NodeDefinition::SubOscillator(_)
        | NodeDefinition::AdditiveOsc(_)
        | NodeDefinition::AmFormant(_)
        | NodeDefinition::MechanicalNoise(_)
        | NodeDefinition::RingMod(_)
        | NodeDefinition::LadderFilter(_)
        | NodeDefinition::FormantFilter(_)
        | NodeDefinition::BodyResonance(_)
        | NodeDefinition::EnvelopeFollower(_)
        | NodeDefinition::DriftGenerator(_)
        | NodeDefinition::BeatDetector(_)
        | NodeDefinition::ChaoticOsc(_)
        | NodeDefinition::Convolver(_)
        | NodeDefinition::Euclidean(_)
        | NodeDefinition::Fof(_)
        | NodeDefinition::Fooglers(_)
        | NodeDefinition::FractalOsc(_)
        | NodeDefinition::GranularOsc(_)
        | NodeDefinition::KeyboardPanner(_)
        | NodeDefinition::KineticModulator(_)
        | NodeDefinition::LaSynth(_)
        | NodeDefinition::MathOscillator(_)
        | NodeDefinition::PadSynth(_)
        | NodeDefinition::PhaseVocoder(_)
        | NodeDefinition::PitchTracker(_)
        | NodeDefinition::RandomGates(_)
        | NodeDefinition::SidOscillator(_)
        | NodeDefinition::SpatialPanner(_)
        | NodeDefinition::SpectralBlur(_)
        | NodeDefinition::TuringMachine(_)
        | NodeDefinition::VectorMixer(_)
        | NodeDefinition::VocalTract(_)
        | NodeDefinition::VoiceSynth(_)
        | NodeDefinition::MidSide(_)
        | NodeDefinition::TiltEq(_)
        | NodeDefinition::Distortion(_)
        | NodeDefinition::Envelope(_)
        | NodeDefinition::Eq(_)
        | NodeDefinition::Filter(_)
        | NodeDefinition::Lfo(_)
        | NodeDefinition::Limiter(_)
        | NodeDefinition::Mixer(_)
        | NodeDefinition::Mseg(_)
        | NodeDefinition::Noise(_)
        | NodeDefinition::Reverb(_)
        | NodeDefinition::StereoOutput(_)
        | NodeDefinition::LevelMeter(_)
        | NodeDefinition::Oscilloscope(_)
        | NodeDefinition::SignalMonitor(_)
        | NodeDefinition::SpectrumAnalyzer(_)
        | NodeDefinition::WavetableOscillator(_) => true,
    }
}
fn append(
    graph: &mut GraphDefinition,
    order: Option<&mut Vec<NodeId>>,
    batch: &mut AllocationBatch,
    definitions: &[NodeDefinition],
) {
    let mut added = Vec::new();
    for (i, definition) in definitions.iter().enumerate() {
        let id = mint(batch);
        added.push(id);
        graph.nodes.push(GraphNode {
            id,
            description: format!("Reference-free authored configuration {i}"),
            definition: definition.clone(),
        });
    }
    if let Some(order) = order {
        order.extend(added);
    }
}
fn fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets) = complete_copy_conformance::all_fixture();
    enrich(candidate, assets)
}
pub(super) fn enrich(
    mut candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> (ProjectCandidate, CanonicalAssets) {
    let definitions = definitions();
    assert_eq!(definitions.len(), 69);
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    append(
        &mut candidate.instruments[0].patch.graph,
        None,
        &mut batch,
        &definitions,
    );
    let channel = &mut candidate.instruments[0].channel;
    append(
        &mut channel.inserts,
        Some(&mut channel.insert_order),
        &mut batch,
        &definitions,
    );
    append(
        &mut candidate.master.effects,
        Some(&mut candidate.master.effect_order),
        &mut batch,
        &definitions,
    );
    let bus = &mut candidate.returns[0];
    append(
        &mut bus.effects,
        Some(&mut bus.effect_order),
        &mut batch,
        &definitions,
    );
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(8))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |b| {
            b.fill(token);
            Ok(())
        })
        .unwrap()
}
fn graphs(data: &ProjectCandidate) -> [&GraphDefinition; 4] {
    [
        &data.instruments[0].patch.graph,
        &data.instruments[0].channel.inserts,
        &data.master.effects,
        &data.returns[0].effects,
    ]
}
#[test]
fn all_reference_free_configs_duplicate_in_each_captured_dsp_role() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 1, candidate, assets);
    let source = owner.snapshot();
    let mut copy = registry
        .copy_independent_with(
            source.clone(),
            &[],
            complete_copy_conformance::limits(),
            |b| {
                b.fill(42);
                Ok(())
            },
            |b| {
                b.fill(2);
                Ok(())
            },
        )
        .unwrap();
    let current = copy.snapshot();
    let source_data = source.document().data();
    let copied_data = current.document().data();
    assert_ne!(
        copied_data.allocation.namespace(),
        source_data.allocation.namespace()
    );
    let source_census = source.document().identity_table().unwrap();
    let source_count = source_census
        .owned_closure(complete_copy_conformance::all_roots(source_data))
        .unwrap()
        .entities()
        .count();
    assert_eq!(
        copied_data.allocation.high_water().as_u64(),
        u64::try_from(source_count).unwrap() + 4
    );
    for (old, new) in graphs(source_data).into_iter().zip(graphs(copied_data)) {
        let old_values: Vec<_> = old
            .nodes
            .iter()
            .filter(|n| is_native(&n.definition))
            .map(|n| (&n.description, &n.definition))
            .collect();
        let new_values: Vec<_> = new
            .nodes
            .iter()
            .filter(|n| is_native(&n.definition))
            .map(|n| (&n.description, &n.definition))
            .collect();
        assert_eq!(old_values.len(), 69);
        assert_eq!(new_values, old_values);
        assert_eq!(
            serde_json::to_vec(&new_values).unwrap(),
            serde_json::to_vec(&old_values).unwrap()
        );
    }
    // Equal re-preparation is a no-op even with all new configuration kinds.
    let no_op = copy
        .prepare(
            current.revision().expected(),
            current.document().candidate(),
            current.assets().clone(),
        )
        .unwrap();
    assert_eq!(
        copy.commit(no_op).unwrap().effect(),
        SnapshotEffect::Unchanged
    );
    assert!(owner.is_current(&source));
}
#[test]
fn aggregate_import_remaps_each_native_node_and_preserves_exact_config_values() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let owner = open(&mut registry, 1, candidate, assets);
    let source = owner.snapshot();
    let (candidate, assets) =
        fixture_with_allocation(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut destination = open(&mut registry, 2, candidate, assets);
    let plan = destination
        .plan_copy_identities(
            source.clone(),
            complete_copy_conformance::all_roots(source.document().data()),
        )
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    for instrument in &source.document().data().instruments {
        if matches!(
            instrument.performance.tuning,
            TuningSelection::ProjectDefault {}
        ) {
            bindings
                .bind_default_tuning(instrument.id, DefaultTuningCopy::FollowDestinationDefault)
                .unwrap();
        }
    }
    let prepared = destination
        .prepare_copy(
            &plan,
            &bindings,
            CopyPolicies {
                project: RootProjectIntentCopy::CopySource,
                master: MasterBusCopy::ReplaceSelectedSource,
                clock: TransportClockCopy::CopySource,
                editor: EditorProjectIntentCopy::CopySource,
            },
            complete_copy_conformance::limits(),
        )
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let copied = publication.snapshot().document();
    let census = copied.identity_table().unwrap();
    for old in graphs(source.document().data()) {
        let graph_id = plan
            .remap_owned(&plan.qualify_owned(old.id).unwrap())
            .unwrap();
        let new = copied
            .data()
            .instruments
            .iter()
            .flat_map(|i| [&i.patch.graph, &i.channel.inserts])
            .chain([&copied.data().master.effects])
            .chain(copied.data().returns.iter().map(|b| &b.effects))
            .find(|g| g.id == graph_id)
            .unwrap();
        for source_node in old.nodes.iter().filter(|n| is_native(&n.definition)) {
            let node_id = plan
                .remap_owned(&plan.qualify_owned(source_node.id).unwrap())
                .unwrap();
            let target = new.nodes.iter().find(|n| n.id == node_id).unwrap();
            assert_eq!(
                serde_json::to_vec(&target.definition).unwrap(),
                serde_json::to_vec(&source_node.definition).unwrap()
            );
            census
                .require_owner(node_id, EntityOwner::Entity(EntityIdentity::of(graph_id)))
                .unwrap();
        }
    }
    assert!(owner.is_current(&source));
}
#[test]
fn every_new_kind_keeps_retained_script_floors_when_a_script_node_is_restored() {
    use perty_project::scripts::{ScriptDefinition, ScriptParameterHistory};
    for definition in definitions() {
        let (candidate, assets, node) = saved_script_fixture();
        let mut registry = registry();
        let mut owner = open(&mut registry, 1, candidate, assets);
        let original = owner.snapshot();
        let script = script_definition(original.document().data(), node);
        let mut changed = original.document().candidate();
        changed.instruments[0]
            .patch
            .graph
            .nodes
            .iter_mut()
            .find(|n| n.id == node)
            .unwrap()
            .definition = definition;
        let prepared = owner
            .prepare(
                original.revision().expected(),
                changed,
                original.assets().clone(),
            )
            .unwrap();
        let interim = owner.commit(prepared).unwrap().snapshot().clone();
        assert_eq!(
            interim.document().data().allocation,
            original.document().data().allocation
        );
        let mut restored = original.document().candidate();
        replace_script(
            &mut restored,
            node,
            ScriptDefinition::new(
                script.domain(),
                script.source().clone(),
                script.state(),
                perty_project::script_parameters::ScriptParameterState::new(
                    ScriptParameterHistory::empty(),
                    Vec::new(),
                )
                .unwrap(),
                perty_project::script_bindings::ScriptBindingTable::empty(),
            ),
        );
        let prepared = owner
            .prepare(
                interim.revision().expected(),
                restored,
                original.assets().clone(),
            )
            .unwrap();
        let publication = owner.commit(prepared).unwrap();
        assert_eq!(
            script_definition(publication.snapshot().document().data(), node).parameters(),
            script.parameters()
        );
        assert_eq!(
            publication.snapshot().document().data().allocation,
            original.document().data().allocation
        );
    }
}
