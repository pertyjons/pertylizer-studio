//! Live recording across passes and sources.
use super::*;

// ============================================================================
// Slice 2: Concurrent live input capture, source fences, and loop recording
// ============================================================================

#[test]
fn pattern_loop_live_recording_concurrent_sources_fences_wraps_and_commits_cleanly() {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, CarryOutPolicy, LoopNoteArmContext, LoopPassSelection, LoopSegmentEnding,
        MappingEvidence, NoteDestination, RecordedNoteCount, RecordedPassCount, RecordedPassId,
        RecordingBytes, RecordingLimits, RecordingQuantization, SourceInterval,
        preview_loop_commit,
    };

    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY; // 48 kHz -> 960 ticks (1 quarter @ 120 BPM) = 24,000 frames/pass (25 frames/tick)
    let base_snap = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();
    let pass_frames = player.clock().loop_frames().as_u64();
    assert_eq!(pass_frames, 24_000);

    let limits = RecordingLimits {
        rows: CaptureRowCount::new(4),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(256),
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
        max_passes: RecordedPassCount::try_new(4).unwrap(),
    };
    player
        .arm_recording(LoopRecordConfig {
            arm: arm.clone(),
            limits,
            lateness_allowance: FrameCount::new(4096),
            monitor_input: true,
            count_in_frames: FrameCount::ZERO,
        })
        .unwrap();
    assert!(player.is_recording_armed());

    // Unknown initial held-key/pedal state must be refused explicitly.
    assert!(
        player
            .bind_recording_source(CaptureSourceInitialState::Unknown)
            .is_err()
    );

    // Bind two concurrent input sources (e.g. physical MIDI + QWERTY keyboard).
    let src_midi = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    let src_qwerty = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();
    assert_ne!(src_midi, src_qwerty);

    // Advance into pass 1 (frame 6,000 = tick 240).
    let mut pcm = vec![0.0_f32; 256 * 2];
    while player.clock().rendered_frames().as_u64() < 6_000 {
        let _ = player.render(&mut pcm).unwrap();
    }

    // Concurrent out-of-order arrivals within lateness_allowance:
    // Source A arrives first with frame 5,750 (tick 230), Source B arrives second with earlier frame 5,500 (tick 220).
    let out_a = player
        .push_recording_input(
            src_midi,
            SampleTime::new(5_750),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert!(matches!(
        out_a.capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    assert_eq!(out_a.monitor, Some(MonitorDispatchOutcome::Queued));

    let out_b = player
        .push_recording_input(
            src_qwerty,
            SampleTime::new(5_500),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(64).unwrap(),
                velocity: vel(0.75),
            },
        )
        .unwrap();
    assert!(matches!(
        out_b.capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    assert_eq!(out_b.monitor, Some(MonitorDispatchOutcome::Queued));

    // Press sustain pedal on src_midi, then release key 60 at frame 12,000 (tick 480):
    // physical key duration must end at tick 480 regardless of sustain pedal!
    while player.clock().rendered_frames().as_u64() < 12_000 {
        let _ = player.render(&mut pcm).unwrap();
    }
    let _ = player
        .push_recording_input(
            src_midi,
            SampleTime::new(10_000),
            CaptureSourceEvent::SustainPedal { pressed: true },
        )
        .unwrap();
    let _ = player
        .push_recording_input(
            src_midi,
            SampleTime::new(12_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(60).unwrap(),
            },
        )
        .unwrap();

    // Unsupported MIDI CC message is refused explicitly while retaining the take intact.
    let unsup = player
        .push_recording_input(
            src_midi,
            SampleTime::new(12_010),
            CaptureSourceEvent::UnsupportedMidi {
                status: 0xB0,
                data1: 1,
                data2: 64,
            },
        )
        .unwrap();
    assert!(matches!(
        unsup.capture,
        CaptureEventDisposition::RefusedUnsupportedData { .. }
    ));

    // Hold key 64 on src_qwerty ACROSS the pass 1 -> pass 2 wrap (frame 24,000), and
    // release it at the EXACT pass 2 -> pass 3 wrap (frame 48,000)!
    while player.clock().rendered_frames().as_u64() < 48_000 {
        let _ = player.render(&mut pcm).unwrap();
    }
    let rel_at_wrap = player
        .push_recording_input(
            src_qwerty,
            SampleTime::new(48_000),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(64).unwrap(),
            },
        )
        .unwrap();
    assert!(matches!(
        rel_at_wrap.capture,
        CaptureEventDisposition::Recorded { .. }
    ));

    // Fence src_qwerty at frame 48,064: any later event on src_qwerty must be refused!
    assert!(
        !player
            .fence_recording_source(src_qwerty, SampleTime::new(48_064))
            .unwrap()
    );
    let fenced_attempt = player
        .push_recording_input(
            src_qwerty,
            SampleTime::new(48_100),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(67).unwrap(),
                velocity: vel(0.9),
            },
        )
        .unwrap();
    assert_eq!(
        fenced_attempt.capture,
        CaptureEventDisposition::RefusedSourceFenced
    );
    assert!(fenced_attempt.monitor.is_none());

    // Start a note on src_midi at EXACT pass 3 wrap boundary (frame 48,000) and leave it held
    // until disarm -> must belong to pass 3 (attack=true, start=0) and close synthetically!
    let at_wrap = player
        .push_recording_input(
            src_midi,
            SampleTime::new(48_000),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(67).unwrap(),
                velocity: vel(0.9),
            },
        )
        .unwrap();
    assert!(matches!(
        at_wrap.capture,
        CaptureEventDisposition::Recorded {
            pass,
            occurrence: Some(_),
        } if pass == RecordedPassId::try_new(3).unwrap()
    ));

    // Advance slightly into pass 3 and check live preview shows held note + completed segments.
    while player.clock().rendered_frames().as_u64() < 54_000 {
        let _ = player.render(&mut pcm).unwrap();
    }
    let preview = player
        .live_recording_preview()
        .unwrap()
        .expect("live preview while armed");
    assert_eq!(preview.passes.len(), 3);
    assert_eq!(preview.held_notes.len(), 1);
    assert_eq!(preview.held_notes[0].pitch, MidiNote::new(67).unwrap());
    assert_eq!(preview.unsupported_events_refused, 1);

    // Disarm: must seal cleanly with playback STILL running continuously!
    let sealed = player.disarm_recording().unwrap();
    assert!(!player.is_recording_armed());
    assert!(player.is_playing(), "disarm must leave playback running");
    assert_eq!(sealed.sealed_by(), LoopRecordSealReason::Disarmed);
    assert_eq!(sealed.passes().len(), 3);

    // Project into canonical OwnedLoopNoteProjection and verify every segment invariant:
    let projection = sealed.project(limits).unwrap();
    let pass1 = RecordedPassId::try_new(1).unwrap();
    let pass2 = RecordedPassId::try_new(2).unwrap();
    let pass3 = RecordedPassId::try_new(3).unwrap();

    // Key 60 (src_midi): pass 1, ticks [230, 480), KeyRelease (sustain pedal did not extend it).
    let seg_60 = projection
        .segments
        .iter()
        .find(|s| s.pitch == MidiNote::new(60).unwrap())
        .expect("key 60 segment");
    assert_eq!(seg_60.pass, pass1);
    assert_eq!(seg_60.start, SongTick::new(230));
    assert_eq!(seg_60.end, SongTick::new(480));
    assert_eq!(seg_60.ending, LoopSegmentEnding::KeyRelease);

    // Key 64 (src_qwerty): carried from pass 1 [220, 960) LoopContinuation into pass 2 [0, 960)
    // KeyRelease (released at exact pass 2->3 wrap, so NO carry-in in pass 3!).
    let segs_64: Vec<_> = projection
        .segments
        .iter()
        .filter(|s| s.pitch == MidiNote::new(64).unwrap())
        .collect();
    assert_eq!(segs_64.len(), 2);
    assert_eq!(segs_64[0].pass, pass1);
    assert!(segs_64[0].attack && segs_64[0].continues);
    assert_eq!(segs_64[0].ending, LoopSegmentEnding::LoopContinuation);
    assert_eq!(segs_64[1].pass, pass2);
    assert!(!segs_64[1].attack && !segs_64[1].continues);
    assert_eq!(segs_64[1].start, SongTick::new(0));
    assert_eq!(segs_64[1].end, SongTick::new(960));
    assert_eq!(segs_64[1].ending, LoopSegmentEnding::KeyRelease);
    assert_eq!(segs_64[0].occurrence, segs_64[1].occurrence);

    // Key 67 (src_midi): attack at exact pass 3 wrap, held at disarm -> SyntheticClosure with pedal_held = Some(true).
    let seg_67 = projection
        .segments
        .iter()
        .find(|s| s.pitch == MidiNote::new(67).unwrap())
        .expect("key 67 segment");
    assert_eq!(seg_67.pass, pass3);
    assert!(seg_67.attack && !seg_67.continues);
    assert_eq!(seg_67.start, SongTick::new(0));
    assert_eq!(
        seg_67.ending,
        LoopSegmentEnding::SyntheticClosure {
            key_held: true,
            pedal_held: Some(true),
        }
    );

    // Feed directly into preview_loop_commit AND PatternLoopPlayback::preview_overdub!
    let draft = arm.draft(
        LoopPassSelection::try_new(vec![pass1, pass2, pass3]).unwrap(),
        CarryOutPolicy::Refuse,
    );
    // The take has a pedal and refused data, which notes cannot express.
    assert!(projection.controllers);
    assert!(preview_loop_commit(&draft, &projection, limits).is_err());
    let projection = perty_project::authoring::recording::OwnedLoopNoteProjection {
        controllers: false,
        ..projection
    };
    let commit_preview = preview_loop_commit(&draft, &projection, limits).unwrap();
    assert_eq!(commit_preview.inserted_notes.len(), 3);

    let overlay_id = OverlayTakeId::try_new(42).unwrap();
    let (overdub_preview, _) = player
        .preview_overdub(overlay_id, &draft, &projection, limits)
        .unwrap();
    assert_eq!(overdub_preview.inserted_notes.len(), 3);

    player.interrupt().unwrap();
}

#[test]
fn pattern_loop_live_recording_count_in_monitor_isolation_and_stop_panic_retention() {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, LoopNoteArmContext, LoopSegmentEnding, MappingEvidence, NoteDestination,
        RecordedNoteCount, RecordedPassCount, RecordingBytes, RecordingLimits,
        RecordingQuantization, SourceInterval,
    };

    let (service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rate = DeviceSampleRate::DVD_QUALITY;
    let base_snap = service.read().snapshot().clone();

    // Restrict instrument key range to C4..C5 so an out-of-range key triggers monitor refusal
    // while proving raw capture still succeeds (capture-before-monitoring isolation).
    let restricted_snap = {
        let mut candidate = base_snap.document().clone().into_candidate();
        candidate.instruments[0].performance.key_range = perty_project::sampling::KeyRange::new(
            MidiNote::new(60).unwrap(),
            MidiNote::new(72).unwrap(),
        )
        .unwrap();
        let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(candidate, base_snap.assets().clone())
            .unwrap();
        owner.snapshot()
    };

    let mut player =
        PatternLoopPlayback::prepare_pattern(&restricted_snap, pattern_id, instrument_id, rate)
            .unwrap();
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
        base: restricted_snap.clone(),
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

    // Arm with a 1024-frame count-in.
    player
        .arm_recording(LoopRecordConfig {
            arm,
            limits,
            lateness_allowance: FrameCount::new(4096),
            monitor_input: true,
            count_in_frames: FrameCount::new(1024),
        })
        .unwrap();
    let src = player
        .bind_recording_source(CaptureSourceInitialState::all_released())
        .unwrap();

    // Input during count-in is ignored for capture but still monitored!
    let mut pcm = vec![0.0_f32; 512 * 2];
    let _ = player.render(&mut pcm).unwrap();
    let count_in_ev = player
        .push_recording_input(
            src,
            SampleTime::new(256),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
            },
        )
        .unwrap();
    assert_eq!(count_in_ev.capture, CaptureEventDisposition::CountInIgnored);
    assert_eq!(count_in_ev.monitor, Some(MonitorDispatchOutcome::Queued));
    let _ = player
        .push_recording_input(
            src,
            SampleTime::new(512),
            CaptureSourceEvent::NoteOff {
                key: MidiNote::new(60).unwrap(),
            },
        )
        .unwrap();

    // Advance past count-in into pass 1.
    let _ = player.render(&mut pcm).unwrap();
    let _ = player.render(&mut pcm).unwrap();

    // Out-of-range key (MIDI 48 < 60): monitoring refuses, raw capture STILL succeeds!
    let isolated = player
        .push_recording_input(
            src,
            SampleTime::new(1_200),
            CaptureSourceEvent::NoteOn {
                key: MidiNote::new(48).unwrap(),
                velocity: vel(0.85),
            },
        )
        .unwrap();
    assert!(matches!(
        isolated.capture,
        CaptureEventDisposition::Recorded { .. }
    ));
    assert!(matches!(
        isolated.monitor,
        Some(MonitorDispatchOutcome::Refused(
            MonitorRefusalReason::KeyOutsideInstrumentRange(_)
        ))
    ));

    // Trigger Panic while key 48 is still held -> releases all voices and seals/retains the take!
    let _ = player.render(&mut pcm).unwrap();
    player.panic().unwrap();
    assert!(!player.is_recording_armed());
    assert_eq!(player.active_sequenced_notes(), 0);
    assert_eq!(player.active_monitored_notes(), 0);

    let sealed = player
        .take_sealed_recording()
        .expect("panic must retain sealed take");
    assert_eq!(sealed.sealed_by(), LoopRecordSealReason::Panic);
    assert_eq!(sealed.segments().len(), 1);
    assert_eq!(sealed.segments()[0].pitch, MidiNote::new(48).unwrap());
    assert_eq!(
        sealed.segments()[0].ending,
        LoopSegmentEnding::SyntheticClosure {
            key_held: true,
            pedal_held: Some(false),
        }
    );
    player.interrupt().unwrap();
}
