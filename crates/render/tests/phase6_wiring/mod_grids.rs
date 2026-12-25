//! General Mod Grids.
use super::*;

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
        version: ModGridVersion,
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
                    combine: ModCombine::Add,
                },
            },
            ModGridNode {
                id: lfo_node,
                description: "Pan LFO".into(),
                config: ModGridConfig::Module {
                    definition: Box::new(NodeDefinition::Lfo(LfoDefinition {
                        waveform: LfoWaveform::Sine,
                        rate: ModulationRate::try_from(perty_core::Hertz::new(4.0).unwrap())
                            .unwrap(),
                        depth: UnitValue::try_from(1.0).unwrap(),
                        phase: PhaseCycle::try_from(0.0_f32).unwrap(),
                        tempo_sync: false,
                        sync_division: AuthoredBeatDivision::try_from(1.0_f32).unwrap(),
                        retrigger: false,
                    })),
                    seed: None,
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
                    combine: ModCombine::Add,
                },
            },
            ModGridNode {
                id: cc_node,
                description: "ModWheel".into(),
                config: ModGridConfig::MidiCc {
                    version: ModMidiCcVersion,
                    cc: perty_core::MidiCcNumber::new(1).unwrap(),
                    channel: ModMidiChannelSelection::Omni {},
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
        version: ModGridVersion,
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
                    combine: ModCombine::Add,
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

    // 3. AudioTap -> same channel volume (PreviousQuantum feedback-free self-ducking).
    let mut tap_cand = base_cand.clone();
    let auth = AllocationAuthority::open(tap_cand.allocation.clone());
    let mut batch = auth.begin();
    let tap_grid_id = batch.allocate().unwrap();
    let tap_node = batch.allocate().unwrap();
    let duck_tgt = batch.allocate().unwrap();
    let tap_grid = ModGridDefinition::try_from(ModGridCandidate {
        version: ModGridVersion,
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
                    combine: ModCombine::Add,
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
        version: ModGridVersion,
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
                    combine: ModCombine::Add,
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
    assert!(
        ArrangementPreview::prepare(&bad_snap, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "ThisTrackPitch Mod Grid target must refuse explicitly"
    );
}
