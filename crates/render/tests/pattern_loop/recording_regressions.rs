//! Recording faults found in review.
use super::*;
use perty_render::owned_patch::jobs::RecordingSourceId;

#[test]
fn pattern_loop_live_recording_reread_regressions_audible_seal_multipass_budget_exact_wrap_fence_and_delayed_fenced_onset()
 {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, LoopNoteArmContext, LoopSegmentEnding, MappingEvidence, NoteDestination,
        RecordedNoteCount, RecordedPassCount, RecordedPassId, RecordingBytes, RecordingLimits,
        RecordingQuantization, SourceInterval,
    };

    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY; // 24,000 frames/pass, 25 frames/tick
    let base_snap = service.read().snapshot().clone();
    let mut pcm = vec![0.0_f32; 256 * 2];

    let make_limits = |notes: usize| RecordingLimits {
        rows: CaptureRowCount::new(4),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(notes),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let make_arm = |passes: usize| LoopNoteArmContext {
        base: base_snap.clone(),
        pattern: pattern_id,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(passes).unwrap(),
    };

    // 1. B5: Held note at tick 800 when producer is in pass 2 (25,600) and consumed crosses pass 1
    //    (24,064) must seal at source.end() = 960, NOT truncated [800, 801)!
    let mut p_b5 =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    p_b5.arm_recording(LoopRecordConfig {
        arm: make_arm(1),
        limits: make_limits(16),
        lateness_allowance: FrameCount::new(8_192),
        monitor_input: true,
        count_in_frames: FrameCount::ZERO,
    })
    .unwrap();
    let src_b5 = p_b5
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while p_b5.clock().rendered_frames().as_u64() < 20_000 {
        let _ = p_b5.render(&mut pcm).unwrap();
    }
    p_b5.record_consumed_frames(FrameCount::new(20_000))
        .unwrap();
    while p_b5.clock().rendered_frames().as_u64() < 25_600 {
        let _ = p_b5.render(&mut pcm).unwrap();
    }
    let _ = p_b5
        .push_recording_input(
            src_b5,
            SampleTime::new(20_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    p_b5.record_consumed_frames(FrameCount::new(24_064))
        .unwrap();
    let sealed_b5 = p_b5.take_sealed_recording().unwrap();
    assert_eq!(sealed_b5.segments().len(), 1);
    assert_eq!(sealed_b5.segments()[0].start, SongTick::new(800));
    assert_eq!(
        sealed_b5.segments()[0].end,
        SongTick::new(960),
        "B5: held note on MaxPassesReached must close at source.end()=960, not producer tick"
    );
    p_b5.interrupt().unwrap();

    // 2. B6: Multi-pass segment reservation prevents sealed take from exceeding projection_notes,
    //    and releasing a note reclaims unused future-pass reservations immediately.
    let mut p_b6 =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    let b6_limits = make_limits(4);
    p_b6.arm_recording(LoopRecordConfig {
        arm: make_arm(4),
        limits: b6_limits,
        lateness_allowance: FrameCount::new(8_192),
        monitor_input: false,
        count_in_frames: FrameCount::ZERO,
    })
    .unwrap();
    let src_b6 = p_b6
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while p_b6.clock().rendered_frames().as_u64() < 4_000 {
        let _ = p_b6.render(&mut pcm).unwrap();
    }
    // 1st note in pass 1 reserves 4 segments (passes 1..=4).
    assert!(matches!(
        p_b6.push_recording_input(
            src_b6,
            SampleTime::new(1_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap()
        .capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    // 2nd simultaneous note in pass 1 would require 8 > 4 segments -> RefusedCapacityExhausted!
    assert_eq!(
        p_b6.push_recording_input(
            src_b6,
            SampleTime::new(1_500),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(64).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap()
        .capture,
        CaptureEventDisposition::RefusedCapacityExhausted
    );
    // Releasing note 1 in pass 1 reclaims 3 unused pass reservations!
    assert!(matches!(
        p_b6.push_recording_input(
            src_b6,
            SampleTime::new(2_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(60).unwrap(),
            },
        )
        .unwrap()
        .capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    // In pass 2 (3 remaining passes <= 3 remaining budget), a new held note now succeeds AND
    // projects within b6_limits even if held to the end of pass 4!
    while p_b6.clock().rendered_frames().as_u64() < 26_000 {
        let _ = p_b6.render(&mut pcm).unwrap();
    }
    assert!(matches!(
        p_b6.push_recording_input(
            src_b6,
            SampleTime::new(25_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(64).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap()
        .capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    while p_b6.is_recording_armed() {
        let _ = p_b6.render(&mut pcm).unwrap();
    }
    let sealed_b6 = p_b6.take_sealed_recording().unwrap();
    let proj_b6 = sealed_b6.project(b6_limits).unwrap();
    assert_eq!(proj_b6.segments.len(), 4);
    p_b6.interrupt().unwrap();

    // 3. B7 & B3: Exact-wrap fence (frame 24,000), rounded legato ordering (NoteOn @ 23,990
    //    before NoteOff @ 23,995), and delayed historical NoteOn (`at < fence`) on fenced source.
    let mut p_b7 =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    p_b7.arm_recording(LoopRecordConfig {
        arm: make_arm(3),
        limits: make_limits(32),
        lateness_allowance: FrameCount::new(16_000),
        monitor_input: true,
        count_in_frames: FrameCount::ZERO,
    })
    .unwrap();
    let src_fence = p_b7
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    let src_legato = p_b7
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();

    while p_b7.clock().rendered_frames().as_u64() < 26_000 {
        let _ = p_b7.render(&mut pcm).unwrap();
    }

    // Held note on src_fence started in pass 1, fenced at EXACT pass 1->2 wrap (frame 24,000).
    let _ = p_b7
        .push_recording_input(
            src_fence,
            SampleTime::new(12_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert!(
        !p_b7
            .fence_recording_source(src_fence, SampleTime::new(24_000))
            .unwrap()
    );
    assert_eq!(p_b7.active_monitored_notes(), 0);

    // B3: Delayed historical NoteOn (`at = 15,000 < fence = 24,000`) on already-fenced src_fence
    //     is captured cleanly WITHOUT opening a new stranded monitor voice!
    let hist = p_b7
        .push_recording_input(
            src_fence,
            SampleTime::new(15_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(62).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert!(matches!(
        hist.capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    assert!(hist.monitor.is_none());
    assert_eq!(p_b7.active_monitored_notes(), 0);

    // B7: Rounded NoteOn in pass 2 (frame 23,990 -> rounds to pass 2 tick 0) with smaller `at`
    //     than rounded NoteOff for pass-1 note (frame 23,995 -> rounds to pass 2 tick 0).
    let _ = p_b7
        .push_recording_input(
            src_legato,
            SampleTime::new(12_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(64).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    let _ = p_b7
        .push_recording_input(
            src_legato,
            SampleTime::new(23_990),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(67).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    let _ = p_b7
        .push_recording_input(
            src_legato,
            SampleTime::new(23_995),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(64).unwrap(),
            },
        )
        .unwrap();
    let _ = p_b7
        .push_recording_input(
            src_legato,
            SampleTime::new(25_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(67).unwrap(),
            },
        )
        .unwrap();

    let sealed_b7 = p_b7.disarm_recording().unwrap();
    let pass1 = RecordedPassId::try_new(1).unwrap();
    let pass2 = RecordedPassId::try_new(2).unwrap();

    // Key 60 (fenced at exact wrap 24,000): ONLY 1 segment in pass 1 [480, 960), ZERO carry-in in pass 2!
    let segs_60: Vec<_> = sealed_b7
        .segments()
        .iter()
        .filter(|s| s.pitch == MidiNote::new(60).unwrap())
        .collect();
    assert_eq!(
        segs_60.len(),
        1,
        "B7: exact-wrap fence must not fabricate pass-2 carry-in"
    );
    assert_eq!(segs_60[0].pass, pass1);
    assert_eq!(segs_60[0].end, SongTick::new(960));

    // Key 64 (rounded NoteOff @ 23,995 after rounded NoteOn @ 23,990): ONLY 1 segment in pass 1!
    let segs_64: Vec<_> = sealed_b7
        .segments()
        .iter()
        .filter(|s| s.pitch == MidiNote::new(64).unwrap())
        .collect();
    assert_eq!(
        segs_64.len(),
        1,
        "B7: rounded NoteOff behind earlier rounded NoteOn must still close pass 1 cleanly"
    );
    assert_eq!(segs_64[0].pass, pass1);
    assert_eq!(segs_64[0].end, SongTick::new(960));
    assert_eq!(segs_64[0].ending, LoopSegmentEnding::KeyRelease);

    // Key 67 (rounded NoteOn @ 23,990): starts in pass 2 at tick 0.
    let seg_67 = sealed_b7
        .segments()
        .iter()
        .find(|s| s.pitch == MidiNote::new(67).unwrap())
        .unwrap();
    assert_eq!(seg_67.pass, pass2);
    assert_eq!(seg_67.start, SongTick::new(0));
    assert_eq!(seg_67.ending, LoopSegmentEnding::KeyRelease);

    // 4. B7-a / B7-b / B5-residual:
    //    - Same-wrap-frame NoteOn + NoteOff pair (both at exact frame 24,000) closes cleanly in
    //      pass 2 as a 1-tick KeyRelease (never orphaned as a multi-pass held note).
    //    - Half-tick-rounded NoteOn (23,995 -> pass 2 tick 0) disarmed while frontier is still in
    //      pass 1 (frame 23,996) closes at 1 tick [0, 1), NOT a full pass [0, 960).
    let mut p_wrap =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    p_wrap
        .arm_recording(LoopRecordConfig {
            arm: make_arm(3),
            limits: make_limits(16),
            lateness_allowance: FrameCount::new(8_192),
            monitor_input: false,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    let src_wrap = p_wrap
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while p_wrap.clock().rendered_frames().as_u64() < 24_064 {
        let _ = p_wrap.render(&mut pcm).unwrap();
    }
    let _ = p_wrap
        .push_recording_input(
            src_wrap,
            SampleTime::new(24_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(72).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    let _ = p_wrap
        .push_recording_input(
            src_wrap,
            SampleTime::new(24_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(72).unwrap(),
            },
        )
        .unwrap();
    let sealed_wrap = p_wrap.disarm_recording().unwrap();
    let segs_72: Vec<_> = sealed_wrap
        .segments()
        .iter()
        .filter(|s| s.pitch == MidiNote::new(72).unwrap())
        .collect();
    assert_eq!(segs_72.len(), 1);
    assert_eq!(segs_72[0].pass, pass2);
    assert_eq!(segs_72[0].start, SongTick::new(0));
    assert_eq!(segs_72[0].end, SongTick::new(1));
    assert_eq!(segs_72[0].ending, LoopSegmentEnding::KeyRelease);

    // B5 residual: half-tick-rounded NoteOn at frame 23,995 (rounds to pass 2 tick 0) disarmed
    // while frontier is still in pass 1 (frame 23,996) must close at [0, 1), NOT [0, 960).
    let mut p_round_disarm =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    p_round_disarm
        .arm_recording(LoopRecordConfig {
            arm: make_arm(3),
            limits: make_limits(16),
            lateness_allowance: FrameCount::new(8_192),
            monitor_input: false,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    let src_rd = p_round_disarm
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while p_round_disarm.clock().rendered_frames().as_u64() < 23_996 {
        let step = (23_996 - p_round_disarm.clock().rendered_frames().as_u64()).min(256) as usize;
        let mut small = vec![0.0_f32; step * 2];
        let _ = p_round_disarm.render(&mut small).unwrap();
    }
    let _ = p_round_disarm
        .push_recording_input(
            src_rd,
            SampleTime::new(23_995),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(74).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    let sealed_rd = p_round_disarm.disarm_recording().unwrap();
    assert_eq!(sealed_rd.segments().len(), 1);
    assert_eq!(sealed_rd.segments()[0].pass, pass2);
    assert_eq!(sealed_rd.segments()[0].start, SongTick::new(0));
    assert_eq!(
        sealed_rd.segments()[0].end,
        SongTick::new(1),
        "B5: disarm while frontier is in pass 1 must close rounded pass-2 note at [0, 1)"
    );

    // B7-b: half-tick-rounded NoteOn at frame 23,995 fenced at exact wrap 24,000 must close at
    // [0, 1) (not a full-pass phantom [0, 960)).
    let mut p_round_fence =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    p_round_fence
        .arm_recording(LoopRecordConfig {
            arm: make_arm(3),
            limits: make_limits(16),
            lateness_allowance: FrameCount::new(8_192),
            monitor_input: false,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    let src_rf = p_round_fence
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while p_round_fence.clock().rendered_frames().as_u64() < 24_064 {
        let _ = p_round_fence.render(&mut pcm).unwrap();
    }
    let _ = p_round_fence
        .push_recording_input(
            src_rf,
            SampleTime::new(23_995),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(76).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert!(
        p_round_fence
            .fence_recording_source(src_rf, SampleTime::new(24_000))
            .unwrap()
    );
    let sealed_rf = p_round_fence.take_sealed_recording().unwrap();
    assert_eq!(sealed_rf.segments().len(), 1);
    assert_eq!(sealed_rf.segments()[0].pass, pass2);
    assert_eq!(sealed_rf.segments()[0].start, SongTick::new(0));
    assert_eq!(
        sealed_rf.segments()[0].end,
        SongTick::new(1),
        "B7-b: wrap fence over rounded pass-2 note must close at [0, 1), not [0, 960)"
    );

    p_b7.interrupt().unwrap();
    p_wrap.interrupt().unwrap();
    p_round_disarm.interrupt().unwrap();
    p_round_fence.interrupt().unwrap();
}

/// A take over a loop of 24,000 frames, armed after `rendered` and `consumed` frames.
fn armed(
    (rendered, consumed): (u64, u64),
    offset: i64,
    count_in: u64,
    passes: usize,
) -> (PatternLoopPlayback, RecordingSourceId) {
    use perty_engine::time::FrameDelta;
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        LoopNoteArmContext, MappingEvidence, NoteDestination, RecordedPassCount,
        RecordingQuantization, SourceInterval,
    };

    let (service, pattern, instrument) = open_subtractive_service(120.0, 960);
    let base = service.read().snapshot().clone();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base, pattern, instrument, rate).unwrap();
    let mut pcm = vec![0.0_f32; 64 * 2];
    while player.clock().rendered_frames().as_u64() < rendered {
        let _ = player.render(&mut pcm).unwrap();
    }
    player
        .record_consumed_frames(FrameCount::new(consumed))
        .unwrap();
    player
        .clock_mut()
        .set_calibrated_offset(FrameDelta::new(offset))
        .unwrap();
    player
        .arm_recording(LoopRecordConfig {
            arm: LoopNoteArmContext {
                base,
                pattern,
                source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
                destination: NoteDestination {
                    origin: ClipTick::new(0),
                    evidence: MappingEvidence::ExplicitPatternOrigin,
                },
                mode: NoteCommitMode::Overdub,
                quantization: RecordingQuantization::Off,
                max_passes: RecordedPassCount::try_new(passes).unwrap(),
            },
            limits: limits(),
            lateness_allowance: FrameCount::new(100),
            monitor_input: true,
            count_in_frames: FrameCount::new(count_in),
        })
        .unwrap();
    let source = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    (player, source)
}

fn press(pitch: u8) -> CaptureSourceEvent {
    CaptureSourceEvent::NoteOn {
        key: MidiNote::new(pitch).unwrap(),
        velocity: vel(0.8),
    }
}

/// The start of each note of the take, in ticks of 25 frames.
fn starts(player: &mut PatternLoopPlayback) -> Vec<u64> {
    let sealed = player.disarm_recording().unwrap();
    (sealed.segments().iter())
        .map(|segment| segment.start.as_u64())
        .collect()
}

#[test]
fn every_input_of_a_take_gets_the_calibrated_offset_once() {
    for (consumed, offset, tick) in [
        (1000, 250, 50),
        (1000, 0, 40),
        (1000, -250, 30),
        // Armed before the first frame is heard.
        (100, -250, 30),
    ] {
        let (mut player, source) = armed((4096, consumed), offset, 0, 1);
        let early = player
            .push_recording_input(source, SampleTime::new(consumed - 1), press(55))
            .unwrap();
        assert_eq!(
            early.capture,
            CaptureEventDisposition::RefusedBeforeWindow,
            "offset {offset}"
        );
        player
            .record_consumed_frames(FrameCount::new(1000))
            .unwrap();
        let _ = player
            .push_recording_input(source, SampleTime::new(1000), press(60))
            .unwrap();
        let _ = player.push_live_recording_input(source, press(64)).unwrap();
        assert_eq!(starts(&mut player), [tick, tick], "offset {offset}");
    }
}

#[test]
fn a_take_near_a_wrap_agrees_with_its_inputs_before_the_device_reports() {
    // The offset puts the listener on the other side of the wrap at 24,000.
    for (rendered, offset, tick) in [(24_064, -250, 953), (23_808, 250, 2)] {
        let (mut player, source) = armed((rendered, 0), offset, 0, 1);
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        assert_eq!(starts(&mut player), [tick], "offset {offset}");
    }
}

#[test]
fn a_count_in_ends_when_its_last_frame_is_heard() {
    for offset in [-500_i64, 0, 500] {
        let (mut player, source) = armed((9_984, 6_000), offset, 24_000 - 9_984, 1);
        let mut pcm = vec![0.0_f32; 64 * 2];
        while player.clock().rendered_frames().as_u64() < 25_600 {
            let _ = player.render(&mut pcm).unwrap();
        }
        let start = 24_000_u64.checked_add_signed(-offset).unwrap();
        player
            .record_consumed_frames(FrameCount::new(start - 1))
            .unwrap();
        let early = player.push_live_recording_input(source, press(55)).unwrap();
        assert_eq!(
            early.capture,
            CaptureEventDisposition::CountInIgnored,
            "offset {offset}"
        );
        player
            .record_consumed_frames(FrameCount::new(start))
            .unwrap();
        assert!(player.is_recording_armed(), "offset {offset}");
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        assert_eq!(starts(&mut player), [0], "offset {offset}");
    }
}

#[test]
fn a_source_fenced_just_after_a_wrap_keeps_the_new_pass() {
    let (mut player, source) = armed((24_064, 23_000), 0, 0, 2);
    let _ = player.push_live_recording_input(source, press(60)).unwrap();
    // The recorder has not observed the wrap when the fence arrives.
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(24_020))
        .unwrap();
    // Less than a tick after the wrap, and nearest to the first tick.
    assert!(
        player
            .fence_recording_source(source, SampleTime::new(24_020))
            .unwrap()
    );
    let sealed = player.take_sealed_recording().unwrap();
    assert_eq!(sealed.passes().len(), 2);
    assert_eq!(sealed.segments().len(), 2);
}

#[test]
fn a_take_armed_before_the_first_frame_is_heard_ends_with_its_only_pass() {
    let (mut player, source) = armed((24_064, 100), -250, 0, 1);
    let mut pcm = vec![0.0_f32; 64 * 2];
    while player.clock().rendered_frames().as_u64() < 25_600 {
        let _ = player.render(&mut pcm).unwrap();
    }
    assert!(player.is_recording_armed());
    let _ = player
        .push_recording_input(source, SampleTime::new(100), press(55))
        .unwrap();
    player
        .record_consumed_frames(FrameCount::new(24_250))
        .unwrap();
    assert!(!player.is_recording_armed());
}

#[test]
fn a_take_begins_in_the_pass_where_its_count_in_ends() {
    // Capture opens just before the wrap at 24,000, and the first thing that the recorder
    // learns comes after it.
    let (mut player, first) = armed((9_984, 6_000), 0, 23_950 - 9_984, 2);
    let second = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    let mut pcm = vec![0.0_f32; 64 * 2];
    while player.clock().rendered_frames().as_u64() < 24_064 {
        let _ = player.render(&mut pcm).unwrap();
    }
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(24_030))
        .unwrap();
    let all = player
        .fence_recording_source(first, SampleTime::new(24_030))
        .unwrap();
    assert!(!all);
    let delayed = player
        .push_recording_input(second, SampleTime::new(23_950), press(60))
        .unwrap();
    assert!(
        matches!(delayed.capture, CaptureEventDisposition::Recorded { .. }),
        "{:?}",
        delayed.capture
    );
    let sealed = player.disarm_recording().unwrap();
    assert_eq!(sealed.passes().len(), 2);
    assert_eq!(sealed.segments()[0].start.as_u64(), 958);
}

#[test]
fn an_offset_cannot_point_before_a_seek_whose_history_is_gone() {
    let (mut player, _) = armed((512, 0), 0, 0, 1);
    let _ = player.disarm_recording().unwrap();
    player.seek(ClipTick::new(480)).unwrap();
    player.record_consumed_frames(FrameCount::new(512)).unwrap();
    // Both before the seek, and one of them before the first frame.
    for offset in [-100, -600] {
        let offset = perty_engine::time::FrameDelta::new(offset);
        assert!(player.clock_mut().set_calibrated_offset(offset).is_err());
    }
}

#[test]
fn a_release_at_a_wrap_keeps_the_pass_it_closes_and_opens_no_other() {
    // The wrap is the end of the take, or one more pass may follow.
    for passes in [2, 3] {
        let (mut player, source) = armed((1024, 1000), 0, 0, passes);
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        let mut pcm = vec![0.0_f32; 64 * 2];
        while player.clock().rendered_frames().as_u64() < 48_640 {
            let _ = player.render(&mut pcm).unwrap();
        }
        // The recorder knows of the first wrap only.
        player
            .record_consumed_frames(FrameCount::new(24_000))
            .unwrap();
        let release = CaptureSourceEvent::NoteOff {
            key: MidiNote::new(60).unwrap(),
        };
        let released = player
            .push_recording_input(source, SampleTime::new(48_000), release)
            .unwrap();
        let CaptureEventDisposition::Recorded { pass, .. } = released.capture else {
            panic!("{:?}", released.capture);
        };
        assert_eq!(pass.as_u64(), 2, "the pass that it closes");
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.passes().len(), 2);
        let ends: Vec<_> = (sealed.segments().iter())
            .map(|segment| segment.end.as_u64())
            .collect();
        assert_eq!(ends, [960, 960]);
    }
}

#[test]
fn a_take_that_is_over_before_the_recorder_learns_of_it_has_all_its_passes() {
    // Capture opens at the wrap at 24,000 and may last one pass.
    let after = || {
        let (mut player, source) = armed((9_984, 6_000), 0, 24_000 - 9_984, 1);
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        let mut pcm = vec![0.0_f32; 64 * 2];
        while player.clock().rendered_frames().as_u64() < 48_640 {
            let _ = player.render(&mut pcm).unwrap();
        }
        (player, source)
    };
    let (mut player, _) = after();
    // The last half tick of the count-in is not the end of the take.
    let count_in = SampleTime::new(23_995);
    assert!(!player.end_recording_passes_before(count_in).unwrap());
    let over = SampleTime::new(48_100);
    assert!(player.end_recording_passes_before(over).unwrap());
    assert_eq!(player.take_sealed_recording().unwrap().passes().len(), 1);

    let (mut player, source) = after();
    let release = CaptureSourceEvent::NoteOff {
        key: MidiNote::new(60).unwrap(),
    };
    let _ = player
        .push_recording_input(source, SampleTime::new(48_000), release)
        .unwrap();
    assert_eq!(player.disarm_recording().unwrap().passes().len(), 1);
}

#[test]
fn a_key_that_is_still_held_lasts_as_long_as_the_latest_input() {
    // One key is released at the wrap or before it, ahead of what the recorder has observed.
    for (released, end) in [(24_000, 960), (23_750, 950)] {
        let (mut player, source) = armed((1024, 1000), 0, 0, 3);
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        let _ = player.push_live_recording_input(source, press(64)).unwrap();
        let mut pcm = vec![0.0_f32; 64 * 2];
        while player.clock().rendered_frames().as_u64() < 24_064 {
            let _ = player.render(&mut pcm).unwrap();
        }
        player
            .record_consumed_frames(FrameCount::new(23_500))
            .unwrap();
        let release = CaptureSourceEvent::NoteOff {
            key: MidiNote::new(60).unwrap(),
        };
        let _ = player
            .push_recording_input(source, SampleTime::new(released), release)
            .unwrap();
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.passes().len(), 1);
        let ends: Vec<_> = (sealed.segments().iter())
            .map(|segment| segment.end.as_u64())
            .collect();
        assert_eq!(ends, [end, end]);
    }
}

#[test]
fn a_pedal_keeps_a_take_from_being_projected_as_notes_alone() {
    for pressed in [false, true] {
        let (mut player, source) = armed((1024, 1000), 0, 0, 1);
        let _ = player.push_live_recording_input(source, press(60)).unwrap();
        let pedal = CaptureSourceEvent::SustainPedal { pressed };
        let _ = player.push_live_recording_input(source, pedal).unwrap();
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.segments().len(), 1);
        assert_eq!(sealed.project(limits()).unwrap().controllers, pressed);
    }
}

#[test]
fn a_pedal_that_a_full_take_refuses_is_not_forgotten() {
    for pressed in [false, true] {
        let (mut player, source) = armed((1024, 1000), 0, 0, 1);
        let mut push = |pressed| {
            let pedal = CaptureSourceEvent::SustainPedal { pressed };
            let outcome = player.push_live_recording_input(source, pedal).unwrap();
            outcome.capture == CaptureEventDisposition::RefusedCapacityExhausted
        };
        while !push(false) {}
        assert!(push(pressed));
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.project(limits()).unwrap().controllers, pressed);
    }
}

#[test]
fn a_count_in_keeps_the_last_state_of_pedal_and_keys() {
    for reversed in [false, true] {
        let (mut player, source) = armed((1024, 1000), 0, 1000, 1);
        let mut push = |at, event| {
            let at = SampleTime::new(at);
            let outcome = player.push_recording_input(source, at, event).unwrap();
            assert_eq!(outcome.capture, CaptureEventDisposition::CountInIgnored);
        };
        let key = MidiNote::new(60).unwrap();
        let down = CaptureSourceEvent::SustainPedal { pressed: true };
        let up = CaptureSourceEvent::SustainPedal { pressed: false };
        let release = CaptureSourceEvent::NoteOff { key };
        if reversed {
            push(1200, down);
            push(1100, up);
            push(1200, release);
            push(1100, press(60));
        } else {
            push(1100, down);
            push(1200, up);
            push(1100, press(60));
            push(1200, release);
        }
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.project(limits()).unwrap().controllers, reversed);
    }
}

#[test]
fn a_key_from_the_count_in_that_is_pressed_again_has_one_release() {
    let (mut player, source) = armed((1024, 1000), 0, 64, 1);
    let mut push = |at, event| {
        let outcome = player.push_recording_input(source, SampleTime::new(at), event);
        outcome.unwrap().capture
    };
    let key = MidiNote::new(60).unwrap();
    let release = CaptureSourceEvent::NoteOff { key };
    assert_eq!(
        push(1030, press(60)),
        CaptureEventDisposition::CountInIgnored
    );
    // A silent onset does not press a key.
    let other = MidiNote::new(62).unwrap();
    let silent = CaptureSourceEvent::NoteOn {
        key: other,
        velocity: perty_project::notes::NoteVelocity::new(perty_project::sampling::UnitValue::MIN),
    };
    assert_eq!(push(1030, silent), CaptureEventDisposition::CountInIgnored);
    assert_eq!(
        push(1100, CaptureSourceEvent::NoteOff { key: other }),
        CaptureEventDisposition::RefusedUnmatchedRelease
    );
    for event in [press(60), release] {
        let recorded = push(1100, event);
        assert!(
            matches!(recorded, CaptureEventDisposition::Recorded { .. }),
            "{recorded:?}"
        );
    }
    assert_eq!(
        push(1100, release),
        CaptureEventDisposition::RefusedUnmatchedRelease
    );
    let sealed = player.disarm_recording().unwrap();
    assert_eq!(sealed.unmatched_releases(), 2);
}

#[test]
fn a_pedal_that_comes_too_late_is_not_forgotten() {
    for pressed in [false, true] {
        let (mut player, source) = armed((1024, 1000), 0, 0, 1);
        let mut pcm = vec![0.0_f32; 512 * 2];
        let _ = player.render(&mut pcm).unwrap();
        player
            .record_consumed_frames(FrameCount::new(1500))
            .unwrap();
        let pedal = CaptureSourceEvent::SustainPedal { pressed };
        let late = player
            .push_recording_input(source, SampleTime::new(1100), pedal)
            .unwrap();
        assert!(matches!(
            late.capture,
            CaptureEventDisposition::RefusedLateInput { .. }
        ));
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.project(limits()).unwrap().controllers, pressed);
    }
}

#[test]
fn an_event_before_the_last_one_of_its_key_is_refused() {
    let release = |key| CaptureSourceEvent::NoteOff {
        key: MidiNote::new(key).unwrap(),
    };
    for early in [release(60), press(60)] {
        let (mut player, source) = armed((1024, 1000), 0, 0, 1);
        let at = SampleTime::new(1100);
        let _ = player.push_recording_input(source, at, press(60)).unwrap();
        let refused = player
            .push_recording_input(source, SampleTime::new(1099), early)
            .unwrap();
        assert_eq!(refused.capture, CaptureEventDisposition::RefusedOutOfOrder);
        let silent = CaptureSourceEvent::NoteOn {
            key: MidiNote::new(60).unwrap(),
            velocity: perty_project::notes::NoteVelocity::new(
                perty_project::sampling::UnitValue::MIN,
            ),
        };
        let silent = player
            .push_recording_input(source, SampleTime::new(1099), silent)
            .unwrap();
        assert_eq!(
            silent.capture,
            CaptureEventDisposition::RefusedSilentVelocity
        );
        // The same time is in order. A key that the take does not have is counted.
        let ended = player
            .push_recording_input(source, at, release(60))
            .unwrap();
        assert!(matches!(
            ended.capture,
            CaptureEventDisposition::Recorded { .. }
        ));
        // An onset before that release would take the release from the first note.
        let refused = player
            .push_recording_input(source, SampleTime::new(1099), press(60))
            .unwrap();
        assert_eq!(refused.capture, CaptureEventDisposition::RefusedOutOfOrder);
        let _ = player
            .push_recording_input(source, at, release(62))
            .unwrap();
        let sealed = player.disarm_recording().unwrap();
        assert_eq!(sealed.segments().len(), 1);
        assert_eq!(sealed.unmatched_releases(), 1);
    }
}

fn limits() -> perty_project::authoring::recording::RecordingLimits {
    use perty_project::authoring::recording::{
        CaptureRowCount, RecordedNoteCount, RecordingBytes, RecordingLimits,
    };
    RecordingLimits {
        rows: CaptureRowCount::new(4),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(16),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    }
}
