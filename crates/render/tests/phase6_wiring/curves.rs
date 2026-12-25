//! Filter resonance, tempo ramps and bar phase.
use super::*;

#[test]
fn review_reread_filter_resonance_curves_tick_ramps_and_bar_phase_meter() {
    use perty_engine::{
        profile::HostProfile,
        quantities::{ChannelLayout, SampleRate},
        schedule::exact::ExactCompiledPayload,
        time::FrameCount,
    };
    use perty_project::{
        occurrence::{PlacementPass, TransportPass},
        placement_source::PlacementSourceRequest,
        transport::{BeatDenominator, BeatsPerBar, Meter, MeterChange},
    };
    use perty_render::owned_patch;

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();
    let filter_id = base_cand.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;

    // 1. Native filter resonance automation maps to normalized [0, 1] (0.0, 0.5, 1.0).
    let mut res_cand = base_cand.clone();
    let auth = AllocationAuthority::open(res_cand.allocation.clone());
    let mut batch = auth.begin();
    let lane_id = batch.allocate().unwrap();
    res_cand.automation.push(ProjectAutomationLane {
        id: lane_id,
        target: AbsoluteTarget {
            owner: TargetOwner::Node(filter_id),
            parameter: ParameterSelector::Native(
                ParameterKey::try_from("resonance".to_owned()).unwrap(),
            ),
        },
        points: vec![
            AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(0.0).unwrap(),
                curve: AutomationCurve::Step,
            },
            AutomationPoint {
                at: SongTick::new(960),
                value: UnitValue::try_from(0.5).unwrap(),
                curve: AutomationCurve::Step,
            },
            AutomationPoint {
                at: SongTick::new(1920),
                value: UnitValue::try_from(1.0).unwrap(),
                curve: AutomationCurve::Step,
            },
        ],
    });
    res_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let res_snap = registry.open(res_cand, assets.clone()).unwrap().snapshot();
    let pat_place_id = res_snap
        .document()
        .data()
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(pp) => Some(pp.id),
            Placement::Automation(_) => None,
        })
        .unwrap();
    let req = PlacementSourceRequest::new(
        pat_place_id,
        PlacementPass::new(0),
        TransportPass::new(0),
        SongTick::new(3840),
    );
    let host = HostProfile::harness(
        SampleRate::DVD_QUALITY,
        FrameCount::new(1024),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let res_prog = owned_patch::compile(
        &res_snap,
        &[req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let res_vals: Vec<f32> = res_prog
        .notes()
        .stream()
        .events()
        .iter()
        .filter_map(|e| match e.payload() {
            ExactCompiledPayload::SetParameter { value, .. } => Some(value.as_f32()),
            _ => None,
        })
        .collect();
    assert_eq!(
        res_vals,
        vec![0.0, 0.5, 1.0],
        "filter resonance automation must emit normalized [0, 0.5, 1.0]"
    );

    // 2. Mod Grid targeting native filter resonance uses NormalizedAdditive and compiles cleanly.
    let mut mod_res_cand = base_cand.clone();
    let auth = AllocationAuthority::open(mod_res_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let mn = batch.allocate().unwrap();
    let tn = batch.allocate().unwrap();
    let en = batch.allocate().unwrap();
    mod_res_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Filter Res Mod".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: vec![
                ModGridNode {
                    id: mn,
                    description: "M".into(),
                    config: ModGridConfig::Macro {
                        name: "M".into(),
                        value: UnitValue::try_from(0.5).unwrap(),
                    },
                },
                ModGridNode {
                    id: tn,
                    description: "Res".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Node(filter_id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("resonance".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(0.5_f32).unwrap(),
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
    mod_res_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let mod_res_snap = registry
        .open(mod_res_cand, assets.clone())
        .unwrap()
        .snapshot();
    assert!(
        ArrangementPreview::prepare(&mod_res_snap, DeviceSampleRate::DVD_QUALITY, || false).is_ok(),
        "Mod Grid targeting filter resonance must compile with NormalizedAdditive"
    );

    // 3. Clipped S-curve segment (0..960 truncated at 480) preserves exact prefix value 0.15625
    //    at tick 240 (NOT 0.25 from re-evaluating S-curve over shortened span).
    let mut scurve_cand = base_cand.clone();
    scurve_cand.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    scurve_cand.transport.tempo_changes.clear();
    let auth = AllocationAuthority::open(scurve_cand.allocation.clone());
    let mut batch = auth.begin();
    let clip_id = batch.allocate().unwrap();
    let lane_id = batch.allocate().unwrap();
    let track_id = batch.allocate().unwrap();
    let place_id = batch.allocate().unwrap();
    scurve_cand.automation_clips.push(AutomationClip {
        id: clip_id,
        name: "Clipped SCurve".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![],
        lanes: vec![ClipLane {
            id: lane_id,
            target: RelativeTarget::ThisTarget(ParameterSelector::Native(
                ParameterKey::try_from("volume".to_owned()).unwrap(),
            )),
            points: vec![
                ClipPoint {
                    at: ClipTick::new(0),
                    value: UnitValue::try_from(0.0).unwrap(),
                    curve: AutomationCurve::SCurve,
                },
                ClipPoint {
                    at: ClipTick::new(960),
                    value: UnitValue::try_from(1.0).unwrap(),
                    curve: AutomationCurve::Step,
                },
            ],
        }],
    });
    scurve_cand.tracks.push(Track::Automation(AutomationTrack {
        id: track_id,
        metadata: TrackMetadata {
            name: "SCurve Track".into(),
            description: String::new(),
            color: ProjectColor::new([100, 100, 100, 255]),
        },
        enabled: true,
        target: Some(TargetOwner::Bus(scurve_cand.master.id)),
        automation: Vec::new(),
    }));
    scurve_cand
        .placements
        .push(Placement::Automation(AutomationPlacement {
            id: place_id,
            track: track_id,
            clip: clip_id,
            start: SongTick::new(0),
            length_override: Some(perty_project::notes::TickSpan::new(480)),
            loop_mode: LoopMode::Clip,
            node_bindings: vec![],
        }));
    scurve_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let scurve_snap = registry
        .open(scurve_cand, assets.clone())
        .unwrap()
        .snapshot();
    let scurve_prog = owned_patch::compile(
        &scurve_snap,
        &[req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .unwrap();
    // At 120 BPM & 48kHz, tick 240 = 0.125 s = frame 6000. Nearest quantum sample (~6016) must
    // be close to TrimGain(0.15625) = 0.3125 (NOT TrimGain(0.25) = 0.5).
    let near_6000 = scurve_prog
        .notes()
        .stream()
        .events()
        .iter()
        .filter_map(|e| match e.payload() {
            ExactCompiledPayload::SetParameter { value, .. } => {
                Some((e.position().as_u64(), value.as_f32()))
            }
            _ => None,
        })
        .min_by_key(|(pos, _)| pos.abs_diff(6000))
        .unwrap();
    assert!(
        (near_6000.1 - 0.3125).abs() < 0.02,
        "clipped S-curve at tick 240 must match original curve (TrimGain(0.15625) ~= 0.3125, not 0.5), got {near_6000:?}"
    );

    // 4. Linear automation spanning a tempo change (120 BPM on 0..480, 60 BPM on 480..960)
    //    must reach 0.5 at tick 480 (frame 12000), NOT 1/3!
    let mut tempo_auto = base_cand.clone();
    tempo_auto.transport.default_tempo = TempoBpm::try_from(120.0).unwrap();
    tempo_auto.transport.tempo_changes = vec![TempoChange {
        at: SongTick::new(480),
        bpm: TempoBpm::try_from(60.0).unwrap(),
        shape: TempoShape::Step,
    }];
    let auth = AllocationAuthority::open(tempo_auto.allocation.clone());
    let mut batch = auth.begin();
    let lane_id = batch.allocate().unwrap();
    tempo_auto.automation.push(ProjectAutomationLane {
        id: lane_id,
        target: AbsoluteTarget {
            owner: TargetOwner::Bus(tempo_auto.master.id),
            parameter: ParameterSelector::Native(
                ParameterKey::try_from("volume".to_owned()).unwrap(),
            ),
        },
        points: vec![
            AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(0.0).unwrap(),
                curve: AutomationCurve::Linear,
            },
            AutomationPoint {
                at: SongTick::new(960),
                value: UnitValue::try_from(1.0).unwrap(),
                curve: AutomationCurve::Step,
            },
        ],
    });
    tempo_auto.allocation = batch.candidate_snapshot(&auth).unwrap();
    let tempo_snap = registry
        .open(tempo_auto, assets.clone())
        .unwrap()
        .snapshot();
    let tempo_prog = owned_patch::compile(
        &tempo_snap,
        &[req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .unwrap();
    // At 120 BPM & 48kHz, tick 480 = 0.25 s = frame 12000; TrimGain(0.5) = 1.0 (not TrimGain(1/3) = 0.667).
    let at_tempo_change = tempo_prog
        .notes()
        .stream()
        .events()
        .iter()
        .filter_map(|e| match e.payload() {
            ExactCompiledPayload::SetParameter { value, .. } => {
                Some((e.position().as_u64(), value.as_f32()))
            }
            _ => None,
        })
        .min_by_key(|(pos, _)| pos.abs_diff(12_000))
        .unwrap();
    assert!(
        (at_tempo_change.1 - 1.0).abs() < 0.02,
        "linear automation across 120->60 BPM at tick 480 must be TrimGain(0.5) ~= 1.0 (not 0.667), got {at_tempo_change:?}"
    );

    // 5. BarPhase respects 3/4 meter (compiles with bar_beats=3.0) and explicitly refuses meter_changes.
    let mut bar_cand = base_cand;
    bar_cand.transport.default_meter = Meter {
        numerator: BeatsPerBar::try_from(3_u16).unwrap(),
        denominator: BeatDenominator::try_from(4_u16).unwrap(),
    };
    let auth = AllocationAuthority::open(bar_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let bn = batch.allocate().unwrap();
    let tn = batch.allocate().unwrap();
    let en = batch.allocate().unwrap();
    bar_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "BarPhase 3/4".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: vec![
                ModGridNode {
                    id: bn,
                    description: "BarPhase".into(),
                    config: ModGridConfig::Transport {
                        source: ModTransportSource::BarPhase,
                    },
                },
                ModGridNode {
                    id: tn,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(bar_cand.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(0.5_f32).unwrap(),
                        combine: ModCombine::Add,
                    },
                },
            ],
            edges: vec![ModGridEdge {
                id: en,
                from: GraphEndpoint {
                    node: bn,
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
    bar_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let bar_34_snap = registry
        .open(bar_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let bar_34_prog = owned_patch::compile(
        &bar_34_snap,
        &[req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let has_34_clock = bar_34_prog.lowered_nodes().iter().any(|n| {
        matches!(
            n.kind(),
            perty_engine::ir::IrNodeKind::TransportClock {
                source: perty_engine::ir::TransportClockSource::BarPhase,
                bar_beats,
                ..
            } if (bar_beats.as_f64() - 3.0).abs() < 1e-9
        )
    });
    assert!(
        has_34_clock,
        "BarPhase in 3/4 must lower TransportClock with bar_beats == 3.0"
    );

    // Adding a dynamic meter change must be explicitly refused for BarPhase.
    bar_cand.transport.meter_changes.push(MeterChange {
        at: SongTick::new(960),
        meter: Meter {
            numerator: BeatsPerBar::try_from(4_u16).unwrap(),
            denominator: BeatDenominator::try_from(4_u16).unwrap(),
        },
    });
    let bar_dyn_snap = registry.open(bar_cand, assets).unwrap().snapshot();
    assert!(
        ArrangementPreview::prepare(&bar_dyn_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .is_err(),
        "BarPhase with dynamic meter_changes must be explicitly refused"
    );
}
