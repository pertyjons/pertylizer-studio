//! Faults found in the third review round.
use super::*;

#[test]
fn round3_review_regressions() {
    use perty_engine::{
        compile::{RenderConfig, compile},
        ir::{
            ExecutionScope, GraphIr, IrNodeKind, NodeId as CoreNode, PlanDeclarations, PortId,
            SignalDomain,
        },
        profile::HostProfile,
        quantities::{Amplitude, ChannelLayout, NodeCount, NormalizedValue, SampleRate},
        render::{AudioBlockMut, Renderer},
        schedule::exact::{ExactCompiledPayload, notes::ExactNoteEventCount},
        stream::StreamControl,
        tempo::{Bpm, TempoMap},
        time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
        voice::{EuclideanSettings, StepCount},
    };
    use perty_project::{
        mod_grid::ModModuleSeed,
        occurrence::{PlacementPass, TransportPass},
        placement_source::PlacementSourceRequest,
    };
    use perty_render::owned_patch;

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let host = HostProfile::harness(
        SampleRate::DVD_QUALITY,
        FrameCount::new(1024),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let first_pat_place = base_cand
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(pp) => Some(pp.id),
            _ => None,
        })
        .unwrap();
    let req = PlacementSourceRequest::new(
        first_pat_place,
        PlacementPass::new(0),
        TransportPass::new(0),
        SongTick::new(3840),
    );
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();

    // 1. Overlapping automation ramps (> compiled_event_share/2 concurrent lanes) must
    //    stagger across quanta so no single ramp quantum exceeds compiled_event_share.
    let mut stagger_cand = base_cand.clone();
    let filter_id = stagger_cand.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;
    let auth = AllocationAuthority::open(stagger_cand.allocation.clone());
    let mut batch = auth.begin();
    let targets = [
        (
            TargetOwner::Node(filter_id),
            ParameterKey::try_from("cutoff".to_owned()).unwrap(),
        ),
        (
            TargetOwner::Node(filter_id),
            ParameterKey::try_from("resonance".to_owned()).unwrap(),
        ),
        (
            TargetOwner::Bus(stagger_cand.master.id),
            ParameterKey::try_from("volume".to_owned()).unwrap(),
        ),
    ];
    for i in 0..40_u64 {
        let (owner, key) = targets[(i as usize) % targets.len()].clone();
        let lane_id = batch.allocate().unwrap();
        let start_tick = 10 + i * 20;
        stagger_cand.automation.push(ProjectAutomationLane {
            id: lane_id,
            target: AbsoluteTarget {
                owner,
                parameter: ParameterSelector::Native(key),
            },
            points: vec![
                AutomationPoint {
                    at: SongTick::new(start_tick),
                    value: UnitValue::try_from(0.2).unwrap(),
                    curve: AutomationCurve::Linear,
                },
                AutomationPoint {
                    at: SongTick::new(1900),
                    value: UnitValue::try_from(0.8).unwrap(),
                    curve: AutomationCurve::Step,
                },
            ],
        });
    }
    stagger_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let stagger_snap = registry
        .open(stagger_cand, assets.clone())
        .unwrap()
        .snapshot();
    let stagger_prog = owned_patch::compile(
        &stagger_snap,
        &[req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .expect("40 overlapping automation ramps must stagger cleanly within compiled_event_share");
    let has_staggered_quanta = stagger_prog
        .notes()
        .stream()
        .events()
        .iter()
        .filter(|e| matches!(e.payload(), ExactCompiledPayload::SetParameter { .. }))
        .map(|e| e.position().as_u64() / 128)
        .any(|q| q % 2 == 1);
    assert!(
        has_staggered_quanta,
        "staggered automation ramps must populate odd quanta as well as even quanta"
    );

    // 2. Tight limits.notes.events with a ramping automation lane + projected notes must reserve
    //    the note-event budget so ramps never starve projected notes.
    let mut tight_cand = base_cand.clone();
    let auth = AllocationAuthority::open(tight_cand.allocation.clone());
    let mut batch = auth.begin();
    let lane_id = batch.allocate().unwrap();
    tight_cand.automation.push(ProjectAutomationLane {
        id: lane_id,
        target: AbsoluteTarget {
            owner: TargetOwner::Bus(tight_cand.master.id),
            parameter: ParameterSelector::Native(
                ParameterKey::try_from("volume".to_owned()).unwrap(),
            ),
        },
        points: vec![
            AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(0.25).unwrap(),
                curve: AutomationCurve::Linear,
            },
            AutomationPoint {
                at: SongTick::new(1920),
                value: UnitValue::try_from(0.75).unwrap(),
                curve: AutomationCurve::Step,
            },
        ],
    });
    tight_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let tight_snap = registry
        .open(tight_cand, assets.clone())
        .unwrap()
        .snapshot();
    let mut tight_limits = test_limits(host);
    tight_limits.notes.events = ExactNoteEventCount::new(40);
    let tight_prog = owned_patch::compile(
        &tight_snap,
        &[req],
        host,
        tight_limits,
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .expect("automation ramp must reserve note budget under tight limits.notes.events");
    assert!(
        tight_prog.notes().stream().events().len() <= 40,
        "total note + automation events must fit within tight limit"
    );

    // 3. NativeLimits (graph_nodes) must bound Mod Grid expansion.
    let mut mg_limit_cand = base_cand.clone();
    let auth = AllocationAuthority::open(mg_limit_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let mut mg_nodes = Vec::new();
    for _ in 0..12 {
        mg_nodes.push(ModGridNode {
            id: batch.allocate().unwrap(),
            description: "Macro".into(),
            config: ModGridConfig::Macro {
                name: "M".into(),
                value: UnitValue::try_from(0.5).unwrap(),
            },
        });
    }
    mg_limit_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Many macros".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: mg_nodes,
            edges: Vec::new(),
        })
        .unwrap(),
    );
    mg_limit_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let mg_limit_snap = registry
        .open(mg_limit_cand, assets.clone())
        .unwrap()
        .snapshot();
    let mut small_graph_limits = test_limits(host);
    small_graph_limits.graph_nodes = NodeCount::measured(15);
    assert!(
        matches!(
            owned_patch::compile(
                &mg_limit_snap,
                &[req],
                host,
                small_graph_limits,
                owned_patch::MixPolicy::FloatHeadroom,
            ),
            Err(owned_patch::Fault::Graph { .. })
        ),
        "Mod Grid expansion exceeding limits.graph_nodes must fail with Fault::Graph"
    );

    // 4. Seeded TuringMachine module inside a Mod Grid must be explicitly refused.
    let mut tm_cand = base_cand;
    let auth = AllocationAuthority::open(tm_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let tm_node = batch.allocate().unwrap();
    let tgt_node = batch.allocate().unwrap();
    let edge_id = batch.allocate().unwrap();
    tm_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Seeded TM".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: vec![
                ModGridNode {
                    id: tm_node,
                    description: "Seeded TuringMachine".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::TuringMachine(
                            TuringMachineDefinition {
                                length: TuringLength::try_from(8_u8).unwrap(),
                                mutation: UnitValue::try_from(0.25).unwrap(),
                                range: UnitValue::try_from(0.5).unwrap(),
                                scale: TuringScale::Chromatic,
                            },
                        )),
                        seed: Some(ModModuleSeed::new(42)),
                    },
                },
                ModGridNode {
                    id: tgt_node,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(tm_cand.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(0.25_f32).unwrap(),
                        combine: ModCombine::Add,
                    },
                },
            ],
            edges: vec![ModGridEdge {
                id: edge_id,
                from: GraphEndpoint {
                    node: tm_node,
                    port: port("pitch"),
                },
                to: GraphEndpoint {
                    node: tgt_node,
                    port: port("in"),
                },
            }],
        })
        .unwrap(),
    );
    tm_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let tm_snap = registry.open(tm_cand, assets).unwrap().snapshot();
    assert!(
        ArrangementPreview::prepare(&tm_snap, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "seeded TuringMachine in Mod Grid must be explicitly refused rather than discarding seed"
    );

    // 5. f64 Euclidean internal clock stays within 1 sample after ~60 seconds at 127 BPM (48 kHz).
    {
        let bpm = 127.0_f64;
        let sample_rate = 48_000.0_f64;
        let samples_per_step = sample_rate * 60.0 / (bpm * 4.0);
        let tempo_map =
            TempoMap::new(Bpm::new(bpm).unwrap(), &[], SampleRate::DVD_QUALITY).unwrap();
        // Validated TempoMap::beats_at uses the map's own rate and agrees with 127 BPM at 48 kHz.
        let one_sec_beats = tempo_map.beats_at(PlanPosition::new(48_000));
        assert!(
            (one_sec_beats - (127.0 / 60.0)).abs() < 1e-6,
            "TempoMap::beats_at(48000) at 127 BPM should be 127/60, got {one_sec_beats}"
        );
        let mono_profile = HostProfile::harness(
            SampleRate::DVD_QUALITY,
            FrameCount::new(256),
            ChannelLayout::Mono,
        )
        .unwrap();
        let ir = GraphIr::builder()
            .node(
                CoreNode::new(1),
                IrNodeKind::Euclidean {
                    settings: EuclideanSettings {
                        steps: StepCount::new(8),
                        pulses: StepCount::new(1),
                        rotation: StepCount::new(0),
                        swing: NormalizedValue::ZERO,
                        tempo: Bpm::new(bpm).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .node(
                CoreNode::new(2),
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                CoreNode::new(3),
                IrNodeKind::Amplifier,
                ExecutionScope::Global,
            )
            .node(CoreNode::new(4), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (CoreNode::new(2), PortId::FIRST),
                (CoreNode::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (CoreNode::new(1), PortId::FIRST),
                (CoreNode::new(3), PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (CoreNode::new(3), PortId::FIRST),
                (CoreNode::new(4), PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(PlanDeclarations {
                delay_clock: Some(std::sync::Arc::new(tempo_map)),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(mono_profile))
            .into_plan()
            .unwrap();
        let (_ctrl, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut block = [0.0_f32; QUANTUM_FRAMES as usize];
        let mut prev_high = false;
        let mut rising_edges: Vec<u64> = Vec::new();
        // Render 60 seconds = 2,880,000 samples = 45,000 quanta of 64 frames.
        for q in 0..45_000_u64 {
            renderer
                .render(
                    AudioBlockMut::new(&mut block, QUANTUM_FRAMES as usize, ChannelLayout::Mono)
                        .unwrap(),
                    perty_engine::render::TimedEvents::EMPTY,
                )
                .unwrap();
            for (i, &sample) in block.iter().enumerate() {
                let high = sample > 0.5;
                if high && !prev_high {
                    rising_edges.push(q * u64::from(QUANTUM_FRAMES) + i as u64);
                }
                prev_high = high;
            }
        }
        assert!(
            rising_edges.len() >= 63,
            "expected at least 63 Euclidean pulses in 60s, got {}",
            rising_edges.len()
        );
        let bar_idx = 62_usize;
        let expected_span = (bar_idx as f64 * 8.0 * samples_per_step).round() as u64;
        let actual_span = rising_edges[bar_idx] - rising_edges[0];
        assert!(
            actual_span.abs_diff(expected_span) <= 1,
            "Euclidean f64 clock drifted after ~60s at 127 BPM (first={}, last={}): expected span {expected_span}, got {actual_span}",
            rising_edges[0],
            rising_edges[bar_idx],
        );
    }

    // 6. Automation ramp whose budget cannot afford any interior interpolation refuses explicitly
    //    instead of silently collapsing to a step.
    {
        let mut starved_limits = test_limits(host);
        starved_limits.notes.events = ExactNoteEventCount::new(10);
        assert!(
            owned_patch::compile(
                &tight_snap,
                &[req],
                host,
                starved_limits,
                owned_patch::MixPolicy::FloatHeadroom,
            )
            .is_err(),
            "starved ramp budget must explicitly refuse rather than silently turning curve into step"
        );
    }

    // 7. Audition::prepare refuses non-foldable Mod Grids (e.g. two Macro->Master grids) instead
    //    of silently omitting them.
    {
        use perty_render::owned_patch::jobs::audition::{Audition, CutoffControls};
        let (mut cand, aud_assets) = decode_subtractive();
        let auth = AllocationAuthority::open(cand.allocation.clone());
        let mut batch = auth.begin();
        for name in ["M1", "M2"] {
            let gid = batch.allocate().unwrap();
            let mn = batch.allocate().unwrap();
            let tn = batch.allocate().unwrap();
            let en = batch.allocate().unwrap();
            cand.mod_grids.push(
                ModGridDefinition::try_from(ModGridCandidate {
                    version: ModGridVersion,
                    id: gid,
                    name: name.into(),
                    description: String::new(),
                    color: None,
                    scope: ModGridScope::Global,
                    assigned_tracks: Vec::new(),
                    nodes: vec![
                        ModGridNode {
                            id: mn,
                            description: "Macro".into(),
                            config: ModGridConfig::Macro {
                                name: name.into(),
                                value: UnitValue::try_from(0.5).unwrap(),
                            },
                        },
                        ModGridNode {
                            id: tn,
                            description: "Master vol".into(),
                            config: ModGridConfig::Target {
                                target: ModGridTarget::Absolute(AbsoluteTarget {
                                    owner: TargetOwner::Bus(cand.master.id),
                                    parameter: ParameterSelector::Native(
                                        ParameterKey::try_from("volume".to_owned()).unwrap(),
                                    ),
                                }),
                                amount: TargetRelativeDepth::try_from(0.25_f32).unwrap(),
                                combine: ModCombine::Add,
                            },
                        },
                    ],
                    edges: vec![ModGridEdge {
                        id: en,
                        from: GraphEndpoint {
                            node: mn,
                            port: port("out"),
                        },
                        to: GraphEndpoint {
                            node: tn,
                            port: port("in"),
                        },
                    }],
                })
                .unwrap(),
            );
        }
        cand.allocation = batch.candidate_snapshot(&auth).unwrap();
        let aud_snap = registry.open(cand, aud_assets).unwrap().snapshot();
        let inst_id = aud_snap.document().data().instruments[0].id;
        assert!(
            Audition::prepare(
                &aud_snap,
                inst_id,
                MidiNote::new(60).unwrap(),
                DeviceSampleRate::DVD_QUALITY,
                CutoffControls::Disabled,
            )
            .is_err(),
            "Audition::prepare must refuse non-foldable Mod Grids instead of silently omitting them"
        );
    }
}
