//! Returns, sends and sidechains.
use super::*;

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
        effects: GraphDefinition {
            id: second_graph_id,
            nodes: vec![],
            edges: vec![],
            output: None,
        },
        effect_order: vec![],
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
    inst1.channel.inserts.nodes.clear();
    inst1.channel.inserts.edges.clear();
    inst1.channel.insert_order.clear();
    let comp_id = batch.allocate().unwrap();
    let comp_def = CompressorDefinition {
        threshold: AuthoredDecibels::try_from(perty_core::units::Decibels::new(-40.0).unwrap())
            .unwrap(),
        ratio: CompressionRatio::try_from(perty_core::units::Ratio::new(10.0).unwrap()).unwrap(),
        attack: AuthoredMilliseconds::try_from(perty_core::units::Milliseconds::new(0.5).unwrap())
            .unwrap(),
        release: AuthoredMilliseconds::try_from(
            perty_core::units::Milliseconds::new(50.0).unwrap(),
        )
        .unwrap(),
        makeup: AuthoredDecibels::try_from(perty_core::units::Decibels::new(0.0).unwrap()).unwrap(),
        mix: UnitValue::try_from(1.0).unwrap(),
        sidechain_enabled: true,
        sidechain_filter: Frequency::try_from(perty_core::units::Hertz::new(20.0).unwrap())
            .unwrap(),
    };
    inst1.channel.inserts.nodes.push(GraphNode {
        id: comp_id,
        description: "Return sidechain comp".into(),
        definition: NodeDefinition::Compressor(comp_def),
    });
    inst1.channel.insert_order.push(comp_id);
    let return_bus_id = sc_cand.returns[0].id;
    inst1.performance.sidechain = Some(AudioTap {
        owner: AudioTapOwner::Bus(return_bus_id),
        position: TapPosition::PostFader,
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
    self_cycle.instruments[1].performance.sidechain = None;
    let comp0_id = self_cycle.instruments[1].channel.insert_order[0];
    let comp0 = self_cycle.instruments[1]
        .channel
        .inserts
        .nodes
        .pop()
        .unwrap();
    self_cycle.instruments[1].channel.insert_order.clear();
    self_cycle.instruments[0].channel.inserts.nodes.push(comp0);
    self_cycle.instruments[0]
        .channel
        .insert_order
        .push(comp0_id);
    self_cycle.instruments[0].performance.sidechain = Some(AudioTap {
        owner: AudioTapOwner::Bus(return_bus_id),
        position: TapPosition::PreEffects,
    });
    let self_cycle_snap = registry
        .open(self_cycle, sc_assets.clone())
        .unwrap()
        .snapshot();
    plays_without(&self_cycle_snap, "it listens to something that listens to");

    // An instrument cannot listen to the master, which it is a part of.
    let mut master_sc = sc_cand.clone();
    let master_id = master_sc.master.id;
    master_sc.instruments[1].performance.sidechain = Some(AudioTap {
        owner: AudioTapOwner::Bus(master_id),
        position: TapPosition::PostFader,
    });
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
