//! Project, track and clip automation.
use super::*;

#[test]
fn slice3_project_track_and_clip_automation() {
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
    let total_frames = baseline.stereo().len();
    assert!(total_frames > 1024);

    // 1. ProjectAutomationLane: ramp Master volume 0.0 -> 1.0 (Exponential + SCurve + Linear).
    let mut proj_cand = base_cand.clone();
    let authority = AllocationAuthority::open(proj_cand.allocation.clone());
    let mut batch = authority.begin();
    let lane_id = batch.allocate().unwrap();
    let master_id = proj_cand.master.id;
    proj_cand.automation.push(ProjectAutomationLane {
        id: lane_id,
        target: AbsoluteTarget {
            owner: TargetOwner::Bus(master_id),
            parameter: ParameterSelector::Native(
                ParameterKey::try_from("volume".to_owned()).unwrap(),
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
                value: UnitValue::try_from(0.0).unwrap(),
                curve: AutomationCurve::Exponential(CurveStrength::try_from(64_i8).unwrap()),
            },
            AutomationPoint {
                at: SongTick::new(1920),
                value: UnitValue::try_from(0.5).unwrap(),
                curve: AutomationCurve::SCurve,
            },
            AutomationPoint {
                at: SongTick::new(2880),
                value: UnitValue::try_from(1.0).unwrap(),
                curve: AutomationCurve::Linear,
            },
        ],
    });
    proj_cand.allocation = batch.candidate_snapshot(&authority).unwrap();
    let proj_snap = registry.open(proj_cand, assets.clone()).unwrap().snapshot();
    let proj_audio =
        ArrangementPreview::prepare(&proj_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let first_quarter_rms = rms(&proj_audio.stereo()[..total_frames / 4]);
    let last_quarter_rms = rms(&proj_audio.stereo()[3 * total_frames / 4..]);
    assert!(
        first_quarter_rms < 1e-6,
        "step-zero master automation must silence first quarter, got {first_quarter_rms}"
    );
    assert!(
        last_quarter_rms > 1e-3,
        "ramped master automation must become audible in last quarter, got {last_quarter_rms}"
    );

    // 2. Track::Instrument automation muting ChannelMix must also silence PostFaderSend on sends-returns-master.
    let srm_bytes =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document: srm_doc,
        assets: srm_assets,
        ..
    } = archive::decode(&mut Cursor::new(srm_bytes), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let mut srm_cand = srm_doc.into_candidate();
    let srm_auth = AllocationAuthority::open(srm_cand.allocation.clone());
    let mut srm_batch = srm_auth.begin();
    let ch_id = srm_cand.instruments[0].channel.id;
    let mute_lane_id = srm_batch.allocate().unwrap();
    if let Track::Instrument(track) = &mut srm_cand.tracks[0] {
        for send in &mut track.sends {
            send.pre_fader = false;
            send.enabled = true;
            send.level = UnitValue::try_from(1.0).unwrap();
        }
        track.automation.push(TrackAutomationLane {
            id: mute_lane_id,
            target: TrackLaneTarget::Absolute(AbsoluteTarget {
                owner: TargetOwner::Channel(ch_id),
                parameter: ParameterSelector::Native(
                    ParameterKey::try_from("mute".to_owned()).unwrap(),
                ),
            }),
            points: vec![AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(1.0).unwrap(),
                curve: AutomationCurve::Step,
            }],
        });
    }
    srm_cand.allocation = srm_batch.candidate_snapshot(&srm_auth).unwrap();
    let srm_muted_snap = registry.open(srm_cand, srm_assets).unwrap().snapshot();
    let srm_muted =
        ArrangementPreview::prepare(&srm_muted_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        rms(srm_muted.stereo()) < 1e-6,
        "automated channel mute must silence both channel and post-fader send, got {}",
        rms(srm_muted.stereo())
    );

    // 3. Pattern clip automation via RelativeTarget::Node + Placement.node_bindings & AutomationClip placement (enabled vs disabled track).
    let mut clip_cand = base_cand.clone();
    let auth = AllocationAuthority::open(clip_cand.allocation.clone());
    let mut batch = auth.begin();
    let filter_id = clip_cand.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .unwrap()
        .id;
    let slot_id = batch.allocate().unwrap();
    let pat_lane_id = batch.allocate().unwrap();
    clip_cand.patterns[0].node_slots.push(NodeBindingSlot {
        id: slot_id,
        name: "Filter".into(),
    });
    clip_cand.patterns[0].automation.push(ClipLane {
        id: pat_lane_id,
        target: RelativeTarget::Node {
            slot: slot_id,
            parameter: ParameterSelector::Native(
                ParameterKey::try_from("cutoff".to_owned()).unwrap(),
            ),
        },
        points: vec![
            ClipPoint {
                at: ClipTick::new(0),
                value: UnitValue::try_from(0.05).unwrap(),
                curve: AutomationCurve::Linear,
            },
            ClipPoint {
                at: ClipTick::new(960),
                value: UnitValue::try_from(0.95).unwrap(),
                curve: AutomationCurve::Step,
            },
        ],
    });
    if let Placement::Pattern(pp) = &mut clip_cand.placements[0] {
        pp.node_bindings.push(NodeBinding {
            slot: slot_id,
            node: Some(filter_id),
        });
    }
    clip_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let pat_clip_snap = registry.open(clip_cand, assets.clone()).unwrap().snapshot();
    let pat_clip_audio =
        ArrangementPreview::prepare(&pat_clip_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let diff = pat_clip_audio
        .stereo()
        .iter()
        .zip(baseline.stereo().iter())
        .map(|(a, b)| (a[0] - b[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        diff > 1e-2,
        "pattern clip cutoff automation must audibly alter rendered output, max diff={diff}"
    );

    // 4. Placement::Automation + AutomationClip + enabled/disabled AutomationTrack.
    let mut auto_clip_cand = base_cand;
    let auth = AllocationAuthority::open(auto_clip_cand.allocation.clone());
    let mut batch = auth.begin();
    let auto_track_id = batch.allocate().unwrap();
    let auto_clip_id = batch.allocate().unwrap();
    let auto_lane_id = batch.allocate().unwrap();
    let auto_place_id = batch.allocate().unwrap();
    let master_id = auto_clip_cand.master.id;
    auto_clip_cand
        .tracks
        .push(Track::Automation(AutomationTrack {
            id: auto_track_id,
            metadata: TrackMetadata {
                name: "Master Auto".into(),
                description: String::new(),
                color: ProjectColor::new([128, 128, 255, 255]),
            },
            enabled: true,
            target: Some(TargetOwner::Bus(master_id)),
            automation: vec![],
        }));
    auto_clip_cand.automation_clips.push(AutomationClip {
        id: auto_clip_id,
        name: "Mute Master".into(),
        description: String::new(),
        length: ClipLength::try_from(960).unwrap(),
        node_slots: vec![],
        lanes: vec![ClipLane {
            id: auto_lane_id,
            target: RelativeTarget::ThisTarget(ParameterSelector::Native(
                ParameterKey::try_from("volume".to_owned()).unwrap(),
            )),
            points: vec![ClipPoint {
                at: ClipTick::new(0),
                value: UnitValue::try_from(0.0).unwrap(),
                curve: AutomationCurve::Step,
            }],
        }],
    });
    auto_clip_cand
        .placements
        .push(Placement::Automation(AutomationPlacement {
            id: auto_place_id,
            clip: auto_clip_id,
            track: auto_track_id,
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Repeat,
            node_bindings: vec![],
        }));
    auto_clip_cand.allocation = batch.candidate_snapshot(&auth).unwrap();

    let enabled_snap = registry
        .open(auto_clip_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let enabled_audio =
        ArrangementPreview::prepare(&enabled_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        rms(enabled_audio.stereo()) < 1e-6,
        "enabled AutomationPlacement setting master volume 0 must silence output, got {}",
        rms(enabled_audio.stereo())
    );

    // Disabling the AutomationTrack restores baseline audio bit-exact!
    for t in &mut auto_clip_cand.tracks {
        if let Track::Automation(at) = t
            && at.id == auto_track_id
        {
            at.enabled = false;
        }
    }
    let disabled_snap = registry.open(auto_clip_cand, assets).unwrap().snapshot();
    let disabled_audio =
        ArrangementPreview::prepare(&disabled_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert_eq!(disabled_audio.stereo(), baseline.stereo());
}

#[test]
fn review_regression_automation_bounds_endpoints_origins_and_shared_tracks() {
    use perty_engine::{
        profile::HostProfile,
        quantities::{ChannelLayout, SampleRate},
        time::FrameCount,
    };
    use perty_project::{
        document::InstrumentTrack,
        notes::TickSpan,
        occurrence::{PlacementPass, TransportPass},
        placement_source::PlacementSourceRequest,
    };
    use perty_render::owned_patch;

    let (base_cand, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(16));

    // 1. Clip boundary endpoint: linear ramp 0 -> 960 on a 960-tick placement must ramp to 1.0
    //    (not collapse to constant 0.0).
    let mut clip_cand = base_cand.clone();
    let auth = AllocationAuthority::open(clip_cand.allocation.clone());
    let mut batch = auth.begin();
    let clip_id = batch.allocate().unwrap();
    let lane_id = batch.allocate().unwrap();
    let track_id = batch.allocate().unwrap();
    let place_id = batch.allocate().unwrap();
    let master_id = clip_cand.master.id;
    clip_cand.automation_clips.push(AutomationClip {
        id: clip_id,
        name: "Boundary Ramp".into(),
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
                    curve: AutomationCurve::Linear,
                },
                ClipPoint {
                    at: ClipTick::new(960),
                    value: UnitValue::try_from(1.0).unwrap(),
                    curve: AutomationCurve::Linear,
                },
            ],
        }],
    });
    clip_cand.tracks.push(Track::Automation(AutomationTrack {
        id: track_id,
        metadata: TrackMetadata {
            name: "Master Auto".into(),
            description: String::new(),
            color: ProjectColor::new([128, 128, 128, 255]),
        },
        enabled: true,
        target: Some(TargetOwner::Bus(master_id)),
        automation: Vec::new(),
    }));
    clip_cand
        .placements
        .push(Placement::Automation(AutomationPlacement {
            id: place_id,
            track: track_id,
            clip: clip_id,
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            node_bindings: vec![],
        }));
    clip_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let clip_snap = registry
        .open(clip_cand.clone(), assets.clone())
        .unwrap()
        .snapshot();
    let clip_audio =
        ArrangementPreview::prepare(&clip_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let frames = clip_audio.stereo().len();
    let late_rms = rms(&clip_audio.stereo()[frames / 2..]);
    assert!(
        late_rms > 1e-3,
        "boundary-aligned linear ramp (0..=960) must reach audible gain, got {late_rms}"
    );

    // 2. Repeating clip with huge length_override bounded by a short stop_tick compiles without
    //    unbounded expansion, and its merged event_inputs align 1-to-1 with stream().events().
    let mut rep_cand = clip_cand;
    if let Some(Placement::Automation(ap)) = rep_cand.placements.last_mut() {
        ap.loop_mode = LoopMode::Repeat;
        ap.length_override = Some(TickSpan::new(100_000_000));
    }
    let rep_snap = registry.open(rep_cand, assets.clone()).unwrap().snapshot();
    let pat_place_id = rep_snap
        .document()
        .data()
        .placements
        .iter()
        .find_map(|p| match p {
            Placement::Pattern(pp) => Some(pp.id),
            Placement::Automation(_) => None,
        })
        .unwrap();
    let short_req = PlacementSourceRequest::new(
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
    let program = owned_patch::compile(
        &rep_snap,
        &[short_req],
        host,
        test_limits(host),
        owned_patch::MixPolicy::FloatHeadroom,
    )
    .expect("short stop_tick must bound huge repeating automation clip");
    let stream_events = program.notes().stream().events();
    let origins = program.notes().event_inputs();
    assert_eq!(stream_events.len(), origins.len());
    for (ev, origin) in stream_events.iter().zip(origins.iter()) {
        match ev.payload() {
            perty_engine::schedule::exact::ExactCompiledPayload::SetParameter { .. } => {
                assert!(
                    origin.note_input().is_none(),
                    "control event must carry Control origin"
                );
            }
            _ => {
                assert!(
                    origin.note_input().is_some(),
                    "note event must carry Note origin"
                );
            }
        }
    }
    // Without stop_tick, the same 100M-tick repeating clip must be refused before allocation.
    assert!(
        owned_patch::compile(
            &rep_snap,
            &[],
            host,
            test_limits(host),
            owned_patch::MixPolicy::FloatHeadroom,
        )
        .is_err(),
        "unbounded repeating automation clip exceeding event budget must be refused before allocation"
    );

    // 3. Shared-instrument tracks must refuse independent track-mix automation rather than
    //    silently aliasing SharedInstanceTrackMix.
    let mut shared_cand = base_cand;
    let auth = AllocationAuthority::open(shared_cand.allocation.clone());
    let mut batch = auth.begin();
    let inst_id = shared_cand.instruments[0].id;
    let track2_id = batch.allocate().unwrap();
    let auto_lane_id = batch.allocate().unwrap();
    let base_track = match &shared_cand.tracks[0] {
        Track::Instrument(t) => t.clone(),
        _ => panic!("expected instrument track"),
    };
    shared_cand.tracks.push(Track::Instrument(InstrumentTrack {
        id: track2_id,
        metadata: TrackMetadata {
            name: "Shared Sibling".into(),
            description: String::new(),
            color: base_track.metadata.color,
        },
        instrument: Some(inst_id),
        mix: base_track.mix,
        sends: Vec::new(),
        automation: vec![TrackAutomationLane {
            id: auto_lane_id,
            target: TrackLaneTarget::Absolute(AbsoluteTarget {
                owner: TargetOwner::Track(track2_id),
                parameter: ParameterSelector::Native(
                    ParameterKey::try_from("mute".to_owned()).unwrap(),
                ),
            }),
            points: vec![AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::try_from(1.0).unwrap(),
                curve: AutomationCurve::Step,
            }],
        }],
    }));
    shared_cand.allocation = batch.candidate_snapshot(&auth).unwrap();
    let shared_snap = registry.open(shared_cand, assets).unwrap().snapshot();
    assert!(
        ArrangementPreview::prepare(&shared_snap, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "shared-instrument track mix automation must be refused rather than aliasing sibling tracks"
    );
}

/// The later lane wins where two lanes write one parameter at one tick.
#[test]
fn the_later_of_two_lanes_on_one_parameter_wins_a_tie() {
    let (base, assets) = decode_subtractive();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let mut loudness = |levels: [f32; 2]| {
        let mut project = base.clone();
        let authority = AllocationAuthority::open(project.allocation.clone());
        let mut batch = authority.begin();
        let master = project.master.id;
        for level in levels {
            project.automation.push(ProjectAutomationLane {
                id: batch.allocate().unwrap(),
                target: AbsoluteTarget {
                    owner: TargetOwner::Bus(master),
                    parameter: ParameterSelector::Native(
                        ParameterKey::try_from("volume".to_owned()).unwrap(),
                    ),
                },
                points: vec![AutomationPoint {
                    at: SongTick::new(0),
                    value: UnitValue::try_from(level).unwrap(),
                    curve: AutomationCurve::Step,
                }],
            });
        }
        project.allocation = batch.candidate_snapshot(&authority).unwrap();
        let snapshot = registry.open(project, assets.clone()).unwrap().snapshot();
        let audio = ArrangementPreview::prepare(&snapshot, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
        rms(audio.stereo())
    };
    assert!(loudness([1.0, 0.0]) < 1e-6);
    assert!(loudness([0.0, 1.0]) > 1e-3);
}
