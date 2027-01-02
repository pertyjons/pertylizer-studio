//! General Mod Grids.
use super::*;
use perty_core::{midi::MidiCcNumber, units::Hertz};

#[test]
fn slice4_general_mod_grids() {
    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let baseline_snap = registry
        .open(base_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let baseline =
        ArrangementPreview::prepare(&baseline_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();

    // 1. Global Mod Grid: Transport(BeatPhase) -> Filter.cutoff + hosted LFO -> Channel.pan.
    let mut cand = base_cand.clone();
    let auth = AllocationAuthority::open(cand.allocation.clone());
    let mut batch = auth.begin();
    let filter_id = cand.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;
    let ch_id = cand.instruments[0].channel.id;
    let grid1_id = batch.allocate().unwrap();
    let tr_node = batch.allocate().unwrap();
    let tgt_cutoff = batch.allocate().unwrap();
    let lfo_node = batch.allocate().unwrap();
    let tgt_pan = batch.allocate().unwrap();
    let cc_node = batch.allocate().unwrap();
    let grid1 = ModGridDefinition::try_from(ModGridCandidate {
        id: grid1_id,
        name: "Global Mod".into(),
        description: String::new(),
        color: None,
        scope: ModGridScope::Global,
        assigned_tracks: vec![],
        nodes: vec![
            ModGridNode {
                id: tr_node,
                description: "BeatPhase".into(),
                config: ModGridConfig::Transport {
                    source: ModTransportSource::BeatPhase,
                },
            },
            ModGridNode {
                id: tgt_cutoff,
                description: "Cutoff target".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Absolute(AbsoluteTarget {
                        owner: TargetOwner::Node(filter_id),
                        parameter: ParameterSelector::Native(
                            ParameterKey::try_from("cutoff".to_owned()).unwrap(),
                        ),
                    }),
                    amount: TargetRelativeDepth::try_from(0.75_f32).unwrap(),
                },
            },
            ModGridNode {
                id: lfo_node,
                description: "Pan LFO".into(),
                config: ModGridConfig::Module {
                    definition: Box::new(NodeDefinition::Lfo(LfoDefinition {
                        waveform: LfoWaveform::Sine,
                        rate: ModulationRate::try_from(Hertz::new(4.0).unwrap()).unwrap(),
                        depth: UnitValue::try_from(1.0).unwrap(),
                        phase: PhaseCycle::try_from(0.0_f32).unwrap(),
                        tempo_sync: false,
                        sync_division: AuthoredBeatDivision::try_from(1.0_f32).unwrap(),
                        retrigger: false,
                        seed: GateSeed::new(42),
                    })),
                },
            },
            ModGridNode {
                id: tgt_pan,
                description: "Pan target".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Absolute(AbsoluteTarget {
                        owner: TargetOwner::Channel(ch_id),
                        parameter: ParameterSelector::Native(
                            ParameterKey::try_from("pan".to_owned()).unwrap(),
                        ),
                    }),
                    amount: TargetRelativeDepth::try_from(0.8_f32).unwrap(),
                },
            },
            ModGridNode {
                id: cc_node,
                description: "ModWheel".into(),
                config: ModGridConfig::MidiCc {
                    cc: MidiCcNumber::new(1).unwrap(),
                    channel: MidiChannelSelection::Omni {},
                },
            },
        ],
        edges: vec![
            ModGridEdge {
                id: batch.allocate().unwrap(),
                from: GraphEndpoint {
                    node: tr_node,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: tgt_cutoff,
                    port: port("in"),
                },
            },
            ModGridEdge {
                id: batch.allocate().unwrap(),
                from: GraphEndpoint {
                    node: lfo_node,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: tgt_pan,
                    port: port("in"),
                },
            },
        ],
    })
    .unwrap();
    // 2. Second grid (Track scope): Macro -> Relative(ThisTrackPerformanceMix(Volume)) with negative depth.
    let track0_id = cand.tracks[0].id();
    let grid2_id = batch.allocate().unwrap();
    let macro_node = batch.allocate().unwrap();
    let rel_tgt = batch.allocate().unwrap();
    let grid2 = ModGridDefinition::try_from(ModGridCandidate {
        id: grid2_id,
        name: "Track Attenuate".into(),
        description: String::new(),
        color: None,
        scope: ModGridScope::Track,
        assigned_tracks: vec![track0_id],
        nodes: vec![
            ModGridNode {
                id: macro_node,
                description: "Macro".into(),
                config: ModGridConfig::Macro {
                    name: "Trim".into(),
                    value: UnitValue::try_from(0.5).unwrap(),
                },
            },
            ModGridNode {
                id: rel_tgt,
                description: "Rel vol".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(
                        MixParameter::Volume,
                    )),
                    amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                },
            },
        ],
        edges: vec![ModGridEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: macro_node,
                port: port("out"),
            },
            to: GraphEndpoint {
                node: rel_tgt,
                port: port("in"),
            },
        }],
    })
    .unwrap();
    cand.mod_grids.push(grid1);
    cand.mod_grids.push(grid2);
    cand.allocation = batch.candidate_snapshot(&auth).unwrap();

    let multi_snap = registry.open(cand, assets.clone()).unwrap().snapshot();
    let multi_audio =
        ArrangementPreview::prepare(&multi_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    // LFO modulating channel pan must create stereo L/R divergence!
    let lr_diff = multi_audio
        .stereo()
        .iter()
        .map(|f| (f[0] - f[1]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        lr_diff > 1e-2,
        "Mod Grid LFO -> Channel.pan must create audible stereo separation, max L-R={lr_diff}"
    );
    assert!(
        rms(multi_audio.stereo()) < rms(baseline.stereo()),
        "Track-scope Mod Grid negative volume macro must attenuate RMS"
    );

    // Each output of a grid can be rendered by itself, before its depth is applied.
    let signal = |node, track| {
        let target = ObservationTarget::ModGridSignal {
            node,
            output: port("out"),
            track,
        };
        ArrangementPreview::prepare_at(&multi_snap, DeviceSampleRate::DVD_QUALITY, &target, || {
            false
        })
        .map(Option::unwrap)
    };
    let lfo = signal(lfo_node, None).unwrap();
    assert_eq!(lfo.stereo().len(), multi_audio.stereo().len());
    // The output is one quantum behind the signals.
    let quantum = 64;
    let period = 48_000 / 4;
    let start = quantum + period / 4;
    let peak = lfo.stereo()[start][0];
    assert!(
        (peak - 1.).abs() < 0.01,
        "a sine LFO peaks at 1, got {peak}"
    );
    let trough = lfo.stereo()[start + period / 2][0];
    assert!((trough + 1.).abs() < 0.01, "and falls to -1, got {trough}");
    assert!((lfo.stereo()[start + period][0] - peak).abs() < 1e-3);
    let trim = signal(macro_node, Some(track0_id)).unwrap();
    assert!(trim.stereo().iter().all(|frame| *frame == [0.5; 2]));
    // A track-scoped grid has no copy without a track.
    assert!(signal(macro_node, None).is_err());

    // 3. AudioTap -> same channel volume (PreviousQuantum feedback-free self-ducking).
    let mut tap_cand = base_cand.clone();
    let auth = AllocationAuthority::open(tap_cand.allocation.clone());
    let mut batch = auth.begin();
    let tap_grid_id = batch.allocate().unwrap();
    let tap_node = batch.allocate().unwrap();
    let duck_tgt = batch.allocate().unwrap();
    let tap_grid = ModGridDefinition::try_from(ModGridCandidate {
        id: tap_grid_id,
        name: "Self Duck".into(),
        description: String::new(),
        color: None,
        scope: ModGridScope::Global,
        assigned_tracks: vec![],
        nodes: vec![
            ModGridNode {
                id: tap_node,
                description: "Tap".into(),
                config: ModGridConfig::AudioTap {
                    source: ModGridAudioTap::TrackSourceChannel {
                        track: track0_id,
                        position: TapPosition::PostFader,
                    },
                },
            },
            ModGridNode {
                id: duck_tgt,
                description: "Duck".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Absolute(AbsoluteTarget {
                        owner: TargetOwner::Channel(ch_id),
                        parameter: ParameterSelector::Native(
                            ParameterKey::try_from("volume".to_owned()).unwrap(),
                        ),
                    }),
                    amount: TargetRelativeDepth::try_from(-0.8_f32).unwrap(),
                },
            },
        ],
        edges: vec![ModGridEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: tap_node,
                port: port("out"),
            },
            to: GraphEndpoint {
                node: duck_tgt,
                port: port("in"),
            },
        }],
    })
    .unwrap();
    tap_cand.mod_grids.push(tap_grid);
    tap_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let tap_snap = registry.open(tap_cand, assets.clone()).unwrap().snapshot();
    let tap_audio = ArrangementPreview::prepare(&tap_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert!(
        rms(tap_audio.stereo()) < rms(baseline.stereo()) * 0.95,
        "AudioTap self-ducking must audibly reduce RMS: tap={} baseline={}",
        rms(tap_audio.stereo()),
        rms(baseline.stereo())
    );

    // 4. Unsupported target (ThisTrackPitch) refuses explicitly without silent drop.
    let mut bad_cand = base_cand;
    let auth = AllocationAuthority::open(bad_cand.allocation.clone());
    let mut batch = auth.begin();
    let bad_grid_id = batch.allocate().unwrap();
    let m_id = batch.allocate().unwrap();
    let t_id = batch.allocate().unwrap();
    let bad_grid = ModGridDefinition::try_from(ModGridCandidate {
        id: bad_grid_id,
        name: "Bad Pitch".into(),
        description: String::new(),
        color: None,
        scope: ModGridScope::Track,
        assigned_tracks: vec![track0_id],
        nodes: vec![
            ModGridNode {
                id: m_id,
                description: "M".into(),
                config: ModGridConfig::Macro {
                    name: "M".into(),
                    value: UnitValue::try_from(0.5).unwrap(),
                },
            },
            ModGridNode {
                id: t_id,
                description: "Pitch".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Relative(RelativeTarget::ThisTrackPitch),
                    amount: TargetRelativeDepth::try_from(0.5_f32).unwrap(),
                },
            },
        ],
        edges: vec![ModGridEdge {
            id: batch.allocate().unwrap(),
            from: GraphEndpoint {
                node: m_id,
                port: port("out"),
            },
            to: GraphEndpoint {
                node: t_id,
                port: port("in"),
            },
        }],
    })
    .unwrap();
    bad_cand.mod_grids.push(bad_grid);
    bad_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let bad_snap = registry.open(bad_cand, assets).unwrap().snapshot();
    plays_without(&bad_snap, "track pitch");
}

/// A project at a limit of its own plays as before, only without signals to observe.
#[test]
fn observation_never_refuses_a_project() {
    let (base, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let lfo = LfoDefinition {
        waveform: LfoWaveform::Sine,
        rate: ModulationRate::try_from(Hertz::new(4.0).unwrap()).unwrap(),
        depth: UnitValue::try_from(1.0).unwrap(),
        phase: PhaseCycle::try_from(0.0_f32).unwrap(),
        tempo_sync: false,
        sync_division: AuthoredBeatDivision::try_from(1.0_f32).unwrap(),
        retrigger: false,
        seed: GateSeed::new(42),
    };
    // An output may have 64 cables, and a project 4096 nodes of its own.
    for (macros, cables, observed) in [(1, 63, true), (1, 64, false), (1025, 0, true)] {
        let mut candidate = base.clone();
        let auth = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = auth.begin();
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for _ in 0..macros {
            nodes.push(ModGridNode {
                id: batch.allocate().unwrap(),
                description: String::new(),
                config: ModGridConfig::Macro {
                    name: "M".into(),
                    value: UnitValue::try_from(0.5).unwrap(),
                },
            });
        }
        let source = nodes[0].id;
        for _ in 0..cables {
            let id = batch.allocate().unwrap();
            nodes.push(ModGridNode {
                id,
                description: String::new(),
                config: ModGridConfig::Module {
                    definition: Box::new(NodeDefinition::Lfo(lfo.clone())),
                },
            });
            edges.push(ModGridEdge {
                id: batch.allocate().unwrap(),
                from: GraphEndpoint {
                    node: source,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: id,
                    port: port("rate_cv"),
                },
            });
        }
        let grid = ModGridCandidate {
            id: batch.allocate().unwrap(),
            name: "Full".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            nodes,
            edges,
        };
        candidate.allocation = batch.candidate_snapshot(&auth).unwrap();
        candidate
            .mod_grids
            .push(ModGridDefinition::try_from(grid).unwrap());
        let snapshot = registry.open(candidate, assets.clone()).unwrap().snapshot();
        assert!(
            ArrangementPreview::prepare(&snapshot, rate, || false).is_ok(),
            "{macros} macros with {cables} cables play"
        );
        let target = ObservationTarget::ModGridSignal {
            node: source,
            output: port("out"),
            track: None,
        };
        let signal = ArrangementPreview::prepare_at(&snapshot, rate, &target, || false);
        assert_eq!(signal.is_ok(), observed, "{macros} macros, {cables} cables");
    }
}

#[test]
fn stage2d_mod_grid_audio_analysis_and_control_script_wiring() {
    use perty_core::{modulation::SlewShape, units::Milliseconds};
    use perty_project::{
        document::InstrumentTrack,
        native::{SlewLimiterDefinition, SlewTime},
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain},
    };
    use perty_render::owned_patch::jobs::ArrangementPlayback;

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();

    let baseline_snap = registry
        .open(base_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let baseline =
        ArrangementPreview::prepare(&baseline_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    // 1. Hosted Control YAMS script reading `in1` and `in2`, transport `beat`,
    //    and Track-scoped multi-track assignment (verifying canonical per-track identity).
    let mut cand = base_cand.clone();
    let auth = AllocationAuthority::open(cand.allocation.clone());
    let mut batch = auth.begin();
    let t1_id = cand.tracks[0].id();
    let base_track = match &cand.tracks[0] {
        Track::Instrument(t) => t.clone(),
        _ => panic!("expected instrument track"),
    };
    let t2_id = batch.allocate().unwrap();
    cand.tracks.push(Track::Instrument(InstrumentTrack {
        id: t2_id,
        metadata: TrackMetadata {
            name: "Track 2".into(),
            description: String::new(),
            color: base_track.metadata.color,
        },
        instrument: base_track.instrument,
        mix: base_track.mix,
        sends: Vec::new(),
        automation: Vec::new(),
    }));
    let base_pat = match &cand.placements[0] {
        Placement::Pattern(pp) => pp.clone(),
        _ => panic!("expected pattern placement"),
    };
    cand.placements.push(Placement::Pattern(
        perty_project::timeline::PatternPlacement {
            id: batch.allocate().unwrap(),
            track: t2_id,
            ..base_pat
        },
    ));

    let gid = batch.allocate().unwrap();
    let m1 = batch.allocate().unwrap();
    let m2 = batch.allocate().unwrap();
    let script_node = batch.allocate().unwrap();
    let script_state = batch.allocate().unwrap();
    let target_node = batch.allocate().unwrap();
    let script_def = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = (in1 + in2 + beat * 0.01) * 0.5".to_owned().into(),
        script_state,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            id: gid,
            name: "Multi-track Script".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Track,
            assigned_tracks: vec![t1_id, t2_id],
            nodes: vec![
                ModGridNode {
                    id: m1,
                    description: "A".into(),
                    config: ModGridConfig::Macro {
                        name: "A".into(),
                        value: UnitValue::try_from(0.4).unwrap(),
                    },
                },
                ModGridNode {
                    id: m2,
                    description: "B".into(),
                    config: ModGridConfig::Macro {
                        name: "B".into(),
                        value: UnitValue::try_from(0.6).unwrap(),
                    },
                },
                ModGridNode {
                    id: script_node,
                    description: "Control Script".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(script_def)),
                    },
                },
                ModGridNode {
                    id: target_node,
                    description: "Track vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(
                            MixParameter::Volume,
                        )),
                        amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                    },
                },
            ],
            edges: vec![
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: m1,
                        port: port("out"),
                    },
                    to: GraphEndpoint {
                        node: script_node,
                        port: port("in1"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: m2,
                        port: port("out"),
                    },
                    to: GraphEndpoint {
                        node: script_node,
                        port: port("in2"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: script_node,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: target_node,
                        port: port("in"),
                    },
                },
            ],
        })
        .unwrap(),
    );
    cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let script_snap = registry.open(cand, assets.clone()).unwrap().snapshot();
    let script_playback =
        ArrangementPlayback::prepare(&script_snap, DeviceSampleRate::DVD_QUALITY).unwrap();
    assert!(
        script_playback.parameter_warnings().is_empty(),
        "multi-track Mod Grid Control Script must compile cleanly: {:?}",
        script_playback.parameter_warnings()
    );
    let script_audio =
        ArrangementPreview::prepare(&script_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(script_audio.stereo()) > 1e-4);

    // 2. Indirect cycle through a non-script module (`SlewLimiter -> Script -> SlewLimiter`)
    //    is skipped cleanly with `Circle` rather than failing the arrangement compile.
    let mut cyc = base_cand;
    let auth = AllocationAuthority::open(cyc.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let slew_id = batch.allocate().unwrap();
    let scr_id = batch.allocate().unwrap();
    let scr_state = batch.allocate().unwrap();
    let tgt_id = batch.allocate().unwrap();
    let slew_def = SlewLimiterDefinition {
        rise: SlewTime::try_from(Milliseconds::new(10.0).unwrap()).unwrap(),
        fall: SlewTime::try_from(Milliseconds::new(10.0).unwrap()).unwrap(),
        link: true,
        shape: SlewShape::Exponential,
    };
    let scr_def = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = in1".to_owned().into(),
        scr_state,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    cyc.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            id: gid,
            name: "Script Cycle".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            nodes: vec![
                ModGridNode {
                    id: slew_id,
                    description: "Slew".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::SlewLimiter(slew_def)),
                    },
                },
                ModGridNode {
                    id: scr_id,
                    description: "Script".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(scr_def)),
                    },
                },
                ModGridNode {
                    id: tgt_id,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(cyc.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(0.25_f32).unwrap(),
                    },
                },
            ],
            edges: vec![
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: slew_id,
                        port: port("out"),
                    },
                    to: GraphEndpoint {
                        node: scr_id,
                        port: port("in1"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_id,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: slew_id,
                        port: port("in"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_id,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: tgt_id,
                        port: port("in"),
                    },
                },
            ],
        })
        .unwrap(),
    );
    cyc.allocation = batch.candidate_snapshot(&auth).unwrap();
    let cyc_snap = registry.open(cyc, assets.clone()).unwrap().snapshot();
    plays_without(&cyc_snap, "leads back to itself");
    assert!(rms(baseline.stereo()) > 1e-4);
}

#[test]
fn stage2d_mod_grid_script_seed_invariance_dependencies_and_upstream_failure() {
    use perty_core::{modulation::SlewShape, units::Milliseconds};
    use perty_project::{
        document::InstrumentTrack,
        native::{SlewLimiterDefinition, SlewTime},
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain},
    };

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();
    let baseline_snap = registry
        .open(base_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let baseline =
        ArrangementPreview::prepare(&baseline_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    // 1. Track-scoped `rand()` Control Script: reversing `assigned_tracks` AND adding an
    //    unrelated module before it must produce bit-identical audio (layout-independent seeds).
    let mut build_rand_two_tracks = |reverse_tracks: bool, extra_macro: bool| {
        let mut cand = base_cand.clone();
        let auth = AllocationAuthority::open(cand.allocation.clone());
        let mut batch = auth.begin();
        let t1 = cand.tracks[0].id();
        let base_track = match &cand.tracks[0] {
            Track::Instrument(t) => t.clone(),
            _ => panic!("expected instrument track"),
        };
        let t2 = batch.allocate().unwrap();
        cand.tracks.push(Track::Instrument(InstrumentTrack {
            id: t2,
            metadata: TrackMetadata {
                name: "Track 2".into(),
                description: String::new(),
                color: base_track.metadata.color,
            },
            instrument: base_track.instrument,
            mix: base_track.mix,
            sends: Vec::new(),
            automation: Vec::new(),
        }));
        let base_pat = match &cand.placements[0] {
            Placement::Pattern(pp) => pp.clone(),
            _ => panic!("expected pattern placement"),
        };
        cand.placements.push(Placement::Pattern(
            perty_project::timeline::PatternPlacement {
                id: batch.allocate().unwrap(),
                track: t2,
                ..base_pat
            },
        ));
        let gid = batch.allocate().unwrap();
        let scr_id = batch.allocate().unwrap();
        let scr_state = batch.allocate().unwrap();
        let tgt_id = batch.allocate().unwrap();
        let extra_id = batch.allocate().unwrap();
        let scr = ScriptDefinition::new(
            ScriptDomain::Control,
            "out1 = rand()".to_owned().into(),
            scr_state,
            ScriptParameterState::empty(),
            ScriptBindingTable::empty(),
        );
        let mut nodes = Vec::new();
        if extra_macro {
            nodes.push(ModGridNode {
                id: extra_id,
                description: "Extra".into(),
                config: ModGridConfig::Macro {
                    name: "Extra".into(),
                    value: UnitValue::try_from(0.25).unwrap(),
                },
            });
        }
        nodes.extend([
            ModGridNode {
                id: scr_id,
                description: "Rand".into(),
                config: ModGridConfig::Module {
                    definition: Box::new(NodeDefinition::Script(scr)),
                },
            },
            ModGridNode {
                id: tgt_id,
                description: "Track vol".into(),
                config: ModGridConfig::Target {
                    target: ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(
                        MixParameter::Volume,
                    )),
                    amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                },
            },
        ]);
        let assigned_tracks = if reverse_tracks {
            vec![t2, t1]
        } else {
            vec![t1, t2]
        };
        cand.mod_grids.push(
            ModGridDefinition::try_from(ModGridCandidate {
                id: gid,
                name: "Rand Track Grid".into(),
                description: String::new(),
                color: None,
                scope: ModGridScope::Track,
                assigned_tracks,
                nodes,
                edges: vec![ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_id,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: tgt_id,
                        port: port("in"),
                    },
                }],
            })
            .unwrap(),
        );
        cand.allocation = batch.candidate_snapshot(&auth).unwrap();
        let snap = registry.open(cand, assets.clone()).unwrap().snapshot();
        ArrangementPreview::prepare(&snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap()
    };
    let rand_fwd = build_rand_two_tracks(false, false);
    let rand_rev_shifted = build_rand_two_tracks(true, true);
    assert_eq!(
        rand_fwd.stereo(),
        rand_rev_shifted.stereo(),
        "Track-scoped script rand() seeds must be invariant to track order and IR node numbering"
    );

    // 2. Failed upstream script (reading forbidden `velocity`) must report the specific input
    //    refusal AND omit the downstream `out1 = 1 - in1` script (no unintended modulation).
    let mut bad_up = base_cand.clone();
    let auth = AllocationAuthority::open(bad_up.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let scr_a = batch.allocate().unwrap();
    let st_a = batch.allocate().unwrap();
    let scr_b = batch.allocate().unwrap();
    let st_b = batch.allocate().unwrap();
    let tgt = batch.allocate().unwrap();
    let def_a = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = velocity".to_owned().into(),
        st_a,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    let def_b = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = 1 - in1".to_owned().into(),
        st_b,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    bad_up.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            id: gid,
            name: "Bad Upstream".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            nodes: vec![
                ModGridNode {
                    id: scr_a,
                    description: "A".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(def_a)),
                    },
                },
                ModGridNode {
                    id: scr_b,
                    description: "B".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(def_b)),
                    },
                },
                ModGridNode {
                    id: tgt,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(bad_up.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                    },
                },
            ],
            edges: vec![
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_a,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: scr_b,
                        port: port("in1"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_b,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: tgt,
                        port: port("in"),
                    },
                },
            ],
        })
        .unwrap(),
    );
    bad_up.allocation = batch.candidate_snapshot(&auth).unwrap();
    let bad_snap = registry.open(bad_up, assets.clone()).unwrap().snapshot();
    plays_without(&bad_snap, "reads velocity");
    let bad_audio = ArrangementPreview::prepare(&bad_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert_eq!(
        bad_audio.stereo(),
        baseline.stereo(),
        "failed upstream script must leave downstream `1 - in1` script omitted instead of emitting modulation"
    );

    // 3. Reverse-authored script-to-script chain through an intermediate SlewLimiter
    //    (`Script B` listed before `Script A`) + unread retained cable back from `Script B` to
    //    `Script A.in1` (`Script A` only writes `out1 = 0.5`) must compile cleanly without a
    //    false cycle!
    let mut rev_chain = base_cand.clone();
    let auth = AllocationAuthority::open(rev_chain.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let scr_b = batch.allocate().unwrap();
    let st_b = batch.allocate().unwrap();
    let slew = batch.allocate().unwrap();
    let scr_a = batch.allocate().unwrap();
    let st_a = batch.allocate().unwrap();
    let tgt = batch.allocate().unwrap();
    let slew_def = SlewLimiterDefinition {
        rise: SlewTime::try_from(Milliseconds::new(5.0).unwrap()).unwrap(),
        fall: SlewTime::try_from(Milliseconds::new(5.0).unwrap()).unwrap(),
        link: true,
        shape: SlewShape::Exponential,
    };
    let def_a = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = 0.5".to_owned().into(),
        st_a,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    let def_b = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = in1".to_owned().into(),
        st_b,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    rev_chain.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            id: gid,
            name: "Reverse Chain".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            nodes: vec![
                // Listed in reverse dependency order: B -> Slew -> A.
                ModGridNode {
                    id: scr_b,
                    description: "B".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(def_b)),
                    },
                },
                ModGridNode {
                    id: slew,
                    description: "Slew".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::SlewLimiter(slew_def)),
                    },
                },
                ModGridNode {
                    id: scr_a,
                    description: "A".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(def_a)),
                    },
                },
                ModGridNode {
                    id: tgt,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(rev_chain.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                    },
                },
            ],
            edges: vec![
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_a,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: slew,
                        port: port("in"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: slew,
                        port: port("out"),
                    },
                    to: GraphEndpoint {
                        node: scr_b,
                        port: port("in1"),
                    },
                },
                // Retained unread back-edge to `scr_a.in1` (scr_a doesn't read in1): must NOT
                // trigger a false cycle!
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_b,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: scr_a,
                        port: port("in1"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr_b,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: tgt,
                        port: port("in"),
                    },
                },
            ],
        })
        .unwrap(),
    );
    rev_chain.allocation = batch.candidate_snapshot(&auth).unwrap();
    let rev_snap = registry.open(rev_chain, assets.clone()).unwrap().snapshot();
    let rev_playback = perty_render::owned_patch::jobs::ArrangementPlayback::prepare(
        &rev_snap,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    assert!(
        rev_playback.parameter_warnings().is_empty(),
        "reverse chain with unread retained back-edge must compile with zero warnings: {:?}",
        rev_playback.parameter_warnings()
    );
    let rev_audio = ArrangementPreview::prepare(&rev_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert_ne!(
        rev_audio.stereo(),
        baseline.stereo(),
        "reverse script chain must modulate master volume"
    );

    // 4. Invalid upstream output port wired into a consumed script input (`1 - in1`) must report
    // the faulty cable AND omit the script rather than substituting 0.0 (Codex M2).
    let mut bad_port_cand = base_cand;
    let auth = AllocationAuthority::open(bad_port_cand.allocation.clone());
    let mut batch = auth.begin();
    let grid_id = batch.allocate().unwrap();
    let slew = batch.allocate().unwrap();
    let scr = batch.allocate().unwrap();
    let st_bad = batch.allocate().unwrap();
    let tgt = batch.allocate().unwrap();
    let slew_def = SlewLimiterDefinition {
        rise: SlewTime::try_from(Milliseconds::new(5.0).unwrap()).unwrap(),
        fall: SlewTime::try_from(Milliseconds::new(5.0).unwrap()).unwrap(),
        link: true,
        shape: SlewShape::Linear,
    };
    let scr_def = ScriptDefinition::new(
        ScriptDomain::Control,
        "out1 = 1.0 - in1".to_owned().into(),
        st_bad,
        ScriptParameterState::empty(),
        ScriptBindingTable::empty(),
    );
    bad_port_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            id: grid_id,
            name: "Bad port script".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: vec![],
            nodes: vec![
                ModGridNode {
                    id: slew,
                    description: "Slew".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::SlewLimiter(slew_def)),
                    },
                },
                ModGridNode {
                    id: scr,
                    description: "Inverted".into(),
                    config: ModGridConfig::Module {
                        definition: Box::new(NodeDefinition::Script(scr_def)),
                    },
                },
                ModGridNode {
                    id: tgt,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(bad_port_cand.master.id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("volume".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(-0.5_f32).unwrap(),
                    },
                },
            ],
            edges: vec![
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: slew,
                        port: port("nonexistent_port"),
                    },
                    to: GraphEndpoint {
                        node: scr,
                        port: port("in1"),
                    },
                },
                ModGridEdge {
                    id: batch.allocate().unwrap(),
                    from: GraphEndpoint {
                        node: scr,
                        port: port("out1"),
                    },
                    to: GraphEndpoint {
                        node: tgt,
                        port: port("in"),
                    },
                },
            ],
        })
        .unwrap(),
    );
    bad_port_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let bad_port_snap = registry.open(bad_port_cand, assets).unwrap().snapshot();
    let bad_port_pb = perty_render::owned_patch::jobs::ArrangementPlayback::prepare(
        &bad_port_snap,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    assert!(
        !bad_port_pb.parameter_warnings().is_empty(),
        "invalid upstream output port into consumed script input must emit a warning"
    );
    let bad_port_audio =
        ArrangementPreview::prepare(&bad_port_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert_eq!(
        bad_port_audio.stereo(),
        baseline.stereo(),
        "script with invalid consumed input cable must be omitted instead of emitting 1 - 0"
    );
}
