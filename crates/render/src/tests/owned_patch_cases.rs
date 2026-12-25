//! Actual authored patch -> captured source -> exact admission -> rendered audio.
pub(crate) mod application;
mod binding_storage;
use super::*;
use owned_patch::{MixPolicy, NativeLimits, SourcePassCount};
use perty_core::DeviceSampleRate;
use perty_engine::{
    logical::{DerivedNodeRole, LogicalNodeIdentity, ProjectNamespace as CoreNamespace},
    quantities::{EdgeCount, NodeCount, SamplerSelectionWork, SamplerZoneCount},
    sample::selection::SelectionLimits,
    schedule::exact::notes::{ExactNoteBuildLimits, ExactNoteEventCount},
    tempo::projection::{ProjectionInputCount, ProjectionLimits, ProjectionWork},
};
use perty_project::{
    assets::{CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate},
    authoring::AllocationBatch,
    automation::SongTick,
    document::{InstrumentInstance, ProjectCandidate, Track},
    graph::{GraphDefinition, GraphEdge, GraphEndpoint, GraphNode},
    identity::{ChannelId, EdgeId, GraphId, InstrumentId, NodeId, PatchId, PersistentId},
    note_clock::NoteClockSegmentCount,
    note_grid::NoteGridAnalysisLimits,
    note_sources::NoteSourceCount,
    note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    notes::{ClipTick, NoteVelocity, TickSpan},
    occurrence::{PlacementPass, TransportPass},
    placement_source::PlacementSourceRequest,
    sampling::{SampleAsset, SampleZoneSettings},
    values::PortKey,
};
use serde_json::json;
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
fn endpoint(node: NodeId, port: &str) -> GraphEndpoint {
    GraphEndpoint {
        node,
        port: PortKey::try_from(port.to_owned()).unwrap(),
    }
}
pub(crate) fn fixture() -> (ProjectCandidate, perty_project::assets::CanonicalAssets) {
    let (mut data, mut assets) = sample_map_fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let sampler = data.master.effects.nodes.remove(0);
    data.master.effects.output = None;
    data.master.effect_order.clear();
    let envelope=GraphNode{id:mint(&mut batch),description:"Same displayed name".into(),definition:serde_json::from_value(json!({"envelope":{"attack":0.0,"decay":0.0,"sustain":1.0,"release":0.0,"time_scale":1.0,"attack_curve":0.0,"decay_curve":0.0,"release_curve":0.0,"velocity_sensitivity":0.0}})).unwrap()};
    let amp = GraphNode {
        id: mint(&mut batch),
        description: "Same displayed name".into(),
        definition: serde_json::from_value(
            json!({"amplifier":{"level":1.0,"pan":0.0,"cv_bipolar":false}}),
        )
        .unwrap(),
    };
    let graph = GraphDefinition {
        id: mint(&mut batch),
        nodes: vec![sampler.clone(), envelope.clone(), amp.clone()],
        edges: vec![
            GraphEdge {
                id: mint::<EdgeId>(&mut batch),
                from: endpoint(sampler.id, "out"),
                to: endpoint(amp.id, "in"),
            },
            GraphEdge {
                id: mint::<EdgeId>(&mut batch),
                from: endpoint(envelope.id, "out"),
                to: endpoint(amp.id, "cv"),
            },
        ],
        output: Some(endpoint(amp.id, "out")),
    };
    let instance:InstrumentInstance=serde_json::from_value(json!({
        "id":mint::<InstrumentId>(&mut batch),"name":"Same displayed name","description":"Actually rendered owned patch","category":"keys","color":null,
        "performance":{"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,"allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null},
        "trim":1.0,"patch":{"id":mint::<PatchId>(&mut batch),"metadata":{"name":"Owned sampler","version":"1","description":null,"notes":null,"author":null,"color":null,"tags":[]},"graph":graph,"output_trim":1.0},
        "channel":{"id":mint::<ChannelId>(&mut batch),"mix":{"volume":1.0,"pan":0.0,"mute":false},"inserts":{"id":mint::<GraphId>(&mut batch),"nodes":[],"edges":[],"output":null},"insert_order":[]}
    })).unwrap();
    for layout in &mut data.editor.layouts {
        if layout.scope.graph() == Some(data.master.effects.id) {
            layout.scope = perty_project::editor::EditorLayoutScope::Graph {
                graph: instance.patch.graph.id,
            };
        }
    }
    data.editor.focused_instrument = Some(instance.id);
    let Track::Instrument(track) = &mut data.tracks[0] else {
        panic!("instrument track")
    };
    track.instrument = Some(instance.id);
    data.instruments.push(instance);
    data.patterns[0].notes[0].pitch = MidiNote::A4;
    data.patterns[0].notes[0].start = ClipTick::new(0);
    data.patterns[0].notes[0].duration = Some(TickSpan::new(8));
    data.patterns[0].notes[0].velocity = NoteVelocity::new(perty_project::sampling::UnitValue::MAX);
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(4096).unwrap(),
                ),
                &vec![0.25; 4096],
            )
            .unwrap(),
        )
        .unwrap();
    let sample = &data.sampling.samples()[0];
    let replacement = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        pcm,
        sample.defaults(),
        sample.source().clone(),
    );
    let map = &data.sampling.maps()[0];
    let zone = map.zones()[0];
    let settings = zone.settings();
    let settings = SampleZoneSettings::new(
        settings.keys(),
        settings.velocities(),
        settings.root_key(),
        settings.fine_tune(),
        SampleRegion::new(SampleFrame::new(0), SampleFrame::new(4096)).unwrap(),
        None,
        settings.gain(),
    )
    .unwrap();
    data.sampling = SamplingData::new(
        vec![replacement],
        vec![
            SampleMap::new(
                map.id(),
                map.name().into(),
                map.selection(),
                vec![SampleZone::new(zone.id(), zone.sample(), settings)],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let _validated = data.clone().validate(&assets).unwrap();
    (data, assets)
}
pub(crate) fn capture(
    data: ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> ProjectSnapshot {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    registry
        .open_with(data, assets, |bytes| {
            bytes.fill(179);
            Ok(())
        })
        .unwrap()
        .snapshot()
}
pub(crate) fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(44_100.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
    .with_sampler_selection(
        SelectionLimits::new(
            SamplerZoneCount::measured(64),
            SamplerSelectionWork::measured(100_000_000),
            PreparedBytes::measured(1_000_000),
            PreparedBytes::measured(8_000_000),
        )
        .unwrap(),
    )
}
pub(crate) fn limits() -> NativeLimits {
    NativeLimits {
        passes: SourcePassCount::new(8),
        graph_nodes: NodeCount::measured(64),
        graph_edges: EdgeCount::measured(128),
        source: NoteTransformLimits {
            graph: NoteGridAnalysisLimits {
                nodes: 32.try_into().unwrap(),
                edges: 64.try_into().unwrap(),
            },
            sources: NoteSourceCount::new(1000),
            material: NoteMaterialCount::new(4096),
            work: NoteTransformWork::new(1_000_000),
        },
        clock: NoteClockSegmentCount::new(32),
        projection: ProjectionLimits {
            inputs: ProjectionInputCount::new(1000),
            work: ProjectionWork::new(1_000_000),
        },
        notes: ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(2000),
            work: ProjectionWork::new(4_000_000),
        },
        pcm: PreparedBytes::measured(32_768),
        pcm_profile: sampler_core_bridge::preparation_profile(profile()).unwrap(),
    }
}
pub(crate) fn requests(snapshot: &ProjectSnapshot) -> Vec<PlacementSourceRequest> {
    snapshot
        .document()
        .data()
        .placements
        .iter()
        .filter_map(|placement| match placement {
            perty_project::timeline::Placement::Pattern(placed) => {
                Some(PlacementSourceRequest::new(
                    placed.id,
                    PlacementPass::new(0),
                    TransportPass::new(0),
                    SongTick::new(1000),
                ))
            }
            _ => None,
        })
        .collect()
}
pub(crate) fn compile(snapshot: &ProjectSnapshot, policy: MixPolicy) -> owned_patch::NativeProgram {
    let requests = requests(snapshot);
    let quote =
        owned_patch::NativeProgram::binding_table_quote(snapshot, &requests, limits(), policy)
            .unwrap();
    let program = owned_patch::compile(snapshot, &requests, profile(), limits(), policy).unwrap();
    assert_eq!(
        quote.heap_bytes().unwrap(),
        program.binding_heap_bytes().unwrap()
    );
    program
}
pub(crate) fn render(program: &owned_patch::NativeProgram, frames: usize) -> Vec<f32> {
    render_at(program, frames, profile())
}
pub(crate) fn render_at(
    program: &owned_patch::NativeProgram,
    frames: usize,
    host: HostProfile,
) -> Vec<f32> {
    render_partitioned(program, frames, host, &[256])
}

pub(crate) fn render_partitioned(
    program: &owned_patch::NativeProgram,
    frames: usize,
    host: HostProfile,
    partitions: &[usize],
) -> Vec<f32> {
    render_partitioned_input(program, frames, host, partitions, None)
}

pub(crate) fn render_partitioned_input(
    program: &owned_patch::NativeProgram,
    frames: usize,
    host: HostProfile,
    partitions: &[usize],
    input: Option<&[f32]>,
) -> Vec<f32> {
    let mut consumed = 0;
    assert_eq!(
        program.plan().sample_rate(),
        host.capabilities().sample_rate()
    );
    let (mut control, mut renderer) = StreamControl::open_shared(
        std::sync::Arc::clone(program.shared_plan()),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler =
        CompiledEventScheduler::prepare_exact(&mut control, program.notes().stream()).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&host).unwrap();
    let mut samples = vec![0.0; frames * 2];
    let mut remaining = samples.as_mut_slice();
    for &size in partitions.iter().cycle() {
        assert!(size > 0);
        if remaining.is_empty() {
            break;
        }
        let count = size.min(remaining.len() / 2);
        let (slice, rest) = remaining.split_at_mut(count * 2);
        remaining = rest;
        let block = AudioBlockMut::new(slice, count, ChannelLayout::Stereo).unwrap();
        let block = if let Some(input) = input {
            block
                .with_input(&input[consumed..consumed + count * 2])
                .unwrap()
        } else {
            block
        };
        consumed += count * 2;
        let allocations = allocation_counter::measure(|| {
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap()
        });
        assert_eq!(
            allocations.count_total, 0,
            "actual captured patch callback allocated"
        );
    }
    samples.split_off(QUANTUM_FRAMES as usize * 2)
}
#[test]
fn actual_owned_nodes_edges_and_source_reach_audio_with_full_identity_and_no_callback_allocation() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    let audio = render(&program, 256);
    assert!(audio.iter().any(|sample| *sample > 0.1));
    assert_eq!(program.contexts().len(), 1);
    assert_eq!(program.contexts()[0].revision(), snapshot.revision());
    assert_eq!(
        program.contexts()[0].capture().revision(),
        snapshot.revision()
    );
    assert_eq!(program.contexts()[0].request(), requests(&snapshot)[0]);
    let instance = &snapshot.document().data().instruments[0];
    assert_eq!(program.authored().len(), instance.patch.graph.nodes.len());
    for node in &instance.patch.graph.nodes {
        let id = program.authored()[&node.id];
        let lowered = program
            .lowered_nodes()
            .iter()
            .find(|node| node.id() == id)
            .unwrap();
        assert_eq!(
            lowered.logical_identity(),
            Some(
                LogicalNodeIdentity::new(
                    CoreNamespace::from_bytes(
                        *snapshot.document().data().allocation.namespace().as_bytes()
                    ),
                    node.id.as_u64()
                )
                .unwrap()
            )
        );
        assert!(
            program
                .plan()
                .node_timings()
                .iter()
                .any(|(compiled, _)| *compiled == id)
        );
    }
    for (identity, address) in program.derived() {
        assert_eq!(
            program
                .lowered_nodes()
                .iter()
                .find(|node| node.id() == *address)
                .unwrap()
                .derived_identity(),
            Some(*identity)
        );
    }
    assert!(program.derived().keys().any(|identity|matches!(identity.role(),DerivedNodeRole::InstrumentVelocity{owner} if owner.ordinal()==instance.id.as_u64())));
    assert!(
        program
            .dispositions()
            .contains(&owned_patch::Disposition::UnqualifiedWholePerformance)
    );
    let payloads = program.notes().projection().dispositions();
    for value in payloads {
        if let perty_engine::tempo::projection::IntervalProjectionDisposition::Interval(note) =
            value
        {
            assert!(note.payload().voice_filter().is_none());
            let _source = note.payload().source();
        }
    }
    let mut changed = snapshot.document().candidate();
    let env = changed.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|node| matches!(node.definition, NodeDefinition::Envelope(_)))
        .unwrap();
    let NodeDefinition::Envelope(env) = &mut env.definition else {
        unreachable!()
    };
    env.sustain = perty_project::sampling::UnitValue::try_from(0.0).unwrap();
    let quiet = capture(changed, snapshot.assets().clone());
    let quiet = compile(&quiet, MixPolicy::FloatHeadroom);
    assert!(
        render(&quiet, 256).iter().all(|sample| *sample == 0.0),
        "a synthetic fixture envelope would ignore the saved sustain"
    );
}
#[test]
fn mapped_velocity_is_independent_of_sampler_velocity_and_saturation_is_an_explicit_request() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let original = compile(&snapshot, MixPolicy::FloatHeadroom);
    let reference = render(&original, 256);
    let mut changed = snapshot.document().candidate();
    changed.patterns[0].notes[0].velocity =
        NoteVelocity::new(perty_project::sampling::UnitValue::try_from(0.5).unwrap());
    let half = capture(changed, snapshot.assets().clone());
    let half = compile(&half, MixPolicy::FloatHeadroom);
    let half = render(&half, 256);
    assert_eq!(
        half[0],
        reference[0] * 0.25,
        "sampler and independent instance velocity each contribute half"
    );
    let parity = compile(&snapshot, MixPolicy::V1Saturation);
    assert_eq!(render(&parity, 256), reference);
    assert!(
        parity
            .derived()
            .keys()
            .any(|id| matches!(id.role(), DerivedNodeRole::ChannelLimiter { .. }))
    );
    assert!(
        parity
            .derived()
            .keys()
            .any(|id| matches!(id.role(), DerivedNodeRole::MasterLimiter { .. }))
    );
    assert!(!original.derived().keys().any(|id| matches!(
        id.role(),
        DerivedNodeRole::ChannelLimiter { .. } | DerivedNodeRole::MasterLimiter { .. }
    )));
}
#[test]
fn explicit_voice_filter_dispositions_keep_source_bodies_and_do_not_mint_note_edges() {
    let (mut data, assets) = fixture();
    data.instruments[0].performance.key_range = perty_project::sampling::KeyRange::new(
        MidiNote::new(0).unwrap(),
        MidiNote::new(60).unwrap(),
    )
    .unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    assert!(program.notes().stream().events().is_empty());
    assert!(program.notes().projection().dispositions().iter().any(|value|matches!(value,perty_engine::tempo::projection::IntervalProjectionDisposition::Omitted(intent) if intent.voice_filter()==Some(owned_patch::VoiceFilter::KeyRange))));
    assert!(render(&program, 256).iter().all(|sample| *sample == 0.0));
}

fn add_placement(data: &mut ProjectCandidate, second_track: bool) {
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let perty_project::timeline::Placement::Pattern(mut placed) = data.placements[0].clone() else {
        unreachable!()
    };
    placed.id = mint(&mut batch);
    if second_track {
        let Track::Instrument(mut track) = data.tracks[0].clone() else {
            unreachable!()
        };
        track.id = mint(&mut batch);
        placed.track = track.id;
        data.tracks.push(Track::Instrument(track));
    }
    data.placements
        .push(perty_project::timeline::Placement::Pattern(placed));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
}

#[test]
fn shared_instance_tracks_compose_distinct_exact_occurrences_and_keep_stage_identity_on_reorder() {
    let (mut data, assets) = fixture();
    add_placement(&mut data, true);
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    assert_eq!(program.contexts().len(), 2);
    assert_eq!(program.notes().references().len(), 2);
    assert_ne!(
        program.notes().references()[0],
        program.notes().references()[1]
    );
    assert_eq!(program.notes().stream().events().len(), 4);
    assert!(
        program
            .derived()
            .keys()
            .any(|id| matches!(id.role(), DerivedNodeRole::SharedInstanceTrackMix { .. }))
    );
    assert!(
        !program
            .derived()
            .keys()
            .any(|id| matches!(id.role(), DerivedNodeRole::TrackPerformanceMix { .. }))
    );
    let audio = render(&program, 256);
    let mut reordered = snapshot.document().candidate();
    reordered.tracks.reverse();
    reordered.placements.reverse();
    reordered.instruments[0].patch.graph.nodes.reverse();
    reordered.instruments[0].patch.graph.edges.reverse();
    let reordered = capture(reordered, snapshot.assets().clone());
    let reordered = compile(&reordered, MixPolicy::FloatHeadroom);
    assert_eq!(program.authored(), reordered.authored());
    assert_eq!(program.derived(), reordered.derived());
    assert_eq!(audio, render(&reordered, 256));
    let mut single = snapshot.document().candidate();
    single.placements.truncate(1);
    let single = capture(single, snapshot.assets().clone());
    let single = render(&compile(&single, MixPolicy::FloatHeadroom), 256);
    assert_eq!(audio[0], single[0] + single[0]);
    let mut differing = snapshot.document().candidate();
    let Track::Instrument(track) = &mut differing.tracks[1] else {
        unreachable!()
    };
    let owner = track.id;
    track.mix.mute = true;
    let differing = capture(differing, snapshot.assets().clone());
    assert!(
        matches!(owned_patch::compile(&differing, &requests(&differing), profile(), limits(), MixPolicy::FloatHeadroom), Err(owned_patch::Fault::Unsupported { owner: found, field: "differing shared-instance controls/sends" }) if found == perty_project::identity_table::EntityIdentity::of(owner))
    );
}

#[test]
fn combined_source_limits_refuse_two_individually_admissible_passes_and_duplicates() {
    let (mut data, assets) = fixture();
    add_placement(&mut data, false);
    let snapshot = capture(data, assets);
    let requests = requests(&snapshot);
    let policy = MixPolicy::FloatHeadroom;
    let complete = compile(&snapshot, policy);
    let one = &complete.contexts()[0];
    let material = one.source().source_intent().raw().len()
        + one.source().source_intent().ornamented().len()
        + one.source().stream_rejections().len()
        + one.source().diagnostics().len()
        + 1;
    for kind in 0..5 {
        let mut cap = limits();
        match kind {
            0 => cap.source.sources = NoteSourceCount::new(2),
            1 => cap.source.material = NoteMaterialCount::new(material),
            2 => cap.source.work = one.source().work(),
            3 => cap.projection.inputs = ProjectionInputCount::new(1),
            4 => cap.notes.events = ExactNoteEventCount::new(2),
            _ => unreachable!(),
        }
        for request in &requests {
            owned_patch::compile(&snapshot, &[*request], profile(), cap, policy).unwrap();
        }
        let failure =
            owned_patch::compile(&snapshot, &requests, profile(), cap, policy).unwrap_err();
        match kind {
            0 => assert!(matches!(failure, owned_patch::Fault::Sources { .. })),
            1 => assert!(matches!(failure, owned_patch::Fault::Material { .. })),
            2 => assert!(matches!(failure, owned_patch::Fault::Work { .. })),
            3 => assert!(matches!(failure, owned_patch::Fault::Projection(_))),
            _ => assert!(matches!(failure, owned_patch::Fault::Notes(_))),
        }
    }
    let duplicate = owned_patch::compile(
        &snapshot,
        &[requests[0], requests[0]],
        profile(),
        limits(),
        policy,
    )
    .unwrap_err();
    assert!(matches!(duplicate, owned_patch::Fault::Notes(_)));
    assert_eq!(
        render(&complete, 256)[0],
        render(&compile(&snapshot, policy), 256)[0]
    );
}

#[test]
fn actual_map_growth_uses_a_nonzero_zone_and_respects_the_unchanged_host_selector_cap() {
    use perty_core::Gain;
    use perty_project::sampling::{ZoneGain, ZoneSelection};
    let (mut data, assets) = fixture();
    let original = capture(data.clone(), assets.clone());
    let audio = render(&compile(&original, MixPolicy::FloatHeadroom), 256);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let map = &data.sampling.maps()[0];
    let first = map.zones()[0];
    let zone = first.settings();
    let make = |key, gain| {
        SampleZoneSettings::new(
            KeyRange::new(MidiNote::new(key).unwrap(), MidiNote::new(key).unwrap()).unwrap(),
            zone.velocities(),
            zone.root_key(),
            zone.fine_tune(),
            zone.region(),
            zone.loop_region(),
            gain,
        )
        .unwrap()
    };
    let zones = vec![
        SampleZone::new(first.id(), first.sample(), make(60, zone.gain())),
        SampleZone::new(
            mint(&mut batch),
            first.sample(),
            make(69, ZoneGain::try_from(Gain::new(0.5).unwrap()).unwrap()),
        ),
    ];
    data.sampling = SamplingData::new(
        data.sampling.samples().to_vec(),
        vec![
            SampleMap::new(
                map.id(),
                map.name().into(),
                ZoneSelection::FirstMatch,
                zones,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    assert_eq!(program.plan().prepared_sampler_maps()[0].zones().len(), 2);
    assert_eq!(program.plan().prepared_samples().len(), 1);
    assert_eq!(render(&program, 256)[0], audio[0] * 0.5);
    let low = profile().with_sampler_selection(
        SelectionLimits::new(
            SamplerZoneCount::measured(1),
            SamplerSelectionWork::measured(100_000_000),
            PreparedBytes::measured(1_000_000),
            PreparedBytes::measured(8_000_000),
        )
        .unwrap(),
    );
    assert!(matches!(
        owned_patch::compile(
            &snapshot,
            &requests(&snapshot),
            low,
            limits(),
            MixPolicy::FloatHeadroom
        ),
        Err(owned_patch::Fault::Preflight { .. })
    ));
    let mut cap = limits();
    cap.pcm = PreparedBytes::measured(16_383);
    assert!(matches!(
        owned_patch::compile(
            &snapshot,
            &requests(&snapshot),
            profile(),
            cap,
            MixPolicy::FloatHeadroom
        ),
        Err(owned_patch::Fault::Sampler { .. })
    ));
    assert_eq!(
        audio,
        render(&compile(&original, MixPolicy::FloatHeadroom), 256)
    );
}

#[test]
fn saved_delay_runs_through_the_owned_patch_and_projects_through_the_captured_tempo_once() {
    use perty_project::note_grid::{NoteGrid, NoteGridNode, NoteGridOutput};
    let (mut data, assets) = fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = mint(&mut batch);
    let processor = mint(&mut batch);
    data.note_graphs.push(NoteGrid {
        id: graph,
        name: "Actual saved delay".into(),
        description: String::new(),
        color: None,
        nodes: vec![NoteGridNode {
            id: processor,
            description: String::new(),
            config: serde_json::from_value(
                json!({"delay":{"version":2,"delay":10,"repeats":1,"feedback":1.0}}),
            )
            .unwrap(),
        }],
        edges: vec![],
        output: NoteGridOutput::Node(processor),
    });
    data.patterns[0].note_graph = Some(graph);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    assert_eq!(program.notes().stream().events().len(), 4);
    assert_eq!(program.notes().references().len(), 2);
    assert_ne!(
        program.notes().references()[0],
        program.notes().references()[1]
    );
    let audio = render(&program, 1024);
    let mut dry = snapshot.document().candidate();
    dry.patterns[0].note_graph = None;
    let dry = capture(dry, snapshot.assets().clone());
    let dry = render(&compile(&dry, MixPolicy::FloatHeadroom), 1024);
    assert!(audio.iter().zip(&dry).any(|(wet, dry)| *wet > *dry));
    let mut slower = snapshot.document().candidate();
    slower.transport.default_tempo = serde_json::from_value(json!(60.0)).unwrap();
    let slower = capture(slower, snapshot.assets().clone());
    let slower = compile(&slower, MixPolicy::FloatHeadroom);
    let fast_events = program.notes().stream().events();
    let slow_events = slower.notes().stream().events();
    for (fast, slow) in fast_events.iter().zip(slow_events) {
        assert!(
            slow.position()
                .as_u64()
                .abs_diff(fast.position().as_u64() * 2)
                <= 1
        );
    }
}

#[test]
fn authored_output_cables_and_sampler_oversampling_execute_within_the_edge_budget() {
    let (data, assets) = fixture();
    let original = capture(data, assets);
    let mut candidate = original.document().candidate();
    let sampler = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    for node in &mut candidate.instruments[0].patch.graph.nodes {
        if let NodeDefinition::Envelope(env) = &mut node.definition {
            env.sustain = serde_json::from_value(json!(0.0)).unwrap();
        }
    }
    candidate.instruments[0].patch.graph.output = Some(endpoint(sampler, "out"));
    let direct = capture(candidate, original.assets().clone());
    assert!(render(&compile(&direct, MixPolicy::FloatHeadroom), 256)[0] > 0.1);
    let mut candidate = original.document().candidate();
    candidate.instruments[0]
        .patch
        .graph
        .edges
        .retain(|edge| edge.from.node != sampler);
    let unplugged = capture(candidate, original.assets().clone());
    let unplugged = compile(&unplugged, MixPolicy::FloatHeadroom);
    assert!(
        unplugged
            .dispositions()
            .contains(&owned_patch::Disposition::InertNode(sampler))
    );
    assert!(render(&unplugged, 256).iter().all(|sample| *sample == 0.0));
    let mut candidate = original.document().candidate();
    candidate.instruments[0].performance.oversampling = perty_project::document::Oversampling::Two;
    let doubled = capture(candidate, original.assets().clone());
    let doubled = compile(&doubled, MixPolicy::FloatHeadroom);
    assert_eq!(
        doubled.plan().path_latencies().output(),
        FrameCount::new(23)
    );
    assert!(
        render(&doubled, 256)
            .iter()
            .any(|sample| sample.abs() > 0.1)
    );
    let mut small = limits();
    small.graph_edges = EdgeCount::measured(1);
    assert!(matches!(
        owned_patch::compile(
            &original,
            &requests(&original),
            profile(),
            small,
            MixPolicy::FloatHeadroom
        ),
        Err(owned_patch::Fault::GraphEdges { .. })
    ));
    assert!(render(&compile(&original, MixPolicy::FloatHeadroom), 256)[0] > 0.1);
}

#[test]
fn old_program_keeps_the_captured_patch_and_pcm_after_owner_commit_and_drop() {
    let (data, assets) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let mut owner = registry
        .open_with(data, assets, |bytes| {
            bytes.fill(184);
            Ok(())
        })
        .unwrap();
    let snapshot = owner.snapshot();
    let old = compile(&snapshot, MixPolicy::FloatHeadroom);
    let expected = render(&old, 256);
    let mut candidate = snapshot.document().candidate();
    candidate.master.volume = serde_json::from_value(json!(0.0)).unwrap();
    let prepared = owner
        .prepare(
            snapshot.revision().expected(),
            candidate,
            snapshot.assets().clone(),
        )
        .unwrap();
    let changed = owner.commit(prepared).unwrap().snapshot().clone();
    let new = compile(&changed, MixPolicy::FloatHeadroom);
    assert_ne!(old.contexts()[0].revision(), new.contexts()[0].revision());
    assert!(render(&new, 256).iter().all(|sample| *sample == 0.0));
    drop(owner);
    drop(registry);
    drop(snapshot);
    drop(changed);
    assert_eq!(render(&old, 256), expected);
}

#[test]
fn full_namespace_and_high_authored_ordinal_reach_the_lowered_graph_without_audio_changes() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let original = compile(&snapshot, MixPolicy::FloatHeadroom);
    let high = (1_u64 << 60) + 17;
    let sampler = snapshot.document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Sampler(_)))
        .unwrap()
        .id;
    let mut value = serde_json::to_value(snapshot.document().candidate()).unwrap();
    fn replace(value: &mut serde_json::Value, old: &str, new: &str) {
        match value {
            serde_json::Value::String(text) if text == old => *text = new.to_owned(),
            serde_json::Value::Array(values) => {
                for value in values {
                    replace(value, old, new);
                }
            }
            serde_json::Value::Object(values) => {
                for value in values.values_mut() {
                    replace(value, old, new);
                }
            }
            _ => {}
        }
    }
    replace(&mut value, &sampler.to_string(), &high.to_string());
    value["allocation"]["high_water"] = json!(high.to_string());
    value["allocation"]["namespace"] = json!("4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d");
    let changed = capture(
        serde_json::from_value(value).unwrap(),
        snapshot.assets().clone(),
    );
    let changed = compile(&changed, MixPolicy::FloatHeadroom);
    let identity = LogicalNodeIdentity::new(CoreNamespace::from_bytes([77; 16]), high).unwrap();
    assert!(
        changed
            .lowered_nodes()
            .iter()
            .any(|node| node.logical_identity() == Some(identity))
    );
    assert!(
        changed
            .derived()
            .keys()
            .all(|identity| identity.namespace() == CoreNamespace::from_bytes([77; 16]))
    );
    assert_eq!(render(&changed, 256), render(&original, 256));
    assert!(
        !original
            .lowered_nodes()
            .iter()
            .any(|node| node.logical_identity() == Some(identity))
    );
}

#[test]
fn separate_saved_gains_keep_the_declared_float_order_across_the_voice_sum() {
    use perty_engine::ir::{ExecutionScope, IrNodeKind};
    let (mut data, assets) = fixture();
    add_placement(&mut data, false);
    data.instruments[0].patch.output_trim = serde_json::from_value(json!(0.3)).unwrap();
    data.instruments[0].trim = serde_json::from_value(json!(0.9)).unwrap();
    data.instruments[0].channel.mix.volume = serde_json::from_value(json!(0.8)).unwrap();
    data.master.volume = serde_json::from_value(json!(0.6)).unwrap();
    let Track::Instrument(track) = &mut data.tracks[0] else {
        unreachable!()
    };
    track.mix.volume = serde_json::from_value(json!(0.7)).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    let coefficient = std::f32::consts::FRAC_PI_4.cos();
    let voice = ((0.25_f32 * coefficient) * 0.3) * 0.7;
    let expected = (((voice + voice) * 0.9) * (coefficient * 0.8)) * 0.6;
    assert_eq!(render(&program, 256)[0].to_bits(), expected.to_bits());
    let trims: Vec<_> = program
        .lowered_nodes()
        .iter()
        .filter_map(|node| match node.kind() {
            IrNodeKind::Trim { level } => Some((node.scope(), level.as_f32())),
            _ => None,
        })
        .collect();
    assert_eq!(
        trims,
        [
            (ExecutionScope::Voice, 0.3),
            (ExecutionScope::InstrumentInstance, 0.9),
            (ExecutionScope::Global, 0.6)
        ]
    );
}

#[test]
fn unequal_same_key_releases_keep_the_longer_occurrence_and_excess_combined_holds_refuse() {
    let (mut data, assets) = fixture();
    data.patterns[0].notes[0].duration = Some(TickSpan::new(24));
    let long = capture(data.clone(), assets.clone());
    let reference = render(&compile(&long, MixPolicy::FloatHeadroom), 1024);
    add_placement(&mut data, false);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut pattern = data.patterns[0].clone();
    pattern.id = mint(&mut batch);
    pattern.notes[0].id = mint(&mut batch);
    pattern.note_order = vec![pattern.notes[0].id];
    pattern.notes[0].duration = Some(TickSpan::new(8));
    pattern.notes[0].velocity = NoteVelocity::new(serde_json::from_value(json!(0.5)).unwrap());
    let perty_project::timeline::Placement::Pattern(placed) = &mut data.placements[1] else {
        unreachable!()
    };
    placed.pattern = pattern.id;
    data.patterns.push(pattern);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    let audio = render(&program, 1024);
    assert!(audio[100 * 2] > reference[100 * 2]);
    assert_eq!(&audio[300 * 2..500 * 2], &reference[300 * 2..500 * 2]);
    assert!(audio[700 * 2..].iter().all(|sample| *sample == 0.0));
    let mut over = snapshot.document().candidate();
    add_placement(&mut over, false);
    let over = capture(over, snapshot.assets().clone());
    for request in requests(&over) {
        owned_patch::compile(
            &over,
            &[request],
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
    }
    assert!(matches!(
        owned_patch::compile(
            &over,
            &requests(&over),
            profile(),
            limits(),
            MixPolicy::FloatHeadroom
        ),
        Err(owned_patch::Fault::Notes(
            perty_engine::schedule::exact::notes::ExactNoteBuildError::Admission(_)
        ))
    ));
}

#[test]
fn monophonic_projection_retriggers_the_last_held_velocity_on_one_voice() {
    let (mut data, assets) = fixture();
    data.instruments[0].performance.allocation_mode = perty_project::document::AllocationMode::Mono;
    data.instruments[0].performance.max_voices = serde_json::from_value(json!(1)).unwrap();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let pattern = &mut data.patterns[0];
    pattern.notes[0].duration = Some(TickSpan::new(24));
    let mut soft = pattern.notes[0].clone();
    soft.id = mint(&mut batch);
    soft.start = ClipTick::new(8);
    soft.duration = Some(TickSpan::new(8));
    soft.velocity = NoteVelocity::new(serde_json::from_value(json!(0.5)).unwrap());
    pattern.note_order.push(soft.id);
    pattern.notes.push(soft);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let program = compile(&capture(data, assets), MixPolicy::FloatHeadroom);
    let events = program.notes().stream().events();
    assert_eq!(events.len(), 6);
    let sample = |event: usize| usize::try_from(events[event].position().as_u64()).unwrap() * 2;
    let audio = render(&program, 1024);
    let loud = audio[sample(0) + 10];
    let quiet = audio[sample(2) + 10];
    assert!(loud > quiet && quiet > 0.0);
    assert_eq!(audio[sample(4) + 10], loud);
    assert_eq!(audio[sample(5) + 10], 0.0);
}

#[test]
fn legato_preserves_attack_on_overlap_and_changes_pitch_until_fallback() {
    let (mut data, assets, _, _, authority, mut batch) = native_five_node_voice_candidate();
    data.instruments[0].performance.allocation_mode =
        perty_project::document::AllocationMode::Legato;
    for node in &mut data.instruments[0].patch.graph.nodes {
        if let NodeDefinition::Envelope(env) = &mut node.definition {
            env.attack = serde_json::from_value(json!(0.03)).unwrap();
        }
    }
    data.patterns[0].notes[0].duration = Some(TickSpan::new(32));
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let run = |data: &ProjectCandidate| {
        let program = compile(
            &capture(data.clone(), assets.clone()),
            MixPolicy::FloatHeadroom,
        );
        render(&program, 1024)
    };
    let single = run(&data);
    let mut overlap = data.patterns[0].notes[0].clone();
    overlap.id = mint(&mut batch);
    overlap.start = ClipTick::new(8);
    overlap.duration = Some(TickSpan::new(8));
    data.patterns[0].note_order.push(overlap.id);
    data.patterns[0].notes.push(overlap);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    assert_eq!(single, run(&data));
    data.patterns[0].notes[1].pitch = MidiNote::new(76).unwrap();
    let shifted = run(&data);
    assert_eq!(single[..200], shifted[..200]);
    assert_ne!(single[500..700], shifted[500..700]);
}

#[test]
fn unison_uses_all_granted_voices_and_spreads_the_detuned_pair() {
    let (mut data, assets, _, _, authority, batch) = native_five_node_voice_candidate();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let run = |data: &ProjectCandidate| {
        render(
            &compile(
                &capture(data.clone(), assets.clone()),
                MixPolicy::FloatHeadroom,
            ),
            512,
        )
    };
    let single = run(&data);
    data.instruments[0].performance.allocation_mode =
        perty_project::document::AllocationMode::Unison;
    let doubled = run(&data);
    assert!(single.iter().any(|sample| sample.abs() > 0.001));
    for (a, b) in single.iter().zip(&doubled) {
        assert!((a * 2.0 - b).abs() < 1e-6);
    }
    data.instruments[0].performance.unison_detune = serde_json::from_value(json!(30.0)).unwrap();
    let detuned = run(&data);
    assert_ne!(doubled, detuned);
    data.instruments[0].performance.unison_spread = serde_json::from_value(json!(1.0)).unwrap();
    let spread = run(&data);
    assert!(
        spread
            .as_chunks::<2>()
            .0
            .iter()
            .any(|p| (p[0] - p[1]).abs() > 0.001)
    );
}

#[test]
fn instrument_stealing_strategies_reach_the_compiled_plan() {
    use perty_engine::{ir::StealingPolicy, time::FrameCount};
    use perty_project::document::StealingStrategy;

    let fade = FrameCount::new(128);
    for (authored, expected) in [
        (StealingStrategy::None, StealingPolicy::None),
        (StealingStrategy::Oldest, StealingPolicy::Oldest { fade }),
        (StealingStrategy::Quietest, StealingPolicy::Oldest { fade }),
        (
            StealingStrategy::LowestPriority,
            StealingPolicy::Oldest { fade },
        ),
        (
            StealingStrategy::SameNote,
            StealingPolicy::SameNote { fade },
        ),
    ] {
        let (mut data, assets) = fixture();
        data.instruments[0].performance.stealing_strategy = authored;
        let id = data.instruments[0].id;
        let program = compile(&capture(data, assets), MixPolicy::FloatHeadroom);
        assert_eq!(program.plan().stealing(), expected);
        assert_eq!(
            program
                .dispositions()
                .contains(&owned_patch::Disposition::OldestEligibleStealing {
                    instrument: id,
                    authored
                }),
            matches!(
                authored,
                StealingStrategy::Quietest | StealingStrategy::LowestPriority
            ),
        );
    }
}

#[test]
fn placement_transpose_precedes_key_range_and_instance_transpose_without_clamping() {
    use perty_engine::schedule::exact::notes::ProjectedNoteIntent;
    use perty_engine::tempo::projection::IntervalProjectionDisposition;
    let (mut data, assets) = fixture();
    data.patterns[0].notes[0].pitch = MidiNote::new(70).unwrap();
    let perty_project::timeline::Placement::Pattern(placed) = &mut data.placements[0] else {
        unreachable!()
    };
    placed.transpose = serde_json::from_value(json!(1.0)).unwrap();
    data.instruments[0].performance.key_range =
        KeyRange::new(MidiNote::new(71).unwrap(), MidiNote::new(71).unwrap()).unwrap();
    data.instruments[0].performance.transpose = serde_json::from_value(json!(-48.0)).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    let IntervalProjectionDisposition::Interval(note) =
        &program.notes().projection().dispositions()[0]
    else {
        panic!("admitted transposed note")
    };
    assert_eq!(
        note.payload().target().unwrap().key(),
        perty_engine::quantities::MidiNote::new(23).unwrap()
    );
    let mut fallback = snapshot.document().candidate();
    let perty_project::timeline::Placement::Pattern(placed) = &mut fallback.placements[0] else {
        unreachable!()
    };
    placed.transpose = serde_json::from_value(json!(127.0)).unwrap();
    fallback.instruments[0].performance.key_range =
        KeyRange::new(MidiNote::new(70).unwrap(), MidiNote::new(70).unwrap()).unwrap();
    let fallback = capture(fallback, snapshot.assets().clone());
    let fallback = compile(&fallback, MixPolicy::FloatHeadroom);
    let IntervalProjectionDisposition::Interval(note) =
        &fallback.notes().projection().dispositions()[0]
    else {
        panic!("fallback note")
    };
    assert_eq!(
        note.payload().target().unwrap().key(),
        perty_engine::quantities::MidiNote::new(22).unwrap()
    );
    let mut omitted = snapshot.document().candidate();
    omitted.patterns[0].notes[0].pitch = MidiNote::new(127).unwrap();
    let perty_project::timeline::Placement::Pattern(placed) = &mut omitted.placements[0] else {
        unreachable!()
    };
    placed.transpose = serde_json::from_value(json!(0.0)).unwrap();
    omitted.instruments[0].performance.key_range =
        KeyRange::new(MidiNote::new(0).unwrap(), MidiNote::new(127).unwrap()).unwrap();
    omitted.instruments[0].performance.transpose = serde_json::from_value(json!(65536.0)).unwrap();
    let omitted = capture(omitted, snapshot.assets().clone());
    let omitted = compile(&omitted, MixPolicy::FloatHeadroom);
    assert!(omitted.notes().stream().events().is_empty());
    assert!(
        matches!(&omitted.notes().projection().dispositions()[0], IntervalProjectionDisposition::Omitted(note) if note.voice_filter() == Some(owned_patch::VoiceFilter::InstanceTranspose))
    );
}

#[test]
fn explicit_non_octave_tuning_binds_by_id_and_changes_actual_sampler_pitch() {
    use perty_project::{
        identity::{KeyboardMappingId, TuningId},
        tuning::TuningSelection,
    };
    let (mut data, mut assets) = fixture();
    data.patterns[0].notes[0].pitch = MidiNote::new(70).unwrap();
    let ramp: Vec<_> = (0_u16..4096)
        .map(|frame| f32::from(frame) / 4096.0)
        .collect();
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(4096).unwrap(),
                ),
                &ramp,
            )
            .unwrap(),
        )
        .unwrap();
    let sample = &data.sampling.samples()[0];
    let replacement = SampleAsset::new(
        sample.id(),
        sample.name().into(),
        sample.description().into(),
        pcm,
        sample.defaults(),
        sample.source().clone(),
    );
    data.sampling = SamplingData::new(vec![replacement], data.sampling.maps().to_vec()).unwrap();
    let inherited = capture(data.clone(), assets.clone());
    let reference = render(&compile(&inherited, MixPolicy::FloatHeadroom), 256);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let tuning = mint::<TuningId>(&mut batch);
    let mut value = serde_json::to_value(&data.tunings[0]).unwrap();
    value["id"] = json!(tuning);
    value["mapping"]["id"] = json!(mint::<KeyboardMappingId>(&mut batch));
    value["scale"]["period"]["numerator"] = json!(3);
    data.tunings.push(serde_json::from_value(value).unwrap());
    data.instruments[0].performance.tuning = TuningSelection::Definition { tuning };
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    let prepared = &program.plan().prepared_tunings()[0];
    let authored = snapshot
        .document()
        .data()
        .tunings
        .iter()
        .find(|value| value.id() == tuning)
        .unwrap()
        .derive_frequencies()
        .unwrap();
    for key in 0..128_u8 {
        assert_eq!(
            prepared
                .frequency_of(perty_engine::quantities::MidiNote::new(key).unwrap())
                .as_f32(),
            authored.frequency_at(MidiNote::new(key).unwrap()).as_f32()
        );
    }
    let audio = render(&program, 256);
    assert!((audio[128] / reference[128] - 1.5).abs() < 0.0001);
    assert_ne!(audio, reference);
    let mut reordered = snapshot.document().candidate();
    reordered.tunings.reverse();
    let reordered = capture(reordered, snapshot.assets().clone());
    let reordered = compile(&reordered, MixPolicy::FloatHeadroom);
    assert_eq!(
        program.plan().prepared_tunings(),
        reordered.plan().prepared_tunings()
    );
    assert_eq!(render(&reordered, 256), audio);
}

fn native_five_node_voice_candidate() -> (
    ProjectCandidate,
    perty_project::assets::CanonicalAssets,
    perty_project::identity::NodeId,
    perty_project::identity::NodeId,
    AllocationAuthority,
    AllocationBatch,
) {
    let (mut data, assets) = fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let osc = mint::<perty_project::identity::NodeId>(&mut batch);
    let env = mint::<perty_project::identity::NodeId>(&mut batch);
    let amp = mint::<perty_project::identity::NodeId>(&mut batch);
    let flt = mint::<perty_project::identity::NodeId>(&mut batch);
    let out = mint::<perty_project::identity::NodeId>(&mut batch);
    let mut osc_def = perty_project::authoring::presentation::oscillator_preset().unwrap();
    osc_def.waveform = perty_project::choices::Waveform::Sine;
    osc_def.level =
        perty_project::values::LinearGain::try_from(perty_core::Gain::new(0.5).unwrap()).unwrap();
    osc_def.unison_phase_random = perty_project::sampling::UnitValue::try_from(0.0_f32).unwrap();
    let osc_node = GraphNode {
        id: osc,
        description: String::new(),
        definition: NodeDefinition::Oscillator(osc_def),
    };
    let mut nodes = vec![osc_node];
    let rest: Vec<GraphNode> = serde_json::from_value(json!([
        {"id": env, "description": "", "definition": {"envelope": {"attack": 0.0, "decay": 0.0, "sustain": 1.0, "release": 0.0, "time_scale": 1.0, "attack_curve": 0.0, "decay_curve": 0.0, "release_curve": 0.0, "velocity_sensitivity": 0.0}}},
        {"id": amp, "description": "", "definition": {"amplifier": {"level": 1.0, "pan": 0.0, "cv_bipolar": false}}},
        {"id": flt, "description": "", "definition": {"filter": {"cutoff": 1200.0, "resonance": 0.5, "mode": "Lowpass", "model": "Standard", "key_tracking": 0.0, "drive": 1.0, "envelope_amount": 0.0, "cutoff_mod": 1.0, "morph": 0.0}}},
        {"id": out, "description": "", "definition": {"stereo_output": {"level": 0.75, "pan": 0.0, "mute": false, "limiter_enabled": false, "dither": false}}}
    ])).unwrap();
    nodes.extend(rest);
    let edges: Vec<GraphEdge> = serde_json::from_value(json!([
        {"id": mint::<EdgeId>(&mut batch), "from": {"node": osc, "port": "out"}, "to": {"node": flt, "port": "in"}},
        {"id": mint::<EdgeId>(&mut batch), "from": {"node": flt, "port": "out"}, "to": {"node": amp, "port": "in"}},
        {"id": mint::<EdgeId>(&mut batch), "from": {"node": env, "port": "out"}, "to": {"node": amp, "port": "cv"}},
        {"id": mint::<EdgeId>(&mut batch), "from": {"node": amp, "port": "out"}, "to": {"node": out, "port": "in"}}
    ])).unwrap();
    data.instruments[0].patch.graph.nodes = nodes;
    data.instruments[0].patch.graph.edges = edges;
    data.instruments[0].patch.graph.output = Some(GraphEndpoint {
        node: out,
        port: PortKey::try_from("out".to_owned()).unwrap(),
    });
    data.editor.layouts.clear();
    (data, assets, flt, out, authority, batch)
}

// Native captured modulation fixture for pre-IR compiler storage witnesses.
pub(crate) fn modulation_storage_fixture() -> ProjectSnapshot {
    let (mut data, assets, flt, _out, authority, mut batch) = native_five_node_voice_candidate();
    let lfo = mint::<perty_project::identity::NodeId>(&mut batch);
    let mmx = mint::<perty_project::identity::NodeId>(&mut batch);
    let lfo_node: GraphNode = serde_json::from_value(json!(
        {"id": lfo, "description": "", "definition": {"lfo": {"waveform": "Sine", "rate": 10.0, "depth": 0.8, "phase": 0.25, "tempo_sync": false, "sync_division": 1.0, "retrigger": false}}}
    )).unwrap();
    let mut slots = perty_project::mod_matrix::ModMatrixDefinition::empty(
        perty_project::choices::ModMatrixGridSize::Grid1x1,
    )
    .slots()
    .to_vec();
    slots[0].source = Some(perty_project::mod_matrix::ModulationSource::Signal {
        node: lfo,
        port: PortKey::try_from("out".to_owned()).unwrap(),
    });
    slots[0].destination = Some(perty_project::mod_matrix::ModulationParameter {
        node: flt,
        parameter: perty_project::parameter_reference::ParameterSelector::Native(
            perty_project::values::ParameterKey::try_from("cutoff".to_owned()).unwrap(),
        ),
    });
    slots[0].amount = perty_project::values::BipolarAmount::try_from(0.25_f32).unwrap();
    slots[0].enabled = true;
    let mmx_node = GraphNode {
        id: mmx,
        description: String::new(),
        definition: NodeDefinition::ModMatrix(Box::new(
            perty_project::mod_matrix::ModMatrixDefinition::new(
                perty_project::choices::ModMatrixGridSize::Grid1x1,
                slots,
            )
            .unwrap(),
        )),
    };
    data.instruments[0].patch.graph.nodes.push(lfo_node);
    data.instruments[0].patch.graph.nodes.push(mmx_node);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    capture(data, assets)
}

#[test]
fn oversampled_voice_renders_at_all_factors_across_host_partitions() {
    use perty_project::document::Oversampling;
    let (mut data, assets, _, _, authority, batch) = native_five_node_voice_candidate();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let host = HostProfile::harness(
        profile().capabilities().sample_rate(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let mut rendered = Vec::new();
    for rate in [Oversampling::One, Oversampling::Two, Oversampling::Four] {
        data.instruments[0].performance.oversampling = rate;
        let snapshot = capture(data.clone(), assets.clone());
        let program = owned_patch::compile(
            &snapshot,
            &requests(&snapshot),
            host,
            limits(),
            MixPolicy::FloatHeadroom,
        )
        .unwrap();
        let delay = match rate {
            Oversampling::One => 0,
            Oversampling::Two => 23,
            Oversampling::Four => 26,
        };
        assert_eq!(
            program.plan().path_latencies().output(),
            FrameCount::new(delay)
        );
        let reference = render_at(&program, 2048, host);
        assert!(reference.iter().any(|sample| sample.abs() > 0.001));
        for chunk in [37, 64, 256, 512] {
            assert_eq!(
                reference,
                render_partitioned(&program, 2048, host, &[chunk])
            );
        }
        rendered.push(reference);
    }
    assert_ne!(rendered[0], rendered[1]);
    assert_ne!(rendered[1], rendered[2]);
}

#[test]
fn instrument_filter_velocity_matches_an_explicit_cutoff_at_the_same_note_velocity() {
    let (mut data, assets, filter, _, authority, batch) = native_five_node_voice_candidate();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let audio = |sensitivity: f32, velocity: f32, cutoff: f32| {
        let mut data = data.clone();
        data.patterns[0].notes[0].velocity = serde_json::from_value(json!(velocity)).unwrap();
        data.instruments[0].performance.velocity_filter_sensitivity =
            serde_json::from_value(json!(sensitivity)).unwrap();
        let node = data.instruments[0]
            .patch
            .graph
            .nodes
            .iter_mut()
            .find(|node| node.id == filter)
            .unwrap();
        let NodeDefinition::Filter(settings) = &mut node.definition else {
            unreachable!()
        };
        settings.cutoff = serde_json::from_value(json!(cutoff)).unwrap();
        render(
            &compile(&capture(data, assets.clone()), MixPolicy::FloatHeadroom),
            1024,
        )
    };
    let dark = audio(1.0, 0.5, 1200.0);
    assert_eq!(dark, audio(0.0, 0.5, 300.0));
    assert_ne!(dark, audio(0.0, 0.5, 1200.0));
    assert_eq!(audio(1.0, 1.0, 1200.0), audio(0.0, 1.0, 1200.0));
}

#[test]
fn pre_effects_sidechain_controls_the_detector_and_post_fader_cycle_refuses() {
    use perty_project::document::{AudioTap, AudioTapOwner, TapPosition};
    let snapshot = effect_storage_fixture();
    let mut data = snapshot.document().candidate();
    let mut comp = data.master.effects.nodes.pop().unwrap();
    data.master.effect_order.clear();
    let NodeDefinition::Compressor(settings) = &mut comp.definition else {
        unreachable!()
    };
    settings.sidechain_enabled = true;
    let channel = &mut data.instruments[0].channel;
    let channel_id = channel.id;
    channel.insert_order.push(comp.id);
    channel.inserts.nodes.push(comp);
    let build = |data| capture(data, snapshot.assets().clone());
    let reference = render(
        &compile(&build(data.clone()), MixPolicy::FloatHeadroom),
        2048,
    );
    data.instruments[0].performance.sidechain = Some(AudioTap {
        owner: AudioTapOwner::Channel(channel_id),
        position: TapPosition::PreEffects,
    });
    let tapped = render(
        &compile(&build(data.clone()), MixPolicy::FloatHeadroom),
        2048,
    );
    assert_ne!(tapped, reference);
    data.instruments[0]
        .performance
        .sidechain
        .as_mut()
        .unwrap()
        .position = TapPosition::PostFader;
    let cycle = build(data);
    assert!(
        owned_patch::compile(
            &cycle,
            &requests(&cycle),
            profile(),
            limits(),
            MixPolicy::FloatHeadroom
        )
        .is_err()
    );
}

// Native effect-chain fixture for pre-IR compiler storage witnesses.
pub(crate) fn effect_storage_fixture() -> ProjectSnapshot {
    let (mut data, assets, _flt, _out, authority, mut batch) = native_five_node_voice_candidate();
    let dist = mint::<perty_project::identity::NodeId>(&mut batch);
    let delay = mint::<perty_project::identity::NodeId>(&mut batch);
    let comp = mint::<perty_project::identity::NodeId>(&mut batch);
    let channel_nodes: Vec<GraphNode> = serde_json::from_value(json!([
        {"id": dist, "description": "", "definition": {"distortion": {"mode": "SoftClip", "drive": 0.65, "tone": 0.6, "mix": 0.85, "bit_depth": 8.0}}},
        {"id": delay, "description": "", "definition": {"delay": {"mode": "Mono", "time_left": 0.013, "time_right": 0.017, "feedback": 0.4, "mix": 0.55, "high_cut_position": 0.7, "tempo_sync": false, "sync_division": 2.0}}}
    ])).unwrap();
    let master_nodes: Vec<GraphNode> = serde_json::from_value(json!([
        {"id": comp, "description": "", "definition": {"compressor": {"threshold": -23.0, "ratio": 5.0, "attack": 0.5, "release": 70.0, "makeup": 3.0, "mix": 0.7, "sidechain_enabled": false, "sidechain_filter": 180.0}}}
    ])).unwrap();
    data.instruments[0].channel.inserts.nodes = channel_nodes;
    data.instruments[0].channel.insert_order = vec![dist, delay];
    data.master.effects.nodes = master_nodes;
    data.master.effect_order = vec![comp];
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    capture(data, assets)
}

#[test]
fn editor_zone_append_preserves_owned_voice_model_and_renders_new_key_or_velocity_after_round_trip()
{
    #[derive(Clone, Copy)]
    enum Axis {
        Key,
        Velocity,
    }
    for axis in [Axis::Key, Axis::Velocity] {
        check_growth(axis);
    }
    fn check_growth(axis: Axis) {
        use perty_engine::schedule::exact::ExactCompiledPayload;
        use perty_project::{
            authoring::sample_map_editor::{SampleMapAction, SampleMapEditor},
            document::ProjectDocument,
            identity::SampleZoneId,
            json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonLimits},
            sampling::{
                KeyRange, SampleMap, SampleVelocity, SampleZone, SamplingData, UnitValue,
                VelocityRange, ZoneGain,
            },
        };
        let (mut data, assets) = fixture();
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let first_key = MidiNote::A4;
        let second_key = match axis {
            Axis::Key => MidiNote::new(70).unwrap(),
            Axis::Velocity => first_key,
        };
        if matches!(axis, Axis::Velocity) {
            data.patterns[0].notes[0].velocity =
                NoteVelocity::new(UnitValue::try_from(0.5).unwrap());
        }
        let mut second_note = data.patterns[0].notes[0].clone();
        second_note.id = mint(&mut batch);
        second_note.pitch = second_key;
        second_note.velocity = NoteVelocity::new(UnitValue::MAX);
        second_note.start = ClipTick::new(16);
        data.patterns[0].note_order.push(second_note.id);
        data.patterns[0].notes.push(second_note);
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
        let map = &data.sampling.maps()[0];
        let old_zone = map.zones()[0];
        let settings = old_zone.settings();
        let first_settings = SampleZoneSettings::new(
            KeyRange::new(first_key, first_key).unwrap(),
            match axis {
                Axis::Key => settings.velocities(),
                Axis::Velocity => VelocityRange::new(
                    SampleVelocity::new(UnitValue::try_from(0.0).unwrap()),
                    SampleVelocity::new(UnitValue::try_from(0.75).unwrap()),
                )
                .unwrap(),
            },
            first_key,
            settings.fine_tune(),
            settings.region(),
            settings.loop_region(),
            settings.gain(),
        )
        .unwrap();
        let first_zone = SampleZone::new(old_zone.id(), old_zone.sample(), first_settings);
        data.sampling = SamplingData::new(
            data.sampling.samples().to_vec(),
            vec![
                SampleMap::new(
                    map.id(),
                    map.name().into(),
                    map.selection(),
                    vec![first_zone],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let mut owner = registry
            .open_with(data, assets, |bytes| {
                bytes.fill(131);
                Ok(())
            })
            .unwrap();
        let before = owner.snapshot();
        let map_id = before.document().data().sampling.maps()[0].id();
        assert!(!before.document().data().editor.layouts.is_empty());
        let one = compile(&before, MixPolicy::FloatHeadroom);
        let first_audio = render(&one, 1024);
        let onsets: Vec<_> = one
            .notes()
            .stream()
            .events()
            .iter()
            .filter_map(|e| {
                matches!(e.payload(), ExactCompiledPayload::NoteOn { .. }).then_some(e.position())
            })
            .collect();
        assert_eq!(onsets.len(), 2);
        let first_at = usize::try_from(onsets[0].as_u64()).unwrap();
        let second_at = usize::try_from(onsets[1].as_u64()).unwrap();
        assert!(first_audio[2 * (first_at + 32)] > 0.01);
        assert_eq!(
            first_audio[2 * (second_at + 32)],
            0.0,
            "one-zone key gap is silent"
        );
        let mut editor = SampleMapEditor::default();
        let view = editor.view(&before, map_id).unwrap();
        assert_eq!(view.rows().len(), 1);
        let second_settings = SampleZoneSettings::new(
            KeyRange::new(second_key, second_key).unwrap(),
            match axis {
                Axis::Key => settings.velocities(),
                Axis::Velocity => VelocityRange::new(
                    SampleVelocity::new(UnitValue::try_from(0.75).unwrap()),
                    SampleVelocity::new(UnitValue::MAX),
                )
                .unwrap(),
            },
            second_key,
            settings.fine_tune(),
            settings.region(),
            settings.loop_region(),
            // Velocity case retains both existing sensitivity stages: twice the
            // velocity gives four times the gain, then the zone's eighth gives half.
            ZoneGain::try_from(
                perty_core::Gain::new(match axis {
                    Axis::Key => 0.5,
                    Axis::Velocity => 0.125,
                })
                .unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let intent = view
            .intent(SampleMapAction::Append {
                sample: first_zone.sample(),
                settings: second_settings,
            })
            .unwrap();
        assert_eq!(intent.expected(), before.revision().expected());
        let SampleMapAction::Append { sample, settings } = intent.action() else {
            panic!("append intent")
        };
        let mut candidate = before.document().candidate();
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let second_id: SampleZoneId = mint(&mut batch);
        let second_zone = SampleZone::new(second_id, sample, settings);
        let map = &candidate.sampling.maps()[0];
        assert_eq!(map.id(), intent.map());
        candidate.sampling = SamplingData::new(
            candidate.sampling.samples().to_vec(),
            vec![
                SampleMap::new(
                    map.id(),
                    map.name().into(),
                    map.selection(),
                    vec![first_zone, second_zone],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        let prepared = owner
            .prepare(intent.expected(), candidate, before.assets().clone())
            .unwrap();
        let after = owner.commit(prepared).unwrap().snapshot().clone();
        assert_eq!(
            before.document().data().instruments,
            after.document().data().instruments,
            "authored sampler/voice graph is retained"
        );
        assert_eq!(
            before.document().data().editor,
            after.document().data().editor
        );
        assert_eq!(
            before.document().data().patterns,
            after.document().data().patterns
        );
        assert_eq!(after.document().data().sampling.maps()[0].id(), map_id);
        let grown = editor.view(&after, map_id).unwrap();
        assert_eq!(grown.rows().len(), 2);
        assert!(grown.rows().any(|z| z.id() == second_id));
        let two = compile(&after, MixPolicy::FloatHeadroom);
        assert_eq!(
            one.lowered_nodes(),
            two.lowered_nodes(),
            "same authored and derived voice IR shape"
        );
        let second_audio = render(&two, 1024);
        assert_eq!(
            second_audio[2 * (first_at + 32)],
            first_audio[2 * (first_at + 32)]
        );
        assert_eq!(
            second_audio[2 * (second_at + 32)],
            first_audio[2 * (first_at + 32)] * 0.5
        );
        assert_eq!(
            render(&one, 1024),
            first_audio,
            "old capture and plan remain one-zone"
        );
        let unchanged = owner.snapshot();
        assert!(
            owner
                .prepare(
                    intent.expected(),
                    unchanged.document().candidate(),
                    unchanged.assets().clone()
                )
                .is_err()
        );
        assert_eq!(owner.snapshot().revision(), unchanged.revision());
        assert_eq!(
            owner.snapshot().document().data(),
            unchanged.document().data()
        );
        let text = serde_json::to_string(after.document()).unwrap();
        let restored = ProjectDocument::decode_json(
            &text,
            after.assets(),
            CanonicalJsonLimits {
                bytes: CanonicalJsonBytes::new(text.len()),
                depth: CanonicalJsonDepth::MAX,
            },
        )
        .unwrap();
        assert_eq!(restored.data(), after.document().data());
        let reloaded = capture(restored.candidate(), after.assets().clone());
        assert_eq!(
            render(&compile(&reloaded, MixPolicy::FloatHeadroom), 1024),
            second_audio,
            "same document/player after canonical reload"
        );
    }
}

#[test]
fn unqualified_mod_grid_execution_refuses_without_discarding_source_data() {
    use perty_project::{
        mod_grid::{
            ModCombine, ModGridCandidate, ModGridConfig, ModGridDefinition, ModGridEdge,
            ModGridNode, ModGridScope, ModGridTarget, TargetRelativeDepth,
        },
        sampling::UnitValue,
        timeline::RelativeTarget,
    };
    let (mut data, assets) = fixture();
    let baseline = capture(data.clone(), assets.clone());
    let _qualified = compile(&baseline, MixPolicy::FloatHeadroom);
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let macro_id = mint(&mut batch);
    let target_id = mint(&mut batch);
    data.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: perty_project::mod_grid::ModGridVersion,
            id: mint(&mut batch),
            name: "Unqualified execution".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Track,
            assigned_tracks: vec![data.tracks[0].id()],
            nodes: vec![
                ModGridNode {
                    id: macro_id,
                    description: String::new(),
                    config: ModGridConfig::Macro {
                        name: "Pitch".into(),
                        value: UnitValue::try_from(0.5).unwrap(),
                    },
                },
                ModGridNode {
                    id: target_id,
                    description: String::new(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Relative(RelativeTarget::ThisTrackPitch),
                        amount: TargetRelativeDepth::try_from(0.5).unwrap(),
                        combine: ModCombine::Add,
                    },
                },
            ],
            edges: vec![ModGridEdge {
                id: mint(&mut batch),
                from: perty_project::graph::GraphEndpoint {
                    node: macro_id,
                    port: perty_project::values::PortKey::try_from("out".to_owned()).unwrap(),
                },
                to: perty_project::graph::GraphEndpoint {
                    node: target_id,
                    port: perty_project::values::PortKey::try_from("in".to_owned()).unwrap(),
                },
            }],
        })
        .unwrap(),
    );
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let original = serde_json::to_string(snapshot.document()).unwrap();
    assert!(matches!(
        owned_patch::compile(
            &snapshot,
            &requests(&snapshot),
            profile(),
            limits(),
            MixPolicy::FloatHeadroom
        ),
        Err(owned_patch::Fault::ModGrid {
            node: Some(id),
            refusal: owned_patch::ModGridRefusal::TrackPitch,
            ..
        }) if id == target_id
    ));
    assert_eq!(
        serde_json::to_string(snapshot.document()).unwrap(),
        original
    );
    let _retry = compile(&baseline, MixPolicy::FloatHeadroom);
}

mod static_master_grid {
    use super::*;
    use perty_project::{
        assets::CanonicalAssets,
        automation::{AbsoluteTarget, TargetOwner},
        mod_grid::{
            ModCombine, ModGridCandidate, ModGridConfig, ModGridDefinition, ModGridEdge,
            ModGridNode, ModGridScope, ModGridTarget, TargetRelativeDepth,
        },
        parameter_reference::ParameterSelector,
        sampling::UnitValue,
        values::{LinearGain, ParameterKey},
    };

    fn source(base: f32, value: f32, amount: f32) -> (ProjectCandidate, CanonicalAssets) {
        let (mut data, assets) = fixture();
        data.master.volume = LinearGain::try_from(perty_core::Gain::new(base).unwrap()).unwrap();
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        // Allocate the target first: definition order is not a source role.
        let target = mint(&mut batch);
        let source = mint(&mut batch);
        data.mod_grids.push(
            ModGridDefinition::try_from(ModGridCandidate {
                version: perty_project::mod_grid::ModGridVersion,
                id: mint(&mut batch),
                name: "Static master".into(),
                description: "Bounded constant execution".into(),
                color: None,
                scope: ModGridScope::Global,
                assigned_tracks: vec![],
                nodes: vec![
                    ModGridNode {
                        id: source,
                        description: String::new(),
                        config: ModGridConfig::Macro {
                            name: "Constant".into(),
                            value: UnitValue::try_from(value).unwrap(),
                        },
                    },
                    ModGridNode {
                        id: target,
                        description: String::new(),
                        config: ModGridConfig::Target {
                            target: ModGridTarget::Absolute(AbsoluteTarget {
                                owner: TargetOwner::Bus(data.master.id),
                                parameter: ParameterKey::try_from("volume".to_owned())
                                    .unwrap()
                                    .into(),
                            }),
                            amount: TargetRelativeDepth::try_from(amount).unwrap(),
                            combine: ModCombine::Add,
                        },
                    },
                ],
                edges: vec![ModGridEdge {
                    id: mint(&mut batch),
                    from: endpoint(source, "out"),
                    to: endpoint(target, "in"),
                }],
            })
            .unwrap(),
        );
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
        (data, assets)
    }

    #[test]
    fn static_macro_master_gain_reaches_audio_with_exact_bounds_and_immutable_reload() {
        let cases: Vec<(f32, f32, f32, u32)> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/data/static-master-mod-grid-cases.json"
        )))
        .unwrap();
        for (base, value, amount, gain) in cases
            .into_iter()
            .map(|(base, value, amount, bits)| (base, value, amount, f32::from_bits(bits)))
            .chain([
                (0.25, 0.0, f32::MAX, 0.25),
                (0.25, 1.0, f32::MAX, 2.0),
                (0.25, 1.0, -f32::MAX, 0.0),
                (0.25, 1.0, -0.0, 0.25),
            ])
        {
            if gain.to_bits() == 0x3e23_d70a {
                assert_eq!(value.mul_add(amount, base).to_bits(), gain.to_bits() + 1);
            }
            let (data, assets) = source(base, value, amount);
            let snapshot = capture(data.clone(), assets.clone());
            let before = serde_json::to_string(snapshot.document()).unwrap();
            let mut expected = data;
            expected.mod_grids.clear();
            expected.master.volume =
                LinearGain::try_from(perty_core::Gain::new(gain).unwrap()).unwrap();
            let expected = capture(expected, assets.clone());
            for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
                let actual = compile(&snapshot, policy);
                let reference = compile(&expected, policy);
                let fader = actual.lowered_nodes().iter().find_map(|node| {
                    if let Some(identity) = node.derived_identity()
                        && matches!(identity.role(), DerivedNodeRole::MasterFader { .. })
                        && let perty_engine::ir::IrNodeKind::Trim { level } = node.kind()
                    {
                        return Some(level.as_f32());
                    }
                    None
                });
                assert_eq!(fader.unwrap().to_bits(), gain.to_bits());
                assert!(actual.dispositions().iter().any(|value| matches!(value,
                    owned_patch::Disposition::StaticMasterModGrid { graph, target }
                    if *graph == snapshot.document().data().mod_grids[0].data().id
                        && snapshot.document().data().mod_grids[0].data().nodes.iter()
                            .any(|node| node.id == *target && matches!(node.config, ModGridConfig::Target { .. }))
                )));
                let audio = render(&actual, 1024);
                assert_eq!(audio, render(&reference, 1024));
                assert_eq!(
                    actual.lowered_nodes().len(),
                    reference.lowered_nodes().len()
                );
                if gain != 0.0 {
                    assert!(audio.iter().any(|sample| sample.abs() > 0.001));
                }
            }
            assert_eq!(serde_json::to_string(snapshot.document()).unwrap(), before);
            let reloaded = perty_project::document::ProjectDocument::decode_json(
                &before,
                &assets,
                perty_project::json::CanonicalJsonLimits {
                    bytes: perty_project::json::CanonicalJsonBytes::new(before.len()),
                    depth: perty_project::json::CanonicalJsonDepth::MAX,
                },
            )
            .unwrap();
            let reloaded = capture(reloaded.candidate(), assets);
            assert_eq!(
                render(&compile(&reloaded, MixPolicy::FloatHeadroom), 1024),
                render(&compile(&snapshot, MixPolicy::FloatHeadroom), 1024)
            );
        }
    }

    #[test]
    fn static_macro_master_fader_stays_after_noncommuting_master_effect() {
        let (mut data, assets) = source(0.25, 0.5, 0.5);
        let authority = AllocationAuthority::open(data.allocation.clone());
        let mut batch = authority.begin();
        let effect = mint(&mut batch);
        data.master.effects.nodes.push(GraphNode {
            id: effect,
            description: "Nonlinear order witness".into(),
            definition: serde_json::from_str(
                r#"{"distortion":{"mode":"SoftClip","drive":0.9,"tone":0.6,"mix":1.0,"bit_depth":16.0}}"#,
            )
            .unwrap(),
        });
        data.master.effect_order.push(effect);
        data.allocation = batch.candidate_snapshot(&authority).unwrap();
        let actual = capture(data.clone(), assets.clone());
        let mut expected = data.clone();
        expected.mod_grids.clear();
        expected.master.volume = LinearGain::try_from(perty_core::Gain::new(0.5).unwrap()).unwrap();
        let expected = capture(expected, assets.clone());
        let mut wrong_order = data;
        wrong_order.mod_grids.clear();
        // Equal input/output gain products differ because the effect is nonlinear.
        wrong_order.master.volume = LinearGain::try_from(perty_core::Gain::UNITY).unwrap();
        wrong_order.instruments[0].trim =
            LinearGain::try_from(perty_core::Gain::new(0.5).unwrap()).unwrap();
        let wrong_order = capture(wrong_order, assets);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let audio = render(&compile(&actual, policy), 1024);
            assert_eq!(audio, render(&compile(&expected, policy), 1024));
            let wrong_audio = render(&compile(&wrong_order, policy), 1024);
            assert!(
                audio
                    .iter()
                    .zip(wrong_audio)
                    .any(|(a, b)| (a - b).abs() > 0.001)
            );
        }
    }

    #[test]
    fn static_macro_master_refuses_tiny_operands_and_intermediates_under_either_float_mode() {
        for (base, value, amount) in [
            (0.0, 1e-20, 1e-20),
            (0.0, 1e-40, 1.0),
            (1e-40, 0.0, 1.0),
            (0.0, 1.0, 1e-40),
            (f32::from_bits(0x0080_0001), 1.0, -f32::MIN_POSITIVE),
            (0.0, f32::MIN_POSITIVE, f32::MIN_POSITIVE),
            (f32::from_bits(0x0040_0000), 1.0, f32::MIN_POSITIVE),
            (0.0, f32::from_bits(0x0040_0000), 4.0),
        ] {
            let (data, assets) = source(base, value, amount);
            let snapshot = capture(data, assets);
            let before = serde_json::to_string(snapshot.document()).unwrap();
            let refused = || {
                assert!(matches!(
                    owned_patch::compile(
                        &snapshot,
                        &requests(&snapshot),
                        profile(),
                        limits(),
                        MixPolicy::FloatHeadroom
                    ),
                    Err(owned_patch::Fault::ModGrid {
                        refusal: owned_patch::ModGridRefusal::TinyValue,
                        ..
                    })
                ));
            };
            refused();
            {
                let _guard = perty_project::test_fixtures::denormal::DenormalGuard::new();
                refused();
            }
            assert_eq!(serde_json::to_string(snapshot.document()).unwrap(), before);
        }
    }

    #[test]
    fn static_macro_master_rejects_other_valid_shapes_and_unqualified_base_gain() {
        for case in 0..14 {
            let (mut data, assets) = source(0.25, 0.5, 1.0);
            let mut grid = data.mod_grids[0].candidate();
            match case {
                0 => grid.scope = ModGridScope::Track,
                1 => grid.assigned_tracks.push(data.tracks[0].id()),
                2 => grid.edges.clear(),
                3 => {
                    for node in &mut grid.nodes {
                        if let ModGridConfig::Target {
                            target: ModGridTarget::Absolute(target),
                            ..
                        } = &mut node.config
                        {
                            target.parameter = ParameterSelector::Native(
                                ParameterKey::try_from("pan".to_owned()).unwrap(),
                            );
                        }
                    }
                }
                4 => {
                    for node in &mut grid.nodes {
                        if let ModGridConfig::Target {
                            target: ModGridTarget::Absolute(target),
                            ..
                        } = &mut node.config
                        {
                            target.owner = TargetOwner::Channel(data.instruments[0].channel.id);
                        }
                    }
                }
                5 => {
                    for node in &mut grid.nodes {
                        if matches!(node.config, ModGridConfig::Macro { .. }) {
                            node.config = ModGridConfig::Transport {
                                source: perty_project::mod_grid::ModTransportSource::Tempo,
                            };
                        }
                    }
                }
                6 => {
                    // A valid extra Macro is stored intent, even without a cable.
                    let authority = AllocationAuthority::open(data.allocation.clone());
                    let mut batch = authority.begin();
                    grid.nodes.push(ModGridNode {
                        id: mint(&mut batch),
                        description: String::new(),
                        config: ModGridConfig::Macro {
                            name: "Unused".into(),
                            value: UnitValue::MAX,
                        },
                    });
                    data.allocation = batch.candidate_snapshot(&authority).unwrap();
                }
                7 => {
                    // A valid native base lies outside the qualified V1 domain.
                    (data, _) = source(f32::MAX, 1.0, f32::MAX);
                    grid = data.mod_grids[0].candidate();
                }
                8 => {
                    let authority = AllocationAuthority::open(data.allocation.clone());
                    let mut batch = authority.begin();
                    let mut extra = grid.clone();
                    extra.id = mint(&mut batch);
                    extra.nodes.clear();
                    extra.edges.clear();
                    data.mod_grids
                        .push(ModGridDefinition::try_from(extra).unwrap());
                    data.allocation = batch.candidate_snapshot(&authority).unwrap();
                }
                9 => {
                    // V1 first bounds 3 to 2, then subtracts 0.5. Raw folding
                    // would give 2 instead of 1.5, so this scope must refuse.
                    (data, _) = source(3.0, 1.0, -0.5);
                    grid = data.mod_grids[0].candidate();
                }
                10 => {
                    for node in &mut grid.nodes {
                        if let ModGridConfig::Target { target, .. } = &mut node.config {
                            *target = ModGridTarget::Relative(
                                perty_project::timeline::RelativeTarget::ThisTrackPitch,
                            );
                        }
                    }
                }
                11..=13 => {
                    for node in &mut grid.nodes {
                        if matches!(node.config, ModGridConfig::Macro { .. }) {
                            node.config = match case {
                                11 => ModGridConfig::MidiCc {
                                    version: perty_project::mod_grid::ModMidiCcVersion,
                                    cc: perty_core::MidiCcNumber::new(1).unwrap(),
                                    channel: perty_project::mod_grid::ModMidiChannelSelection::Omni {},
                                },
                                12 => ModGridConfig::AudioTap {
                                    source: perty_project::mod_grid::ModGridAudioTap::TrackSourceChannel {
                                        track: data.tracks[0].id(),
                                        position: perty_project::document::TapPosition::PreFader,
                                    },
                                },
                                _ => ModGridConfig::Module {
                                    definition: Box::new(data.instruments[0].patch.graph.nodes[0].definition.clone()),
                                    seed: None,
                                },
                            };
                        }
                    }
                }
                _ => unreachable!(),
            }
            data.mod_grids[0] = ModGridDefinition::try_from(grid).unwrap();
            let snapshot = capture(data, assets);
            let before = serde_json::to_string(snapshot.document()).unwrap();
            let result = owned_patch::compile(
                &snapshot,
                &requests(&snapshot),
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
            );
            // Cases 0, 1, 2, 4, 5, 6, 8, 11, 12 are valid general Mod Grids (now supported);
            // cases 3 (Master.pan), 7/9 (static master base > 2.0), 10 (ThisTrackPitch), and
            // 13 (voice-only Oscillator module) still refuse explicitly.
            let should_refuse = matches!(case, 3 | 7 | 9 | 10 | 13);
            if should_refuse {
                use owned_patch::ModGridRefusal as Refusal;
                let Err(owned_patch::Fault::ModGrid { refusal, .. }) = result else {
                    panic!("case {case} must refuse");
                };
                let expected = match case {
                    3 => Refusal::Parameter("pan".into()),
                    7 | 9 => Refusal::MasterVolume,
                    10 => Refusal::TrackPitch,
                    _ => Refusal::ModuleKind,
                };
                assert_eq!(refusal, expected, "case {case}");
            } else {
                assert!(
                    result.is_ok(),
                    "case {case} should compile via general Mod Grids: {:?}",
                    result.err()
                );
            }
            assert_eq!(serde_json::to_string(snapshot.document()).unwrap(), before);
        }
    }

    #[test]
    fn static_macro_master_survives_independent_namespace_copy() {
        use perty_project::authoring::copy::{
            CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits,
        };
        let (data, assets) = source(0.25, 0.5, 0.5);
        let source = capture(data, assets);
        let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
        let owner = registry
            .copy_independent_with(
                source.clone(),
                &[],
                CopyLimits {
                    selected_entities: CopyEntityCount::new(1000),
                    binding_choices: CopyChoiceCount::new(1000),
                    captured_document_bytes: CopyByteCount::new(1_000_000),
                    prepared_document_bytes: CopyByteCount::new(1_000_000),
                    referenced_asset_bytes: CopyByteCount::new(1_000_000),
                },
                |bytes| {
                    bytes.fill(91);
                    Ok(())
                },
                |bytes| {
                    bytes.fill(92);
                    Ok(())
                },
            )
            .unwrap();
        let copied = owner.snapshot();
        assert_ne!(
            source.document().data().allocation.namespace(),
            copied.document().data().allocation.namespace()
        );
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            assert_eq!(
                render(&compile(&source, policy), 1024),
                render(&compile(&copied, policy), 1024)
            );
        }
    }
}
