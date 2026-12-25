//! Observer nodes and master taps.
use super::*;

// ============================================================================
// 1. Observer node compilation, Track/Master taps, and live telemetry handoff
// ============================================================================

#[test]
fn observer_nodes_compile_passively_and_stream_live_telemetry_across_plan_replacement() {
    let (doc, assets) = decode_fixture();
    let base_snapshot = snapshot_from_candidate(doc.clone().into_candidate(), assets.clone());
    let rate = DeviceSampleRate::DVD_QUALITY;

    // Render baseline audio without observer nodes or telemetry.
    let mut base_playback = ArrangementPlayback::prepare(&base_snapshot, rate).unwrap();
    let mut base_pcm = vec![0.0_f32; 512 * 2];
    let _ = base_playback.render(&mut base_pcm, false).unwrap();
    base_playback.stop().unwrap();

    // Add all 4 persisted observer node types:
    // - SignalMonitor as a parallel side-branch off the voice oscillator
    // - Oscilloscope in the instrument channel insert chain
    // - SpectrumAnalyzer + LevelMeter in the master effect chain
    let mut candidate = doc.into_candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let sig_mon_id: NodeId = batch.allocate().unwrap();
    let scope_id: NodeId = batch.allocate().unwrap();
    let spec_id: NodeId = batch.allocate().unwrap();
    let meter_id: NodeId = batch.allocate().unwrap();
    let sig_edge_id: EdgeId = batch.allocate().unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let osc_id = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Oscillator(_)))
        .unwrap()
        .id;
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: sig_mon_id,
        description: "voice scope".to_owned(),
        definition: NodeDefinition::SignalMonitor(SignalMonitorDefinition {
            time_scale: sec(0.02),
            gain: gain(1.0),
            trigger_level: unit(0.5),
            initially_frozen: false,
        }),
    });
    candidate.instruments[0].patch.graph.edges.push(GraphEdge {
        id: sig_edge_id,
        from: GraphEndpoint {
            node: osc_id,
            port: PortKey::try_from("out".to_owned()).unwrap(),
        },
        to: GraphEndpoint {
            node: sig_mon_id,
            port: PortKey::try_from("in".to_owned()).unwrap(),
        },
    });

    candidate.instruments[0]
        .channel
        .inserts
        .nodes
        .push(GraphNode {
            id: scope_id,
            description: "channel scope".to_owned(),
            definition: NodeDefinition::Oscilloscope(OscilloscopeDefinition {
                time_scale: sec(0.015),
                gain: gain(1.0),
                trigger_level: unit(0.5),
                initially_frozen: false,
            }),
        });
    candidate.instruments[0].channel.insert_order.push(scope_id);

    candidate.master.effects.nodes.push(GraphNode {
        id: spec_id,
        description: "master spectrum".to_owned(),
        definition: NodeDefinition::SpectrumAnalyzer(SpectrumAnalyzerDefinition {
            gain: gain(1.0),
        }),
    });
    candidate.master.effect_order.push(spec_id);

    candidate.master.effects.nodes.push(GraphNode {
        id: meter_id,
        description: "master meter".to_owned(),
        definition: NodeDefinition::LevelMeter(LevelMeterDefinition {
            peak_hold: sec(1.5),
        }),
    });
    candidate.master.effect_order.push(meter_id);

    let track_id = candidate.tracks[0].id();
    let master_id = candidate.master.id;
    let observed_snapshot = snapshot_from_candidate(candidate.clone(), assets.clone());

    let mut playback = ArrangementPlayback::prepare(&observed_snapshot, rate).unwrap();
    let obs = playback.observation().clone();

    // Verify all 4 observer nodes + track channel + master bus resolved to valid taps.
    let sig_slot = obs
        .resolve(&ObservationTarget::ObserverNode { node: sig_mon_id })
        .expect("SignalMonitor tap");
    let scope_slot = obs
        .resolve(&ObservationTarget::ObserverNode { node: scope_id })
        .expect("Oscilloscope tap");
    let spec_slot = obs
        .resolve(&ObservationTarget::ObserverNode { node: spec_id })
        .expect("SpectrumAnalyzer tap");
    let meter_slot = obs
        .resolve(&ObservationTarget::ObserverNode { node: meter_id })
        .expect("LevelMeter tap");
    let track_slot = obs
        .resolve(&ObservationTarget::TrackChannel { track: track_id })
        .expect("TrackChannel tap");
    let master_slot = obs
        .resolve(&ObservationTarget::MasterBus { bus: master_id })
        .expect("MasterBus tap");

    assert!(matches!(
        obs.observer_intent(scope_id),
        Some(ObserverNodeIntent::Oscilloscope(_))
    ));
    assert!(matches!(
        obs.observer_intent(sig_mon_id),
        Some(ObserverNodeIntent::SignalMonitor(_))
    ));
    assert!(matches!(
        obs.observer_intent(spec_id),
        Some(ObserverNodeIntent::SpectrumAnalyzer(_))
    ));
    assert!(matches!(
        obs.observer_intent(meter_id),
        Some(ObserverNodeIntent::LevelMeter(_))
    ));

    // Arm lock-free telemetry and subscribe to all 6 targets concurrently.
    let mut consumer = playback
        .enable_telemetry(TapCount::limit(8).unwrap())
        .unwrap();
    let plan = playback.plan().clone();
    let h_sig = consumer
        .subscribe(&plan, sig_slot, Decimation::Raw)
        .unwrap();
    let h_scope = consumer
        .subscribe(&plan, scope_slot, Decimation::Raw)
        .unwrap();
    let _h_spec = consumer
        .subscribe(&plan, spec_slot, Decimation::Raw)
        .unwrap();
    let h_meter = consumer
        .subscribe(
            &plan,
            meter_slot,
            Decimation::PeakMagnitude(DecimationFactor::new(4).unwrap()),
        )
        .unwrap();
    let h_track = consumer
        .subscribe(&plan, track_slot, Decimation::Raw)
        .unwrap();
    let h_master = consumer
        .subscribe(&plan, master_slot, Decimation::Raw)
        .unwrap();

    // Render identical 512 frames and verify ADR-0027 bit-exact audio invariance!
    let mut observed_pcm = vec![0.0_f32; 512 * 2];
    let _ = playback.render(&mut observed_pcm, false).unwrap();
    assert_eq!(
        base_pcm, observed_pcm,
        "ADR-0027 clause 3: observer nodes and active telemetry must not alter any audio sample"
    );

    // Drain telemetry and feed directly into our analyzers + 2D scene runtime.
    let mut stereo_buf = vec![0.0_f32; 2048];
    let mut mono_buf = vec![0.0_f32; 1024];

    let r_sig = consumer.read(h_sig, &mut mono_buf).unwrap();
    assert!(r_sig.frames.as_u64() > 0, "SignalMonitor produced samples");
    let r_scope = consumer.read(h_scope, &mut stereo_buf).unwrap();
    assert!(r_scope.frames.as_u64() > 0, "Oscilloscope produced samples");
    let r_track = consumer.read(h_track, &mut stereo_buf).unwrap();
    assert!(r_track.frames.as_u64() > 0, "TrackChannel produced samples");
    let r_master = consumer.read(h_master, &mut stereo_buf).unwrap();
    assert!(r_master.frames.as_u64() > 0, "MasterBus produced samples");
    let r_meter = consumer.read(h_meter, &mut stereo_buf).unwrap();
    assert!(
        r_meter.frames.as_u64() > 0,
        "Decimated LevelMeter produced frames"
    );

    // Verify seamless telemetry handoff across a running structural edit!
    // Remove `spec_id` from master effects so `h_master` survives while `_h_spec` ends.
    let mut edited = candidate;
    edited.master.effect_order.retain(|id| *id != spec_id);
    edited.master.effects.nodes.retain(|n| n.id != spec_id);
    let edited_snapshot = snapshot_from_candidate(edited, assets);
    let compiled = PreparedArrangementProgram::compile(&edited_snapshot, rate).unwrap();
    assert!(
        compiled
            .observation()
            .resolve(&ObservationTarget::MasterBus { bus: master_id })
            .is_some()
    );

    let attempt = playback
        .replace_running(&edited_snapshot, &BTreeMap::new())
        .unwrap();
    assert_eq!(attempt, ReplaceAttempt::Queued);

    let mut installed = false;
    let mut chunk = vec![0.0_f32; 256 * 2];
    for _ in 0..8 {
        let progress = playback.render(&mut chunk, true).unwrap();
        if progress.replacement == Some(ReplacementStatus::Installed) {
            installed = true;
            break;
        }
    }
    assert!(installed, "running replacement should install cleanly");

    // Render post-swap audio and verify telemetry switched to the new plan seamlessly.
    let _ = playback.render(&mut chunk, true).unwrap();
    let new_plan_id = playback.plan().id();
    assert_ne!(new_plan_id, plan.id());

    let post_master = consumer.read(h_master, &mut stereo_buf).unwrap();
    assert_eq!(post_master.plan, new_plan_id);
    assert!(
        !post_master.ended,
        "MasterBus tap survived running plan swap"
    );
    assert!(post_master.frames.as_u64() > 0);

    let post_spec = consumer.read(_h_spec, &mut stereo_buf).unwrap();
    assert_eq!(post_spec.plan, new_plan_id);
    assert!(
        post_spec.ended,
        "removed SpectrumAnalyzer tap must report ended"
    );

    playback.stop().unwrap();
}

#[test]
fn audition_streams_observer_and_master_taps() {
    let (doc, assets) = decode_fixture();
    let snapshot = snapshot_from_candidate(doc.into_candidate(), assets);
    let inst_id = snapshot.document().data().instruments[0].id;
    let master_id = snapshot.document().data().master.id;
    let rate = DeviceSampleRate::DVD_QUALITY;

    let mut audition = Audition::prepare(
        &snapshot,
        inst_id,
        MidiNote::new(69).unwrap(),
        rate,
        CutoffControls::Available,
    )
    .unwrap();
    let master_slot = audition
        .observation()
        .resolve(&ObservationTarget::MasterBus { bus: master_id })
        .expect("Audition exposes MasterBus tap");
    let mut consumer = audition
        .enable_telemetry(TapCount::limit(4).unwrap())
        .unwrap();
    let plan = audition.plan().clone();
    let handle = consumer
        .subscribe(&plan, master_slot, Decimation::Raw)
        .unwrap();

    audition.press().unwrap();
    let mut pcm = vec![0.0_f32; 256 * 2];
    audition.render(&mut pcm).unwrap();
    audition.render(&mut pcm).unwrap();

    let mut tap_buf = vec![0.0_f32; 1024];
    let read = consumer.read(handle, &mut tap_buf).unwrap();
    assert!(read.frames.as_u64() >= 256);
    assert!(
        tap_buf[..read.frames.as_usize().unwrap() * 2]
            .iter()
            .any(|&s| s.abs() > 1e-4),
        "Audition MasterBus tap should carry audible samples"
    );
    audition.interrupt().unwrap();
}

#[test]
fn stereo_output_resolves_as_voice_observer_and_channel_remap_survives_track_removal() {
    let (doc, assets) = decode_fixture();
    let base_candidate = doc.into_candidate();
    let rate = DeviceSampleRate::DVD_QUALITY;

    let inst = &base_candidate.instruments[0];
    let channel_id = inst.channel.id;
    let stereo_out_node = inst
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::StereoOutput(_)))
        .expect("fixture has StereoOutput")
        .id;

    let snap_a = snapshot_from_candidate(base_candidate.clone(), assets.clone());
    let prog_a = PreparedArrangementProgram::compile(&snap_a, rate).unwrap();

    // 1. StereoOutput resolves as VoiceObserverNode for voice 0.
    let voice_obs = prog_a
        .observation()
        .resolve(&ObservationTarget::VoiceObserverNode {
            node: stereo_out_node,
            instance: perty_engine::plan::VoiceInstanceIndex::FIRST,
        });
    let voice_out = prog_a
        .observation()
        .resolve(&ObservationTarget::InstrumentVoiceOutput {
            instrument: inst.id,
            instance: perty_engine::plan::VoiceInstanceIndex::FIRST,
        });
    assert!(
        voice_obs.is_some(),
        "StereoOutput must resolve as VoiceObserverNode"
    );
    assert_eq!(voice_obs, voice_out);

    // 2. Replacing the track with a new TrackId while keeping the same InstrumentChannel must
    // STILL remap the channel's TapSlot via its canonical InstrumentChannel owner (not the
    // TrackChannel alias)!
    let mut edited = base_candidate;
    let authority = AllocationAuthority::open(edited.allocation.clone());
    let mut batch = authority.begin();
    let new_track_id: perty_project::identity::TrackId = batch.allocate().unwrap();
    edited.allocation = batch.candidate_snapshot(&authority).unwrap();
    let old_track_id = edited.tracks[0].id();
    if let perty_project::document::Track::Instrument(track) = &mut edited.tracks[0] {
        track.id = new_track_id;
    }
    for placement in &mut edited.placements {
        match placement {
            perty_project::timeline::Placement::Pattern(p) if p.track == old_track_id => {
                p.track = new_track_id;
            }
            perty_project::timeline::Placement::Automation(p) if p.track == old_track_id => {
                p.track = new_track_id;
            }
            _ => {}
        }
    }
    let snap_b = snapshot_from_candidate(edited, assets);
    let prog_b = PreparedArrangementProgram::compile(&snap_b, rate).unwrap();

    let ch_slot_a = prog_a
        .observation()
        .resolve(&ObservationTarget::InstrumentChannel {
            channel: channel_id,
        })
        .expect("channel slot in plan A");
    let ch_slot_b = prog_b
        .observation()
        .resolve(&ObservationTarget::InstrumentChannel {
            channel: channel_id,
        })
        .expect("channel slot in plan B");
    assert!(
        prog_a
            .observation()
            .resolve(&ObservationTarget::TrackChannel {
                track: old_track_id
            })
            .is_some()
    );
    assert!(
        prog_b
            .observation()
            .resolve(&ObservationTarget::TrackChannel {
                track: old_track_id
            })
            .is_none()
    );

    assert_eq!(
        prog_a
            .observation()
            .remap_slot(ch_slot_a, prog_b.observation()),
        Some(ch_slot_b),
        "channel tap remap must follow canonical InstrumentChannel identity, not TrackChannel alias"
    );
}
