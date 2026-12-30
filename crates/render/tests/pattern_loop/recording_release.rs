//! Held keys and audible tails while recording.
use super::*;

#[test]
fn pattern_loop_live_recording_audible_tail_and_reserved_release_capacity() {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        LoopNoteArmContext, RecordedNoteCount, RecordedPassCount, RecordingQuantization,
        SourceInterval,
    };

    // Part A (B5): Audible-frontier auto-seal allows inputs in the final queue-delay tail!
    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY; // 24,000 frames/pass
    let base_snap = service.snapshot();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();

    let max_notes = RecordedNoteCount::new(16);
    let arm = LoopNoteArmContext {
        base: base_snap.clone(),
        pattern: pattern_id,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: ClipTick::new(0),
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(1).unwrap(),
    };
    player
        .arm_recording(LoopRecordConfig {
            arm: arm.clone(),
            max_notes,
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

    // Part B (B6): Capacity exhaustion reserves NoteOff slots so already-captured notes close cleanly!
    let tiny_limits = RecordedNoteCount::new(2);
    let mut player2 =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    player2
        .arm_recording(LoopRecordConfig {
            arm,
            max_notes: tiny_limits,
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
    // B6: Releases for the 2 already-captured notes MUST still succeed!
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
    for (segment, frame) in proj2.segments.iter().zip([4_000, 5_000]) {
        let released = player2
            .clock()
            .map_input_timestamp(SampleTime::new(frame))
            .unwrap();
        assert_eq!(
            segment.end.as_u64(),
            released.tick().as_u64(),
            "B6: earlier captured notes must end at their own release"
        );
    }

    player.interrupt().unwrap();
    player2.interrupt().unwrap();
}
