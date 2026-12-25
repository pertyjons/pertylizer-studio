//! Mod Grid master law, sends and identities.
use super::*;

#[test]
fn review_regression_mod_grid_master_law_disabled_sends_midi_channel_and_identities() {
    use perty_engine::{
        profile::HostProfile,
        quantities::{ChannelLayout, SampleRate},
        time::FrameCount,
    };
    use perty_project::document::InstrumentTrack;
    use perty_render::owned_patch;

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let port = |name: &str| PortKey::try_from(name.to_owned()).unwrap();

    // 1. Static Macro -> Master.volume fold vs runtime lowering (triggered by adding an unrelated
    //    second Mod Grid) must obey the exact same linear-additive law, even at base = 0.0.
    let mut static_cand = base_cand.clone();
    static_cand.master.volume = LinearGain::try_from(Gain::new(0.0).unwrap()).unwrap();
    let auth = AllocationAuthority::open(static_cand.allocation.clone());
    let mut batch = auth.begin();
    let g1 = batch.allocate().unwrap();
    let m1 = batch.allocate().unwrap();
    let t1 = batch.allocate().unwrap();
    let e1 = batch.allocate().unwrap();
    let master_id = static_cand.master.id;
    static_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: g1,
            name: "Master Macro".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: vec![
                ModGridNode {
                    id: m1,
                    description: "M".into(),
                    config: ModGridConfig::Macro {
                        name: "M".into(),
                        value: UnitValue::try_from(1.0).unwrap(),
                    },
                },
                ModGridNode {
                    id: t1,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(master_id),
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
                id: e1,
                from: GraphEndpoint {
                    node: m1,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: t1,
                    port: port("in"),
                },
            }],
        })
        .unwrap(),
    );
    static_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let static_snap = registry
        .open(static_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let static_audio =
        ArrangementPreview::prepare(&static_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(static_audio.stereo()) > 1e-3);

    // Add an unrelated empty second Mod Grid -> forces general runtime lowering.
    let mut general_cand = static_cand.clone();
    let auth2 = AllocationAuthority::open(general_cand.allocation.clone());
    let mut batch2 = auth2.begin();
    let g2 = batch2.allocate().unwrap();
    general_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: g2,
            name: "Unrelated Grid".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
        })
        .unwrap(),
    );
    general_cand.allocation = batch2.candidate_snapshot(&auth2).unwrap();
    let general_snap = registry
        .open(general_cand, assets.clone())
        .unwrap()
        .snapshot();
    let general_audio =
        ArrangementPreview::prepare(&general_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert_eq!(
        static_audio.stereo(),
        general_audio.stereo(),
        "static fold and runtime general Mod Grid must render bit-identical master gain"
    );

    // 2. MidiCc with ChannelRequest must be explicitly refused (never silently coerced to Omni).
    let mut cc_cand = base_cand.clone();
    let auth = AllocationAuthority::open(cc_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let cc_node = batch.allocate().unwrap();
    let tgt_node = batch.allocate().unwrap();
    let cc_edge = batch.allocate().unwrap();
    cc_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Channel CC".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Global,
            assigned_tracks: Vec::new(),
            nodes: vec![
                ModGridNode {
                    id: cc_node,
                    description: "CC74 ch2".into(),
                    config: ModGridConfig::MidiCc {
                        version: ModMidiCcVersion,
                        cc: perty_core::MidiCcNumber::new(74).unwrap(),
                        channel: ModMidiChannelSelection::ChannelRequest(
                            perty_project::mod_grid::ModMidiChannelRequest::new(2),
                        ),
                    },
                },
                ModGridNode {
                    id: tgt_node,
                    description: "Master vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Bus(cc_cand.master.id),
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
                id: cc_edge,
                from: GraphEndpoint {
                    node: cc_node,
                    port: port("out"),
                },
                to: GraphEndpoint {
                    node: tgt_node,
                    port: port("in"),
                },
            }],
        })
        .unwrap(),
    );
    cc_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let cc_snap = registry.open(cc_cand, assets.clone()).unwrap().snapshot();
    assert!(
        ArrangementPreview::prepare(&cc_snap, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "channel-specific Mod Grid MidiCc must be refused rather than coerced to Omni"
    );

    // 3. Channel mute modulation must not enable a disabled post-fader send.
    let srm_bytes =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document: srm_doc,
        assets: srm_assets,
        ..
    } = archive::decode(&mut Cursor::new(srm_bytes), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native archive");
    };
    let mut send_cand = srm_doc.candidate();
    let ch_id = send_cand.instruments[0].channel.id;
    send_cand.instruments[0].channel.mix.volume = UnitValue::try_from(0.0).unwrap();
    for t in &mut send_cand.tracks {
        if let Track::Instrument(it) = t {
            for s in &mut it.sends {
                s.pre_fader = false;
                s.enabled = false;
                s.level = UnitValue::try_from(1.0).unwrap();
            }
        }
    }
    let auth = AllocationAuthority::open(send_cand.allocation.clone());
    let mut batch = auth.begin();
    let gid = batch.allocate().unwrap();
    let mn = batch.allocate().unwrap();
    let tn = batch.allocate().unwrap();
    let en = batch.allocate().unwrap();
    send_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Neg Mute".into(),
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
                        value: UnitValue::try_from(1.0).unwrap(),
                    },
                },
                ModGridNode {
                    id: tn,
                    description: "Mute".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Absolute(AbsoluteTarget {
                            owner: TargetOwner::Channel(ch_id),
                            parameter: ParameterSelector::Native(
                                ParameterKey::try_from("mute".to_owned()).unwrap(),
                            ),
                        }),
                        amount: TargetRelativeDepth::try_from(-1.0_f32).unwrap(),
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
    send_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let send_snap = registry.open(send_cand, srm_assets).unwrap().snapshot();
    let send_audio =
        ArrangementPreview::prepare(&send_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        rms(send_audio.stereo()) < 1e-6,
        "negative channel mute modulation must not enable a disabled post-fader send, got {}",
        rms(send_audio.stereo())
    );

    // 4. Track-scoped Mod Grid assigned to two tracks produces distinct NativeModulationIdentity values.
    let mut two_cand = base_cand;
    let auth = AllocationAuthority::open(two_cand.allocation.clone());
    let mut batch = auth.begin();
    let t1_id = match &two_cand.tracks[0] {
        Track::Instrument(t) => t.id,
        _ => panic!("expected instrument track"),
    };
    let mut inst2 = two_cand.instruments[0].clone();
    inst2.id = batch.allocate().unwrap();
    inst2.channel.id = batch.allocate().unwrap();
    inst2.channel.inserts.id = batch.allocate().unwrap();
    inst2.channel.inserts.nodes.clear();
    inst2.channel.inserts.edges.clear();
    inst2.channel.insert_order.clear();
    inst2.patch.id = batch.allocate().unwrap();
    inst2.patch.graph.id = batch.allocate().unwrap();
    let mut node_map = std::collections::BTreeMap::new();
    for n in &mut inst2.patch.graph.nodes {
        let new_id = batch.allocate().unwrap();
        node_map.insert(n.id, new_id);
        n.id = new_id;
    }
    for e in &mut inst2.patch.graph.edges {
        e.id = batch.allocate().unwrap();
        e.from.node = node_map[&e.from.node];
        e.to.node = node_map[&e.to.node];
    }
    inst2.patch.graph.output = inst2.patch.graph.output.map(|mut ep| {
        ep.node = node_map[&ep.node];
        ep
    });
    let inst2_id = inst2.id;
    two_cand.instruments.push(inst2);
    let t2_id = batch.allocate().unwrap();
    let base_track = match &two_cand.tracks[0] {
        Track::Instrument(t) => t.clone(),
        _ => panic!("expected instrument track"),
    };
    two_cand.tracks.push(Track::Instrument(InstrumentTrack {
        id: t2_id,
        metadata: TrackMetadata {
            name: "Track 2".into(),
            description: String::new(),
            color: base_track.metadata.color,
        },
        instrument: Some(inst2_id),
        mix: base_track.mix,
        sends: Vec::new(),
        automation: Vec::new(),
    }));
    let base_pat = match &two_cand.placements[0] {
        Placement::Pattern(pp) => pp.clone(),
        _ => panic!("expected pattern placement"),
    };
    let p2_id = batch.allocate().unwrap();
    two_cand.placements.push(Placement::Pattern(
        perty_project::timeline::PatternPlacement {
            id: p2_id,
            track: t2_id,
            ..base_pat
        },
    ));
    let gid = batch.allocate().unwrap();
    let mn = batch.allocate().unwrap();
    let tn = batch.allocate().unwrap();
    let en = batch.allocate().unwrap();
    two_cand.mod_grids.push(
        ModGridDefinition::try_from(ModGridCandidate {
            version: ModGridVersion,
            id: gid,
            name: "Shared Track Grid".into(),
            description: String::new(),
            color: None,
            scope: ModGridScope::Track,
            assigned_tracks: vec![t1_id, t2_id],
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
                    description: "Track vol".into(),
                    config: ModGridConfig::Target {
                        target: ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(
                            MixParameter::Volume,
                        )),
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
    two_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let two_snap = registry.open(two_cand, assets).unwrap().snapshot();
    let host = HostProfile::harness(
        SampleRate::DVD_QUALITY,
        FrameCount::new(1024),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let pat_reqs: Vec<_> = two_snap
        .document()
        .data()
        .placements
        .iter()
        .filter_map(|p| match p {
            Placement::Pattern(pp) => Some(
                perty_project::placement_source::PlacementSourceRequest::new(
                    pp.id,
                    perty_project::occurrence::PlacementPass::new(0),
                    perty_project::occurrence::TransportPass::new(0),
                    SongTick::new(3840),
                ),
            ),
            Placement::Automation(_) => None,
        })
        .collect();
    let prog = owned_patch::compile(
        &two_snap,
        &pat_reqs,
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let ids: Vec<_> = prog.modulations().iter().map(|m| m.identity()).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(
        ids[0], ids[1],
        "track-scoped Mod Grid assigned to two tracks must emit distinct NativeModulationIdentity"
    );
}
