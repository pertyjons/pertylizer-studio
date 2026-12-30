//! The live observation hub.
use super::*;
use perty_engine::observe::TelemetryRefused;
use perty_render::owned_patch::jobs::{ObservationHubError, ObservationMap};

fn mixer_buses(map: &ObservationMap) -> Vec<ObservationTarget> {
    map.targets()
        .map(|(target, _)| target.clone())
        .filter(|target| {
            matches!(
                target,
                ObservationTarget::TrackChannel { .. }
                    | ObservationTarget::ReturnBus { .. }
                    | ObservationTarget::MasterBus { .. }
            )
        })
        .collect()
}

// ============================================================================
// Slice 3: LiveObservationHub per-track / return / master metering & handoff
// ============================================================================

#[test]
fn live_observation_hub_meters_mixer_buses_deduplicates_aliases_survives_plan_swap_and_preserves_audio()
 {
    use perty_project::document::{
        InstrumentTrack, ReturnBus, Track, TrackMetadata, TrackPerformanceMix, TrackSendBinding,
    };
    use perty_project::graph::GraphDefinition;
    use perty_project::identity::{BusId, GraphId, TrackId};
    use perty_project::values::{Pan, ProjectColor};

    let (doc, assets) = decode_fixture();
    let mut candidate = doc.into_candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let second_track_id: TrackId = batch.allocate().unwrap();
    let return_bus_id: BusId = batch.allocate().unwrap();
    let return_graph_id: GraphId = batch.allocate().unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let inst_id = candidate.instruments[0].id;
    let first_track_id = candidate.tracks[0].id();
    let master_id = candidate.master.id;
    let track_color = ProjectColor::new([80, 140, 220, 255]);

    // Add a return bus and route a post-fader send from track 0 to it.
    candidate.returns.push(ReturnBus {
        id: return_bus_id,
        metadata: TrackMetadata {
            name: "Hall".to_owned(),
            description: String::new(),
            color: track_color,
        },
        mix: TrackPerformanceMix {
            volume: unit(0.8),
            pan: Pan::CENTER,
            mute: false,
        },
        effects: GraphDefinition {
            id: return_graph_id,
            nodes: Vec::new(),
            edges: Vec::new(),
            output: None,
        },
        effect_order: Vec::new(),
        sends: Vec::new(),
    });
    let send_binding = TrackSendBinding {
        target: return_bus_id,
        level: unit(0.5),
        pre_fader: false,
        enabled: true,
    };
    let shared_mix = if let Track::Instrument(it) = &mut candidate.tracks[0] {
        it.sends.push(send_binding.clone());
        it.mix.clone()
    } else {
        TrackPerformanceMix {
            volume: unit(1.0),
            pan: Pan::CENTER,
            mute: false,
        }
    };

    // Add a second instrument track aliased to the SAME instrument to verify TapSlot deduplication.
    candidate.tracks.push(Track::Instrument(InstrumentTrack {
        id: second_track_id,
        metadata: TrackMetadata {
            name: "Alias Track".to_owned(),
            description: String::new(),
            color: track_color,
        },
        instrument: Some(inst_id),
        mix: shared_mix,
        sends: vec![send_binding],
        automation: Vec::new(),
    }));

    let snap = snapshot_from_candidate(candidate.clone(), assets.clone());
    let rate = DeviceSampleRate::DVD_QUALITY;

    // Unobserved baseline audio for strict P05-R002 bit-for-bit audio invariance check.
    let mut baseline = ArrangementPlayback::prepare(&snap, rate).unwrap();
    let mut baseline_pcm = vec![0.0_f32; 1024 * 2];
    let _ = baseline.render(&mut baseline_pcm, false).unwrap();
    baseline.stop().unwrap();

    let mut playback = ArrangementPlayback::prepare(&snap, rate).unwrap();
    let consumer = playback
        .enable_telemetry(TapCount::limit(8).unwrap())
        .unwrap();
    let plan1 = playback.plan().clone();
    let map1 = playback.observation().clone();
    let mut hub =
        LiveObservationHub::new(consumer, &plan1, map1, LevelMeterConfig::default_for(rate))
            .unwrap();

    let buses = mixer_buses(playback.observation());
    for bus in &buses {
        hub.subscribe(&plan1, bus.clone()).unwrap();
    }
    // 2 TrackChannels (aliased to 1 ChannelMix slot) + 1 ReturnBus + 1 MasterBus = 4 targets on 3 slots!
    assert_eq!(buses.len(), 4);
    assert_eq!(
        hub.active_slot_count(),
        3,
        "aliased tracks must share a single underlying TelemetryHandle slot"
    );

    let mut observed_pcm = vec![0.0_f32; 1024 * 2];
    let _ = playback.render(&mut observed_pcm, false).unwrap();
    assert_eq!(
        baseline_pcm, observed_pcm,
        "P05-R002: LiveObservationHub metering must not alter a single audio sample"
    );

    let meters = hub.poll_meters();
    assert_eq!(meters.len(), 4);
    let find_meter = |target: &ObservationTarget| {
        meters
            .iter()
            .find(|m| &m.target == target)
            .expect("subscribed meter present")
            .clone()
    };
    let m_t1 = find_meter(&ObservationTarget::TrackChannel {
        track: first_track_id,
    });
    let m_t2 = find_meter(&ObservationTarget::TrackChannel {
        track: second_track_id,
    });
    let m_ret = find_meter(&ObservationTarget::ReturnBus { bus: return_bus_id });
    let m_master = find_meter(&ObservationTarget::MasterBus { bus: master_id });

    assert!(m_t1.reading.peak_linear[0] > 0.001);
    assert_eq!(
        m_t1.reading.peak_linear, m_t2.reading.peak_linear,
        "aliased tracks must receive identical metered samples"
    );
    assert!(m_ret.reading.peak_linear[0] > 0.0005);
    assert!(m_master.reading.peak_linear[0] > 0.001);
    assert_eq!(m_master.status.dropped_frames.as_u64(), 0);
    assert!(!m_master.status.ended);

    // Structural plan swap: remove the return bus so ReturnBus tap ends while Track & Master survive!
    let mut next_candidate = candidate;
    for track in &mut next_candidate.tracks {
        if let Track::Instrument(it) = track {
            it.sends.clear();
        }
    }
    next_candidate.returns.clear();
    let next_snap = snapshot_from_candidate(next_candidate, assets);
    assert_eq!(
        playback
            .replace_running(&next_snap, &BTreeMap::new())
            .unwrap(),
        ReplaceAttempt::Queued
    );
    let mut swap_buf = vec![0.0_f32; 256 * 2];
    let prog = playback.render(&mut swap_buf, false).unwrap();
    assert_eq!(prog.replacement, Some(ReplacementStatus::Installed));

    let plan2 = playback.plan().clone();
    let map2 = playback.observation().clone();
    let sync = hub.sync_plan(&plan2, map2).unwrap();
    assert_eq!(sync.plan, plan2.id());
    assert!(
        sync.ended
            .contains(&ObservationTarget::ReturnBus { bus: return_bus_id }),
        "removed return bus must be explicitly marked ended on sync_plan"
    );
    assert!(
        sync.retained
            .contains(&ObservationTarget::MasterBus { bus: master_id })
    );
    assert_eq!(
        hub.active_slot_count(),
        2,
        "freed return bus slot must be unsubscribed"
    );

    // Seek to bar 1 on the post-swap plan so fresh notes fire on plan2, then verify
    // poll_target_samples feeds OscilloscopeAnalyzer directly through the handed-off handle.
    playback
        .seek(perty_project::automation::SongTick::new(0))
        .unwrap();
    let mut post_buf = vec![0.0_f32; 1536 * 2];
    let _ = playback.render(&mut post_buf, false).unwrap();
    let mut scope_buf = vec![0.0_f32; 2048 * 2];
    let sample_read = hub
        .poll_target_samples(
            &ObservationTarget::MasterBus { bus: master_id },
            &mut scope_buf,
        )
        .expect("master bus sample read");
    assert_eq!(sample_read.plan, plan2.id());
    assert!(!sample_read.ended);
    assert!(sample_read.frames.as_u64() > 0);

    let mut scope = OscilloscopeAnalyzer::new(OscilloscopeConfig::default_for(rate)).unwrap();
    scope.push_interleaved_stereo(&scope_buf[..sample_read.frames.as_u64() as usize * 2]);
    let frame = scope.frame();
    assert!(frame.left.iter().any(|s| s.abs() > 0.001));

    // Saturate the telemetry ring without polling and confirm dropped_frames is surfaced (HOST-INV-019).
    let mut sat_buf = vec![0.0_f32; 256 * 2];
    for _ in 0..80 {
        let _ = playback.render(&mut sat_buf, true).unwrap();
    }
    let after_sat = hub.poll_meters();
    let master_after_sat = after_sat
        .iter()
        .find(|m| m.target == ObservationTarget::MasterBus { bus: master_id })
        .unwrap();
    assert!(
        master_after_sat.status.dropped_frames.as_u64() > 0,
        "HOST-INV-019: ring saturation must report dropped frames explicitly"
    );

    playback.stop().unwrap();
}

#[test]
fn live_observation_hub_reports_pool_capacity_limits_explicitly() {
    let (doc, assets) = decode_fixture();
    let snap = snapshot_from_candidate(doc.into_candidate(), assets);
    let rate = DeviceSampleRate::DVD_QUALITY;

    let mut playback = ArrangementPlayback::prepare(&snap, rate).unwrap();
    // Only 1 slot available, while the project has TrackChannel + MasterBus (2 distinct slots).
    let consumer = playback
        .enable_telemetry(TapCount::limit(1).unwrap())
        .unwrap();
    let plan = playback.plan().clone();
    let map = playback.observation().clone();
    let mut hub =
        LiveObservationHub::new(consumer, &plan, map, LevelMeterConfig::default_for(rate)).unwrap();

    let buses = mixer_buses(playback.observation());
    let [first, second] = buses.as_slice() else {
        panic!("the project has one track channel and one master bus");
    };
    hub.subscribe(&plan, first.clone()).unwrap();
    assert!(matches!(
        hub.subscribe(&plan, second.clone()),
        Err(ObservationHubError::Telemetry(
            TelemetryRefused::PoolFull { .. }
        ))
    ));
    assert_eq!(hub.active_slot_count(), 1);
    playback.stop().unwrap();
}
