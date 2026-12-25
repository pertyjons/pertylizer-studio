//! Fences, held keys and audible tails while recording.
use super::*;

#[test]
fn pattern_loop_live_recording_fence_releases_monitor_honors_fence_tick_and_allows_earlier_release()
{
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, LoopNoteArmContext, LoopSegmentEnding, MappingEvidence, NoteDestination,
        RecordedNoteCount, RecordedPassCount, RecordingBytes, RecordingLimits,
        RecordingQuantization, SourceInterval,
    };

    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY; // 24,000 frames/pass, 25 frames/tick
    let base_snap = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();

    let limits = RecordingLimits {
        rows: CaptureRowCount::new(4),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let arm = LoopNoteArmContext {
        base: base_snap.clone(),
        pattern: pattern_id,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(2).unwrap(),
    };
    player
        .arm_recording(LoopRecordConfig {
            arm,
            limits,
            lateness_allowance: FrameCount::new(16_000),
            monitor_input: true,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();

    // B4: seek is refused while armed.
    assert!(player.seek(ClipTick::new(120)).is_err());

    let src_a = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    let _src_b = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();

    let mut pcm = vec![0.0_f32; 256 * 2];
    while player.clock().rendered_frames().as_u64() < 14_000 {
        let _ = player.render(&mut pcm).unwrap();
    }

    // Press key 60 at tick 100 (frame 2,500) and key 64 at tick 200 (frame 5,000).
    let _ = player
        .push_recording_input(
            src_a,
            SampleTime::new(2_500),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    let _ = player
        .push_recording_input(
            src_a,
            SampleTime::new(5_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(64).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert_eq!(player.active_monitored_notes(), 2);

    // B7: fence earlier than an already-captured event must be refused!
    assert!(
        player
            .fence_recording_source(src_a, SampleTime::new(4_000))
            .is_err()
    );

    // Fence src_a at tick 480 (frame 12,000):
    // B3: monitored voices for src_a must be released immediately (zero stranded voices!).
    assert!(
        !player
            .fence_recording_source(src_a, SampleTime::new(12_000))
            .unwrap()
    );
    assert_eq!(
        player.active_monitored_notes(),
        0,
        "B3: fencing a source must release its monitored voices immediately"
    );

    // B7: live_preview must NOT show fenced key 64 as still held, and must close it at tick 480.
    let preview = player.live_recording_preview().unwrap().unwrap();
    assert!(
        preview.held_notes.is_empty(),
        "B7: fenced source notes must not remain in live_preview held_notes"
    );

    // B7: a legitimately earlier delayed NoteOff (`at < fence`, tick 300 = frame 7,500) for
    // key 60 must still be accepted and project as KeyRelease at tick 300!
    let delayed_off = player
        .push_recording_input(
            src_a,
            SampleTime::new(7_500),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(60).unwrap(),
            },
        )
        .unwrap();
    assert!(matches!(
        delayed_off.capture,
        CaptureEventDisposition::Recorded { .. }
    ));

    // Advance further to frame 18,000 (tick 720) and disarm; key 64 must STILL close at fence
    // tick 480 (NOT seal tick 720!).
    while player.clock().rendered_frames().as_u64() < 18_000 {
        let _ = player.render(&mut pcm).unwrap();
    }
    let sealed = player.disarm_recording().unwrap();
    let seg_60 = sealed
        .segments()
        .iter()
        .find(|s| s.pitch == MidiNote::new(60).unwrap())
        .unwrap();
    assert_eq!(seg_60.start, SongTick::new(100));
    assert_eq!(seg_60.end, SongTick::new(300));
    assert_eq!(seg_60.ending, LoopSegmentEnding::KeyRelease);

    let seg_64 = sealed
        .segments()
        .iter()
        .find(|s| s.pitch == MidiNote::new(64).unwrap())
        .unwrap();
    assert_eq!(seg_64.start, SongTick::new(200));
    assert_eq!(
        seg_64.end,
        SongTick::new(480),
        "B7: fenced note in final pass must close at fence tick 480, not seal tick"
    );
    assert_eq!(
        seg_64.ending,
        LoopSegmentEnding::SyntheticClosure {
            key_held: true,
            pedal_held: Some(false),
        }
    );
    player.interrupt().unwrap();
}

#[test]
fn pattern_loop_live_recording_audible_tail_and_reserved_release_capacity() {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, LoopNoteArmContext, LoopSegmentEnding, MappingEvidence, NoteDestination,
        RecordedNoteCount, RecordedPassCount, RecordingBytes, RecordingLimits,
        RecordingQuantization, SourceInterval,
    };

    // Part A (B5): Audible-frontier auto-seal allows inputs in the final queue-delay tail!
    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY; // 24,000 frames/pass
    let base_snap = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();

    let limits = RecordingLimits {
        rows: CaptureRowCount::new(4),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(16),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let arm = LoopNoteArmContext {
        base: base_snap.clone(),
        pattern: pattern_id,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(1).unwrap(),
    };
    player
        .arm_recording(LoopRecordConfig {
            arm: arm.clone(),
            limits,
            lateness_allowance: FrameCount::new(8_192),
            monitor_input: true,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    let src = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();

    // Device consumption trails producer by 4,000 frames; producer renders PAST pass 1 end
    // (25,600 > 24,000), while audible frontier is still at 20,000!
    let mut pcm = vec![0.0_f32; 256 * 2];
    while player.clock().rendered_frames().as_u64() < 20_000 {
        let _ = player.render(&mut pcm).unwrap();
    }
    player
        .record_consumed_frames(FrameCount::new(20_000))
        .unwrap();
    while player.clock().rendered_frames().as_u64() < 25_600 {
        let _ = player.render(&mut pcm).unwrap();
    }
    assert!(
        player.is_recording_armed(),
        "B5: take must NOT prematurely auto-seal while audible frontier is still inside pass 1"
    );

    // Audible-stamped NoteOn at frame 20,000 and exact-final-wrap NoteOff at frame 24,000!
    let on = player
        .push_recording_input(
            src,
            SampleTime::new(20_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert!(matches!(
        on.capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    let off = player
        .push_recording_input(
            src,
            SampleTime::new(24_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(60).unwrap(),
            },
        )
        .unwrap();
    assert!(matches!(
        off.capture,
        CaptureEventDisposition::Recorded { .. }
    ));

    // Once device consumption crosses pass 1 end, auto-seal fires cleanly!
    player
        .record_consumed_frames(FrameCount::new(24_064))
        .unwrap();
    assert!(!player.is_recording_armed());
    let sealed = player.take_sealed_recording().unwrap();
    assert_eq!(sealed.sealed_by(), LoopRecordSealReason::MaxPassesReached);
    assert_eq!(sealed.segments().len(), 1);
    assert_eq!(sealed.segments()[0].end, SongTick::new(960));
    assert_eq!(sealed.segments()[0].ending, LoopSegmentEnding::KeyRelease);

    // Part B (B6): Capacity exhaustion reserves NoteOff slots so already-captured notes close cleanly!
    let tiny_limits = RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(2),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let mut player2 =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    player2
        .arm_recording(LoopRecordConfig {
            arm,
            limits: tiny_limits,
            lateness_allowance: FrameCount::new(8_192),
            monitor_input: false,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    let src2 = player2
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    while player2.clock().rendered_frames().as_u64() < 6_000 {
        let _ = player2.render(&mut pcm).unwrap();
    }
    // Admit 2 NoteOns (filling projection_notes = 2 and reserving 2 release slots).
    for (frame, pitch) in [(1_000, 60), (2_000, 64)] {
        let out = player2
            .push_recording_input(
                src2,
                SampleTime::new(frame),
                CaptureSourceEvent::NoteOn {
                    key: MidiNote::new(pitch).unwrap(),
                    velocity: vel(0.8),
                },
            )
            .unwrap();
        assert!(matches!(
            out.capture,
            CaptureEventDisposition::Recorded { .. }
        ));
    }
    // 3rd NoteOn must hit RefusedCapacityExhausted.
    let overflow = player2
        .push_recording_input(
            src2,
            SampleTime::new(3_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(67).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert_eq!(
        overflow.capture,
        CaptureEventDisposition::RefusedCapacityExhausted
    );
    // B6: Releases for the 2 already-captured notes MUST still succeed as KeyRelease!
    for (frame, pitch) in [(4_000, 60), (5_000, 64)] {
        let off = player2
            .push_recording_input(
                src2,
                SampleTime::new(frame),
                CaptureSourceEvent::NoteOff {
                    key: MidiNote::new(pitch).unwrap(),
                },
            )
            .unwrap();
        assert!(
            matches!(off.capture, CaptureEventDisposition::Recorded { .. }),
            "B6: reserved NoteOff slot must never be dropped on capacity exhaustion"
        );
    }
    let sealed2 = player2.disarm_recording().unwrap();
    assert!(sealed2.capacity_exhausted());
    let proj2 = sealed2.project(tiny_limits).unwrap();
    assert_eq!(proj2.segments.len(), 2);
    assert!(
        proj2
            .segments
            .iter()
            .all(|s| s.ending == LoopSegmentEnding::KeyRelease),
        "B6: earlier captured notes must project as exact KeyRelease, not SyntheticClosure"
    );

    player.interrupt().unwrap();
    player2.interrupt().unwrap();
}
