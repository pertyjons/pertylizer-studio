//! Saved script fixtures and rendering.
use super::*;

pub(super) struct Fixture {
    pub(super) document: ProjectDocument,
    assets: CanonicalAssets,
    pub(super) graph: GraphId,
}
pub(super) fn fixture_with<T>(
    make: impl FnOnce(&mut AllocationBatch) -> (GraphDefinition, T),
) -> (Fixture, T) {
    let (mut candidate, assets) = super::super::fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let (graph, result) = make(&mut batch);
    let id = graph.id;
    let template = &candidate.instruments[0];
    let instrument = InstrumentInstance {
        id: mint(&mut batch),
        name: "Graph oracle fixture".to_owned(),
        description: "Global graph-content oracle only".to_owned(),
        category: template.category,
        color: template.color,
        performance: template.performance.clone(),
        trim: template.trim,
        patch: PatchDefinition {
            id: mint(&mut batch),
            metadata: template.patch.metadata.clone(),
            graph,
            output_trim: template.patch.output_trim,
        },
        channel: ChannelStrip {
            id: mint(&mut batch),
            mix: template.channel.mix.clone(),
            inserts: GraphDefinition {
                id: mint(&mut batch),
                nodes: vec![],
                edges: vec![],
                output: None,
            },
            insert_order: vec![],
        },
    };
    candidate.instruments.push(instrument);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (
        Fixture {
            document: candidate.validate(&assets).unwrap(),
            assets,
            graph: id,
        },
        result,
    )
}
pub(super) fn definition(
    batch: &mut AllocationBatch,
    domain: ScriptDomain,
    text: &str,
    keys: &[&str],
    values: &[(u16, f32)],
    rows: Vec<ScriptBinding>,
) -> ScriptDefinition {
    let history = ScriptParameterHistory::empty()
        .reserve(keys.iter().map(|name| key(name)))
        .unwrap();
    ScriptDefinition::new(
        domain,
        text.to_owned().into(),
        mint(batch),
        ScriptParameterState::new(
            history,
            values
                .iter()
                .map(|&(id, value)| ScriptStoredValue {
                    id: ScriptParameterId::new(id),
                    value: ScriptKnobValue::try_from(value).unwrap(),
                })
                .collect(),
        )
        .unwrap(),
        ScriptBindingTable::new(rows).unwrap(),
    )
}
pub(super) fn row(alias: &str, target: ScriptBindingTarget) -> ScriptBinding {
    ScriptBinding {
        selector: ScriptModuleSelector::new(key(alias), ScriptModuleInstance::new(1), key("out"))
            .unwrap(),
        target,
    }
}
pub(super) fn node(id: NodeId, definition: ScriptDefinition) -> GraphNode {
    GraphNode {
        id,
        description: "Same display label".to_owned(),
        definition: NodeDefinition::Script(definition),
    }
}
pub(super) fn parameter(target: NodeId, read: ModulationParameterLayer) -> ScriptBindingTarget {
    ScriptBindingTarget::Parameter {
        address: ScriptParameterAddress::Script {
            node: target,
            parameter: ScriptParameterId::new(1),
        },
        layer: read,
        representation: ScriptParameterRepresentation::Physical,
    }
}
pub(super) fn full_fixture() -> (Fixture, (NodeId, NodeId, NodeId)) {
    fixture_with(|batch| {
        let graph = mint(batch);
        let control = mint(batch);
        let audio = mint(batch);
        let sink = mint(batch);
        let controls = definition(
            batch,
            ScriptDomain::Control,
            "param knob = 0.125 [0, 1]\nout = knob",
            &["retired", "knob"],
            &[(0, -42.5), (1, 0.375)],
            vec![],
        );
        let audio_source = definition(
            batch,
            ScriptDomain::AudioStereo,
            "out.left = accum(0.0009765625)\nout.right = -accum(0.0009765625)",
            &[],
            &[],
            vec![],
        );
        let sink_definition = definition(
            batch,
            ScriptDomain::AudioStereo,
            "src c = pulse.out\nsrc l = left.out\nsrc r = right.out\nsrc p = knob.out\nsrc k = offset.out\nsrc unused = ghost.out\nout.left = l + c + p + k\nout.right = r - c - p - k",
            &[],
            &[],
            vec![
                row(
                    "pulse",
                    ScriptBindingTarget::Signal {
                        node: control,
                        port: port("out"),
                    },
                ),
                row(
                    "left",
                    ScriptBindingTarget::AudioSignal {
                        node: audio,
                        port: port("out"),
                        layout: ScriptAudioLayout::Stereo,
                        channel: ScriptAudioChannel::Left,
                    },
                ),
                row(
                    "right",
                    ScriptBindingTarget::AudioSignal {
                        node: audio,
                        port: port("out"),
                        layout: ScriptAudioLayout::Stereo,
                        channel: ScriptAudioChannel::Right,
                    },
                ),
                row("knob", parameter(control, ModulationParameterLayer::Base)),
                row(
                    "offset",
                    ScriptBindingTarget::Constant(ScriptBindingConstant::try_from(0.125).unwrap()),
                ),
            ],
        );
        (
            GraphDefinition {
                id: graph,
                nodes: vec![
                    node(sink, sink_definition),
                    node(audio, audio_source),
                    node(control, controls),
                ],
                edges: vec![],
                output: Some(GraphEndpoint {
                    node: sink,
                    port: port("out"),
                }),
            },
            (control, audio, sink),
        )
    })
}
pub(super) fn single(domain: ScriptDomain, source: &str) -> (Fixture, NodeId) {
    fixture_with(|batch| {
        let graph = mint(batch);
        let id = mint(batch);
        let value = definition(batch, domain, source, &[], &[], vec![]);
        (
            GraphDefinition {
                id: graph,
                nodes: vec![node(id, value)],
                edges: vec![],
                output: Some(GraphEndpoint {
                    node: id,
                    port: port("out"),
                }),
            },
            id,
        )
    })
}
pub(super) fn profile(rate: f32, layout: ChannelLayout) -> HostProfile {
    HostProfile::harness(
        perty_engine::quantities::SampleRate::new(rate).unwrap(),
        FrameCount::new(512),
        layout,
    )
    .unwrap()
}
pub(super) fn graph_mut(candidate: &mut ProjectCandidate, id: GraphId) -> &mut GraphDefinition {
    &mut candidate
        .instruments
        .iter_mut()
        .find(|instance| instance.patch.graph.id == id)
        .unwrap()
        .patch
        .graph
}
pub(super) fn change_script(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    id: NodeId,
    edit: impl FnOnce(&ScriptDefinition) -> ScriptDefinition,
) {
    let entry = graph_mut(candidate, graph)
        .nodes
        .iter_mut()
        .find(|node| node.id == id)
        .unwrap();
    let NodeDefinition::Script(old) = &entry.definition else {
        panic!("Script fixture")
    };
    entry.definition = NodeDefinition::Script(edit(old));
}
pub(super) fn reload(fixture: &Fixture, candidate: ProjectCandidate) -> ProjectDocument {
    let validated = candidate.validate(&fixture.assets).unwrap();
    serde_json::from_slice::<ProjectCandidate>(&serde_json::to_vec(&validated).unwrap())
        .unwrap()
        .validate(&fixture.assets)
        .unwrap()
}
pub(super) fn render(plan: &CompiledPlan, blocks: &[usize]) -> Vec<u32> {
    use perty_engine::{
        render::{AudioBlockMut, Renderer, TimedEvents},
        stream::StreamControl,
        time::{PlanPosition, SampleTime, StreamAnchor},
    };
    let (_, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let layout = plan.channel_layout();
    let mut actual = Vec::new();
    for &frames in blocks {
        let mut samples = vec![0.0; frames * layout.channels()];
        renderer
            .render(
                AudioBlockMut::new(&mut samples, frames, layout).unwrap(),
                TimedEvents::EMPTY,
            )
            .unwrap();
        actual.extend(samples.into_iter().map(f32::to_bits));
    }
    actual
}
pub(super) fn partitions(plan: &CompiledPlan, expected: &[u32]) {
    for blocks in [vec![256], vec![7, 59, 1, 128, 61], vec![1; 256]] {
        assert_eq!(render(plan, &blocks), expected);
    }
}

pub(super) fn render_events(
    plan: &CompiledPlan,
    events: &[perty_engine::schedule::PlanEvent],
    blocks: &[usize],
) -> Vec<u32> {
    use perty_engine::{
        publish::PublicationArbiter,
        render::AudioBlockMut,
        schedule::{AdmittedCompiledStream, CompiledEventScheduler},
        stream::StreamControl,
        time::{PlanPosition, SampleTime, StreamAnchor},
    };
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let admitted = AdmittedCompiledStream::admit(plan, events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &admitted).unwrap();
    let mut arbiter =
        PublicationArbiter::prepare(&profile(plan.sample_rate().as_f32(), plan.channel_layout()))
            .unwrap();
    let mut output = Vec::new();
    for &frames in blocks {
        let mut samples = vec![0.0; frames * plan.channel_layout().channels()];
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(&mut samples, frames, plan.channel_layout()).unwrap(),
            )
            .unwrap();
        output.extend(samples.into_iter().map(f32::to_bits));
    }
    output
}
