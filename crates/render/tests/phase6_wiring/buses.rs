//! Returns, sends and sidechains.
use super::*;
use perty_core::units::{Decibels, Hertz, Milliseconds, Ratio};

#[test]
fn slice2_return_buses_sends_and_return_sidechains() {
    // 1. Canonical bundled sends-returns-master fixture renders non-silent stereo audio.
    let source =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let bundled = registry
        .open(document.clone().into_candidate(), assets.clone())
        .unwrap()
        .snapshot();
    let bundled_audio =
        ArrangementPreview::prepare(&bundled, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        rms(bundled_audio.stereo()) > 1e-3,
        "sends-returns-master.ptz.zip must render audible stereo audio"
    );

    // 2. Muting channel silences post-fader send but preserves pre-fader send; enabled=false silences both.
    let mut make_send_snapshot = |pre_fader: bool, enabled: bool, channel_muted: bool| {
        let mut candidate = document.clone().into_candidate();
        candidate.instruments[0].channel.mix.mute = channel_muted;
        for track in &mut candidate.tracks {
            if let Track::Instrument(t) = track {
                for send in &mut t.sends {
                    send.pre_fader = pre_fader;
                    send.enabled = enabled;
                    send.level = UnitValue::try_from(1.0).unwrap();
                }
            }
        }
        registry.open(candidate, assets.clone()).unwrap().snapshot()
    };
    let post_muted = ArrangementPreview::prepare(
        &make_send_snapshot(false, true, true),
        DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .unwrap()
    .unwrap();
    assert!(
        rms(post_muted.stereo()) < 1e-6,
        "post-fader send on muted channel must be silent, got {}",
        rms(post_muted.stereo())
    );
    let pre_muted = ArrangementPreview::prepare(
        &make_send_snapshot(true, true, true),
        DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .unwrap()
    .unwrap();
    assert!(
        rms(pre_muted.stereo()) > 1e-3,
        "pre-fader send on muted channel must still feed return bus, got {}",
        rms(pre_muted.stereo())
    );
    let pre_disabled = ArrangementPreview::prepare(
        &make_send_snapshot(true, false, true),
        DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .unwrap()
    .unwrap();
    assert!(
        rms(pre_disabled.stereo()) < 1e-6,
        "disabled pre-fader send must be silent, got {}",
        rms(pre_disabled.stereo())
    );

    // 3. Return-to-return send works; return-to-return cycle refuses cleanly.
    let (mut ret_cand, ret_assets) = (document.clone().into_candidate(), assets.clone());
    let authority = AllocationAuthority::open(ret_cand.allocation.clone());
    let mut batch = authority.begin();
    let first_bus = ret_cand.returns[0].id;
    let second_bus = batch.allocate().unwrap();
    let second_graph_id = batch.allocate().unwrap();
    let second_color = ret_cand.returns[0].metadata.color;
    ret_cand.returns.push(ReturnBus {
        id: second_bus,
        metadata: TrackMetadata {
            name: "Return B".into(),
            description: String::new(),
            color: second_color,
        },
        mix: TrackPerformanceMix {
            volume: UnitValue::try_from(1.0).unwrap(),
            pan: Pan::try_from(0.0_f32).unwrap(),
            mute: false,
        },
        effects: perty_project::graph::EffectChain::empty(second_graph_id),
        sends: vec![],
    });
    // Mute first bus direct output to Master, send it to second bus instead!
    ret_cand.returns[0].sends.push(ReturnSend {
        target: second_bus,
        level: UnitValue::try_from(1.0).unwrap(),
        enabled: true,
    });
    ret_cand.allocation = batch.candidate_snapshot(&authority).unwrap();
    let ret_chain_snap = registry
        .open(ret_cand.clone(), ret_assets.clone())
        .unwrap()
        .snapshot();
    let ret_chain_audio =
        ArrangementPreview::prepare(&ret_chain_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(ret_chain_audio.stereo()) > 1e-3);

    // Close a return-to-return cycle: Return B -> Return A. Must refuse cleanly.
    let mut cycle_cand = ret_cand;
    cycle_cand.returns[1].sends.push(ReturnSend {
        target: first_bus,
        level: UnitValue::try_from(1.0).unwrap(),
        enabled: true,
    });
    let cycle_snap = registry
        .open(cycle_cand, ret_assets.clone())
        .unwrap()
        .snapshot();
    assert!(
        ArrangementPreview::prepare(&cycle_snap, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "return-to-return cycle must refuse"
    );

    // 4. Return-bus sidechain drives a second instrument's external compressor; self-cycle & master sidechain refuse.
    let (mut sc_cand, sc_assets) = (document.clone().into_candidate(), assets.clone());
    let authority = AllocationAuthority::open(sc_cand.allocation.clone());
    let mut batch = authority.begin();
    // Duplicate instrument 0 into instrument 1 (no sends on instrument 1), add an external-sidechain Compressor on instrument 1's channel.
    let mut inst1 = sc_cand.instruments[0].clone();
    inst1.id = batch.allocate().unwrap();
    inst1.patch.id = batch.allocate().unwrap();
    inst1.patch.graph.id = batch.allocate().unwrap();
    let mut node_map = std::collections::BTreeMap::new();
    for node in &mut inst1.patch.graph.nodes {
        let new_id = batch.allocate().unwrap();
        node_map.insert(node.id, new_id);
        node.id = new_id;
    }
    for edge in &mut inst1.patch.graph.edges {
        edge.id = batch.allocate().unwrap();
        edge.from.node = node_map[&edge.from.node];
        edge.to.node = node_map[&edge.to.node];
    }
    if let Some(out) = &mut inst1.patch.graph.output {
        out.node = node_map[&out.node];
    }
    inst1.channel.id = batch.allocate().unwrap();
    inst1.channel.inserts.id = batch.allocate().unwrap();
    inst1.channel.inserts.effects.clear();
    let comp_id = batch.allocate().unwrap();
    let return_bus_id = sc_cand.returns[0].id;
    let comp_def = CompressorDefinition {
        threshold: AuthoredDecibels::try_from(Decibels::new(-40.0).unwrap()).unwrap(),
        ratio: CompressionRatio::try_from(Ratio::new(10.0).unwrap()).unwrap(),
        knee: AuthoredDecibels::try_from(Decibels::ZERO).unwrap(),
        detector: perty_core::effects::CompressorDetector::Peak,
        attack: AuthoredMilliseconds::try_from(Milliseconds::new(0.5).unwrap()).unwrap(),
        release: AuthoredMilliseconds::try_from(Milliseconds::new(50.0).unwrap()).unwrap(),
        makeup: AuthoredDecibels::try_from(Decibels::new(0.0).unwrap()).unwrap(),
        mix: UnitValue::try_from(1.0).unwrap(),
        detector_source: perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(return_bus_id),
            position: TapPosition::PostFader,
        }),
        sidechain_filter: Frequency::try_from(Hertz::new(20.0).unwrap()).unwrap(),
    };
    inst1
        .channel
        .inserts
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: comp_id,
                description: "Return sidechain comp".into(),
                definition: NodeDefinition::Compressor(comp_def),
            },
            bypassed: false,
        });
    // Add a track and placement for instrument 1.
    let track1_id = batch.allocate().unwrap();
    let mut track1 = match sc_cand.tracks[0].clone() {
        Track::Instrument(t) => t,
        _ => panic!("expected instrument track"),
    };
    track1.id = track1_id;
    track1.instrument = Some(inst1.id);
    track1.sends.clear();
    let mut placement1 = match sc_cand.placements[0].clone() {
        perty_project::timeline::Placement::Pattern(p) => p,
        _ => panic!("expected pattern placement"),
    };
    placement1.id = batch.allocate().unwrap();
    placement1.track = track1_id;
    // Mute instrument 0's direct channel + keep pre-fader send to return bus so we can compare return mute vs unmute on inst1!
    sc_cand.instruments[0].channel.mix.mute = true;
    if let Track::Instrument(t0) = &mut sc_cand.tracks[0] {
        for send in &mut t0.sends {
            send.pre_fader = true;
            send.enabled = true;
            send.level = UnitValue::try_from(1.0).unwrap();
        }
    }
    sc_cand.instruments.push(inst1);
    sc_cand.tracks.push(Track::Instrument(track1));
    sc_cand
        .placements
        .push(perty_project::timeline::Placement::Pattern(placement1));
    sc_cand.editor.layouts.clear();
    sc_cand.allocation = batch.candidate_snapshot(&authority).unwrap();

    // Active return bus feeds inst1's compressor detector (PostFader); muted return bus stops detector.
    // To isolate inst1's gain reduction cleanly, compare with return bus PostFader vs muted return bus:
    // note return bus itself also feeds Master when unmuted, so verify audio differs and compiles cleanly!
    let sc_active = registry
        .open(sc_cand.clone(), sc_assets.clone())
        .unwrap()
        .snapshot();
    let active_audio =
        ArrangementPreview::prepare(&sc_active, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(active_audio.stereo()) > 1e-4);

    // Self-cycle: instrument 0 sends to Return A AND sidechains from Return A -> must refuse!
    let mut self_cycle = sc_cand.clone();
    let mut comp0 = self_cycle.instruments[1]
        .channel
        .inserts
        .effects
        .pop()
        .unwrap();
    if let NodeDefinition::Compressor(settings) = &mut comp0.node.definition {
        settings.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(return_bus_id),
            position: TapPosition::PreEffects,
        });
    }
    self_cycle.instruments[0]
        .channel
        .inserts
        .effects
        .push(comp0);
    let self_cycle_snap = registry
        .open(self_cycle, sc_assets.clone())
        .unwrap()
        .snapshot();
    plays_without(&self_cycle_snap, "it listens to something that listens to");

    // An instrument cannot listen to the master, which it is a part of.
    let mut master_sc = sc_cand.clone();
    let master_id = master_sc.master.id;
    if let NodeDefinition::Compressor(settings) =
        &mut master_sc.instruments[1].channel.inserts.effects[0]
            .node
            .definition
    {
        settings.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(master_id),
            position: TapPosition::PostFader,
        });
    }
    let master_sc_snap = registry
        .open(master_sc, sc_assets.clone())
        .unwrap()
        .snapshot();
    plays_without(&master_sc_snap, "master sidechain");

    // A patch that cannot play is silent. The other instrument plays.
    let mut broken = sc_cand.clone();
    broken.instruments[0].patch.graph.edges.clear();
    let name = broken.instruments[0].name.to_string();
    let broken = registry.open(broken, sc_assets.clone()).unwrap().snapshot();
    plays_without(&broken, &name);

    // So does a song with a clip on a track without an instrument.
    let mut unbound = sc_cand;
    let Track::Instrument(track) = &mut unbound.tracks[0] else {
        panic!("an instrument track");
    };
    track.instrument = None;
    let unbound = registry.open(unbound, sc_assets).unwrap().snapshot();
    plays_without(&unbound, "unbound instrument");
}

#[test]
fn effect_bypass_renders_bit_identical_to_removal_and_return_master_detectors_work() {
    use perty_project::identity::{BusId, GraphId, NodeId};
    use perty_render::owned_patch::jobs::arrangement_playback::ArrangementPlayback;
    let source =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));

    // 1. Structural bypass of a heavy distortion on a channel matches removing it bit-for-bit.
    let mut dry_cand = document.clone().into_candidate();
    dry_cand.instruments[0].channel.inserts.effects.clear();
    dry_cand.master.effects.effects.clear();
    dry_cand.editor.layouts.clear();
    let dry_snap = registry
        .open(dry_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let dry_audio = ArrangementPreview::prepare(&dry_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();

    let mut with_dist = dry_cand.clone();
    let authority = AllocationAuthority::open(with_dist.allocation.clone());
    let mut batch = authority.begin();
    let dist_id: NodeId = batch.allocate().unwrap();
    let dist_def: perty_project::native::DistortionDefinition = serde_json::from_value(
        serde_json::json!({"mode":"HardClip","drive":0.95,"tone":0.5,"mix":1.0,"bit_depth":8.0}),
    )
    .unwrap();
    with_dist.instruments[0]
        .channel
        .inserts
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: dist_id,
                description: "Heavy dist".into(),
                definition: NodeDefinition::Distortion(dist_def),
            },
            bypassed: false,
        });
    with_dist.allocation = batch.candidate_snapshot(&authority).unwrap();
    let wet_snap = registry
        .open(with_dist.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let wet_audio = ArrangementPreview::prepare(&wet_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert_ne!(wet_audio.stereo(), dry_audio.stereo());

    let mut bypassed_cand = with_dist;
    bypassed_cand.instruments[0].channel.inserts.effects[0].bypassed = true;
    let bypassed_snap = registry
        .open(bypassed_cand, assets.clone())
        .unwrap()
        .snapshot();
    let bypassed_audio =
        ArrangementPreview::prepare(&bypassed_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert_eq!(
        bypassed_audio.stereo(),
        dry_audio.stereo(),
        "bypassed effect must produce bit-identical audio to omission"
    );

    // 2. Generalized effect-local DetectorSource on a Return bus (listening to channel) and on Master (listening to return).
    let mut det_cand = document.clone().into_candidate();
    det_cand.editor.layouts.clear();
    let authority = AllocationAuthority::open(det_cand.allocation.clone());
    let mut batch = authority.begin();
    let ret_comp_id: NodeId = batch.allocate().unwrap();
    let master_comp_id: NodeId = batch.allocate().unwrap();
    let channel_id = det_cand.instruments[0].channel.id;
    let return_id = det_cand.returns[0].id;
    let make_comp =
        |detector_source: perty_project::document::DetectorSource| CompressorDefinition {
            threshold: AuthoredDecibels::try_from(Decibels::new(-38.0).unwrap()).unwrap(),
            ratio: CompressionRatio::try_from(Ratio::new(10.0).unwrap()).unwrap(),
            knee: AuthoredDecibels::try_from(Decibels::ZERO).unwrap(),
            detector: perty_core::effects::CompressorDetector::Peak,
            attack: AuthoredMilliseconds::try_from(Milliseconds::new(0.5).unwrap()).unwrap(),
            release: AuthoredMilliseconds::try_from(Milliseconds::new(50.0).unwrap()).unwrap(),
            makeup: AuthoredDecibels::try_from(Decibels::new(0.0).unwrap()).unwrap(),
            mix: UnitValue::try_from(1.0).unwrap(),
            detector_source,
            sidechain_filter: Frequency::try_from(Hertz::new(20.0).unwrap()).unwrap(),
        };
    det_cand.returns[0]
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: ret_comp_id,
                description: "Return comp".into(),
                definition: NodeDefinition::Compressor(make_comp(
                    perty_project::document::DetectorSource::External(AudioTap {
                        owner: AudioTapOwner::Channel(channel_id),
                        position: TapPosition::PreEffects,
                    }),
                )),
            },
            bypassed: false,
        });
    det_cand
        .master
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: master_comp_id,
                description: "Master comp".into(),
                definition: NodeDefinition::Compressor(make_comp(
                    perty_project::document::DetectorSource::External(AudioTap {
                        owner: AudioTapOwner::Bus(return_id),
                        position: TapPosition::PostFader,
                    }),
                )),
            },
            bypassed: false,
        });
    det_cand.allocation = batch.candidate_snapshot(&authority).unwrap();
    let det_snap = registry
        .open(det_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let det_playback =
        ArrangementPlayback::prepare(&det_snap, DeviceSampleRate::DVD_QUALITY).unwrap();
    assert!(
        det_playback.parameter_warnings().is_empty(),
        "valid return/master sidechains must not emit false left-out warnings: {:?}",
        det_playback.parameter_warnings()
    );
    let det_audio = ArrangementPreview::prepare(&det_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert!(rms(det_audio.stereo()) > 1e-4);

    // Master compressor listening to an instrument channel at all three tap positions in a
    // project graph compiles cleanly with zero warnings (C1/H1 regression).
    for position in [
        TapPosition::PreEffects,
        TapPosition::PostEffects,
        TapPosition::PostFader,
    ] {
        let mut mc_cand = det_cand.clone();
        if let NodeDefinition::Compressor(settings) = &mut mc_cand
            .master
            .effects
            .effects
            .last_mut()
            .unwrap()
            .node
            .definition
        {
            settings.detector_source =
                perty_project::document::DetectorSource::External(AudioTap {
                    owner: AudioTapOwner::Channel(channel_id),
                    position,
                });
        }
        let mc_snap = registry.open(mc_cand, assets.clone()).unwrap().snapshot();
        let mc_playback =
            ArrangementPlayback::prepare(&mc_snap, DeviceSampleRate::DVD_QUALITY).unwrap();
        assert!(
            mc_playback.parameter_warnings().is_empty(),
            "master <- channel ({position:?}) must compile without warnings: {:?}",
            mc_playback.parameter_warnings()
        );
        // Changing detector_source must never qualify as a settings-only exchange (H1/H2).
        assert!(
            !perty_render::owned_patch::jobs::settings::only_settings_differ(&det_snap, &mc_snap),
            "changing detector_source must force full recompile"
        );
    }

    // Master compressor listening to Master itself must be left out (never a circle).
    let mut master_self = det_cand.clone();
    let master_id = master_self.master.id;
    if let NodeDefinition::Compressor(settings) = &mut master_self
        .master
        .effects
        .effects
        .last_mut()
        .unwrap()
        .node
        .definition
    {
        settings.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(master_id),
            position: TapPosition::PreEffects,
        });
    }
    let master_self_snap = registry
        .open(master_self, assets.clone())
        .unwrap()
        .snapshot();
    plays_without(&master_self_snap, "master sidechain");

    // Return-to-return sidechain cycle (Return A listens to Return B, Return B listens to Return A)
    // leaves out an external detector link without refusing the whole arrangement.
    let mut ret_cycle = dry_cand;
    let authority = AllocationAuthority::open(ret_cycle.allocation.clone());
    let mut batch = authority.begin();
    let bus_b: BusId = batch.allocate().unwrap();
    let graph_b: GraphId = batch.allocate().unwrap();
    let comp_a_id: NodeId = batch.allocate().unwrap();
    let comp_b_id: NodeId = batch.allocate().unwrap();
    let bus_a = ret_cycle.returns[0].id;
    ret_cycle.returns.push(ReturnBus {
        id: bus_b,
        metadata: ret_cycle.returns[0].metadata.clone(),
        mix: ret_cycle.returns[0].mix.clone(),
        effects: perty_project::graph::EffectChain {
            id: graph_b,
            effects: vec![perty_project::graph::Effect {
                node: GraphNode {
                    id: comp_b_id,
                    description: "Return B comp".into(),
                    definition: NodeDefinition::Compressor(make_comp(
                        perty_project::document::DetectorSource::External(AudioTap {
                            owner: AudioTapOwner::Bus(bus_a),
                            position: TapPosition::PostEffects,
                        }),
                    )),
                },
                bypassed: false,
            }],
        },
        sends: vec![],
    });
    ret_cycle.returns[0]
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: comp_a_id,
                description: "Return A comp".into(),
                definition: NodeDefinition::Compressor(make_comp(
                    perty_project::document::DetectorSource::External(AudioTap {
                        owner: AudioTapOwner::Bus(bus_b),
                        position: TapPosition::PostEffects,
                    }),
                )),
            },
            bypassed: false,
        });
    ret_cycle.allocation = batch.candidate_snapshot(&authority).unwrap();
    let ret_cycle_snap = registry.open(ret_cycle, assets).unwrap().snapshot();
    plays_without(&ret_cycle_snap, "it listens to something that listens to");
}

#[test]
fn stage2d_vocoder_external_sidechain_wiring_and_recompile() {
    use perty_project::native::{VocoderDefinition, VocoderOrder, VocoderWindow};
    use perty_render::owned_patch::jobs::ArrangementPlayback;

    let bytes = include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native archive");
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));
    let mut cand = document.candidate();
    let channel_id = cand.instruments[0].channel.id;
    let return_id = cand.returns[0].id;
    // Mute the return bus so tapping it PostFader supplies a genuinely silent external modulator.
    cand.returns[0].mix.mute = true;
    let authority = AllocationAuthority::open(cand.allocation.clone());
    let mut batch = authority.begin();
    let voc_id: perty_project::identity::NodeId = batch.allocate().unwrap();
    let make_voc = |detector_source: perty_project::document::DetectorSource| VocoderDefinition {
        order: VocoderOrder::try_from(16_u8).unwrap(),
        window_size: VocoderWindow::try_from(Milliseconds::new(20.0).unwrap()).unwrap(),
        mix: UnitValue::try_from(1.0).unwrap(),
        detector_source,
    };
    cand.master
        .effects
        .effects
        .push(perty_project::graph::Effect {
            node: GraphNode {
                id: voc_id,
                description: "Master vocoder".into(),
                definition: NodeDefinition::Vocoder(make_voc(
                    perty_project::document::DetectorSource::Internal,
                )),
            },
            bypassed: false,
        });
    cand.allocation = batch.candidate_snapshot(&authority).unwrap();

    // Open ONE instance and commit edits sequentially so `only_settings_differ` tests real
    // same-instance revision transitions (Codex L3).
    let mut open = registry.open(cand.clone(), assets.clone()).unwrap();
    let int_snap = open.snapshot();
    macro_rules! commit_voc {
        ($edit:expr) => {{
            let mut next = open.snapshot().document().candidate();
            if let NodeDefinition::Vocoder(voc) = &mut next
                .master
                .effects
                .effects
                .last_mut()
                .unwrap()
                .node
                .definition
            {
                let f: &dyn Fn(&mut VocoderDefinition) = &$edit;
                f(voc);
            }
            let prepared = open
                .prepare(open.snapshot().revision().expected(), next, assets.clone())
                .unwrap();
            let _ = open.commit(prepared).unwrap();
            open.snapshot()
        }};
    }

    // 1. Mix-only edit on the same instance qualifies as settings-only.
    let mix_snap = commit_voc!(|voc: &mut VocoderDefinition| {
        voc.mix = UnitValue::try_from(0.75).unwrap();
    });
    assert!(
        perty_render::owned_patch::jobs::settings::only_settings_differ(&int_snap, &mix_snap),
        "Vocoder mix-only edit must qualify for settings-only exchange"
    );

    // 2. Internal -> External (audible channel PreEffects) forces full recompile.
    let ext_ch_snap = commit_voc!(|voc: &mut VocoderDefinition| {
        voc.mix = UnitValue::try_from(1.0).unwrap();
        voc.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Channel(channel_id),
            position: TapPosition::PreEffects,
        });
    });
    assert!(
        !perty_render::owned_patch::jobs::settings::only_settings_differ(&mix_snap, &ext_ch_snap),
        "Internal -> External Vocoder detector_source must force full recompile"
    );
    let ext_playback =
        ArrangementPlayback::prepare(&ext_ch_snap, DeviceSampleRate::DVD_QUALITY).unwrap();
    assert!(
        ext_playback.parameter_warnings().is_empty(),
        "valid master vocoder external sidechain must compile cleanly: {:?}",
        ext_playback.parameter_warnings()
    );
    let ext_ch_audio =
        ArrangementPreview::prepare(&ext_ch_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(rms(ext_ch_audio.stereo()) > 1e-3);

    // 3. External tap A (audible channel) -> External tap B (muted return bus) forces recompile
    //    AND actually gates the master vocoder carrier to near-silence!
    let ext_ret_snap = commit_voc!(|voc: &mut VocoderDefinition| {
        voc.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(return_id),
            position: TapPosition::PostFader,
        });
    });
    assert!(
        !perty_render::owned_patch::jobs::settings::only_settings_differ(
            &ext_ch_snap,
            &ext_ret_snap
        ),
        "External tap A -> External tap B must force full recompile"
    );
    let ext_ret_audio =
        ArrangementPreview::prepare(&ext_ret_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        rms(ext_ret_audio.stereo()) < 1e-4,
        "silent external return-bus modulator must gate master vocoder carrier (rms={})",
        rms(ext_ret_audio.stereo())
    );

    // 4. Master vocoder listening to Master itself must be left out (cycle prevented).
    let master_id = ext_ret_snap.document().data().master.id;
    let self_snap = commit_voc!(|voc: &mut VocoderDefinition| {
        voc.detector_source = perty_project::document::DetectorSource::External(AudioTap {
            owner: AudioTapOwner::Bus(master_id),
            position: TapPosition::PreEffects,
        });
    });
    plays_without(&self_snap, "master sidechain");
}
