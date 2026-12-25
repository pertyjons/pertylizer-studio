//! Swapping the running program.
use super::*;

// ============================================================================
// Slice 1: Seamless structural live hot-reload on PatternLoopPlayback
// ============================================================================

#[test]
fn pattern_loop_structural_hot_reload_crossfades_preserves_clock_overlay_telemetry_and_last_valid_plan()
 {
    use perty_engine::observe::Decimation;
    use perty_engine::quantities::TapCount;
    use perty_project::authoring::operations::{InstrumentEdit, InstrumentProperty};
    use std::collections::BTreeMap;

    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(0, 840, 60, 0.85),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );

    let rate = DeviceSampleRate::DVD_QUALITY;
    let base_snap = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&base_snap, pattern_id, instrument_id, rate).unwrap();

    // Add a take overlay and arm cross-thread telemetry on the instrument's channel output.
    let overlay_id = OverlayTakeId::try_new(7).unwrap();
    let _ = player
        .set_take_overlay(
            overlay_id,
            vec![OverlayNote {
                start: ClipTick::new(480),
                duration: TickSpan::new(240),
                pitch: MidiNote::new(67).unwrap(),
                velocity: vel(0.75),
            }],
        )
        .unwrap();

    let channel_id = base_snap.document().data().instruments[0].channel.id;
    let channel_target = ObservationTarget::InstrumentChannel {
        channel: channel_id,
    };
    let mut consumer = player
        .enable_telemetry(TapCount::limit(4).unwrap())
        .unwrap();
    let old_plan = player.plan().clone();
    let old_slot = player
        .observation()
        .resolve(&channel_target)
        .expect("instrument channel tap");
    let handle = consumer
        .subscribe(&old_plan, old_slot, Decimation::Raw)
        .unwrap();

    // Render 512 frames and set a calibrated clock offset so we verify full clock continuity.
    let mut warmup = vec![0.0_f32; 512 * 2];
    let p0 = player.render(&mut warmup).unwrap();
    assert!(p0.replacement.is_none());
    assert!(peak_abs(&warmup) > 0.01);
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(256))
        .unwrap();
    player
        .clock_mut()
        .set_calibrated_offset(FrameDelta::new(-16))
        .unwrap();

    // Verify last-valid-plan guarantee: a broken snapshot (disconnecting all patch cables)
    // opens as a valid document but fails compilation cleanly without disturbing the running player.
    let broken_snap = {
        let mut candidate = base_snap.document().clone().into_candidate();
        candidate.instruments[0].patch.graph.edges.clear();
        let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
            .open(candidate, base_snap.assets().clone())
            .unwrap();
        owner.snapshot()
    };
    assert!(
        player
            .replace_running(&broken_snap, &BTreeMap::new())
            .is_err(),
        "uncompilable patch must refuse structural hot-reload"
    );
    assert!(!player.is_replacing());
    assert_eq!(player.plan().id(), old_plan.id());

    // Perform a structural edit: transpose instrument up +12 semitones (RequiresRecompile).
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::Instrument(InstrumentEdit::SetProperty {
                    instrument: instrument_id,
                    property: InstrumentProperty::Transpose(
                        Transpose::try_from(Semitones::new(12.0).unwrap()).unwrap(),
                    ),
                })),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let next_snap = service.read().snapshot().clone();
    assert!(matches!(
        classify_pattern_update(&base_snap, &next_snap, pattern_id, instrument_id),
        PatternUpdateClassification::RequiresRecompile { .. }
    ));

    // Pre-compile off-audio and queue replacement.
    let compiled = PreparedPatternLoopProgram::compile(
        &next_snap,
        pattern_id,
        instrument_id,
        rate,
        SongTick::new(0),
        None,
        CutoffControls::Available,
    )
    .unwrap();
    let new_plan_id = compiled.plan().id();
    assert!(matches!(
        player
            .replace_running_compiled(compiled, &BTreeMap::new())
            .unwrap(),
        PatternReplaceCompiledAttempt::Queued
    ));
    assert!(player.is_replacing());

    // A second replacement while one is in flight returns Busy without dropping the candidate.
    let compiled2 = PreparedPatternLoopProgram::compile(
        &next_snap,
        pattern_id,
        instrument_id,
        rate,
        SongTick::new(0),
        None,
        CutoffControls::Available,
    )
    .unwrap();
    assert!(matches!(
        player
            .replace_running_compiled(compiled2, &BTreeMap::new())
            .unwrap(),
        PatternReplaceCompiledAttempt::Busy(_)
    ));
    assert_eq!(
        player
            .replace_running(&next_snap, &BTreeMap::new())
            .unwrap(),
        ReplaceAttempt::Busy
    );

    // Render the 64-sample crossfade split across odd chunk sizes: 17 + 29 + 37 = 83 frames.
    let mut fade_audio = Vec::new();
    let mut installed_count = 0usize;
    for frames in [17usize, 29, 37] {
        let mut block = vec![0.0_f32; frames * 2];
        let progress = player.render(&mut block).unwrap();
        assert!(block.iter().all(|s| s.is_finite()));
        if progress.replacement == Some(ReplacementStatus::Installed) {
            installed_count += 1;
        }
        fade_audio.extend_from_slice(&block);
    }
    assert_eq!(
        installed_count, 1,
        "replacement must install once after 64 fade frames"
    );
    assert!(!player.is_replacing());
    assert_eq!(player.plan().id(), new_plan_id);
    assert_eq!(player.snapshot_revision(), next_snap.revision());
    assert!(
        peak_abs(&fade_audio) > 0.01,
        "crossfade must maintain continuous audible signal with zero dropout"
    );

    // LoopClock timeline & calibrated offset must remain unbroken.
    assert_eq!(player.clock().rendered_frames(), FrameCount::new(512 + 83));
    assert_eq!(player.clock().calibrated_offset(), FrameDelta::new(-16));
    assert!(player.clock().audible_position().unwrap().is_some());

    // Render additional audio and confirm telemetry consumer survived the plan handoff cleanly.
    let mut post = vec![0.0_f32; 512 * 2];
    let p_post = player.render(&mut post).unwrap();
    assert!(p_post.replacement.is_none());
    assert!(peak_abs(&post) > 0.01);

    let mut tap_buf = vec![0.0_f32; 1024 * 2];
    let read = consumer
        .read(handle, &mut tap_buf)
        .expect("telemetry active");
    assert_eq!(read.plan, new_plan_id);
    assert!(
        !read.ended,
        "channel tap subscription must survive plan swap"
    );
    assert!(read.frames.as_u64() > 0);
    assert!(peak_abs(&tap_buf[..read.frames.as_u64() as usize * 2]) > 0.001);

    // Confirm overlay survived across structural hot-reload (clearing it succeeds cleanly).
    player.clear_take_overlay(overlay_id).unwrap();
    player.interrupt().unwrap();
}

#[test]
fn pattern_loop_structural_hot_reload_retargets_pattern_length_and_interrupts_mid_fade() {
    use std::collections::BTreeMap;

    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(0, 480, 60, 0.8),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );

    let rate = DeviceSampleRate::DVD_QUALITY;
    let snap1 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap1, pattern_id, instrument_id, rate).unwrap();
    let mut buf = vec![0.0_f32; 512 * 2];
    let _ = player.render(&mut buf).unwrap();
    player
        .clock_mut()
        .record_consumed_frames(FrameCount::new(256))
        .unwrap();

    // Double the pattern length (960 -> 1920 ticks).
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::Musical(
                    MusicalEdit::SetPatternProperties {
                        pattern: PatternTarget::Existing(pattern_id),
                        properties: PatternProperties {
                            name: "Extended".to_owned(),
                            description: String::new(),
                            length: ClipLength::try_from(1920).unwrap(),
                            note_graph: None,
                        },
                    },
                )),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap2 = service.read().snapshot().clone();
    assert_eq!(
        player.replace_running(&snap2, &BTreeMap::new()).unwrap(),
        ReplaceAttempt::Queued
    );
    let mut swap_buf = vec![0.0_f32; 128 * 2];
    let p = player.render(&mut swap_buf).unwrap();
    assert_eq!(p.replacement, Some(ReplacementStatus::Installed));
    assert_eq!(player.clock().window().end(), ClipTick::new(1920));
    assert_eq!(player.clock().rendered_frames(), FrameCount::new(512 + 128));
    assert!(player.clock().audible_position().unwrap().is_some());

    // Queue another replacement and interrupt mid-fade (after 20 of 64 fade frames).
    assert_eq!(
        player.replace_running(&snap2, &BTreeMap::new()).unwrap(),
        ReplaceAttempt::Queued
    );
    let mut partial = vec![0.0_f32; 20 * 2];
    let p_mid = player.render(&mut partial).unwrap();
    assert!(p_mid.replacement.is_none());
    assert!(player.is_replacing());
    player.interrupt().unwrap();
}

#[test]
fn pattern_loop_transport_guards_and_release_during_queued_and_fading_replacement() {
    use perty_project::authoring::operations::NoteCommitMode;
    use perty_project::authoring::recording::{
        CaptureRowCount, LoopNoteArmContext, MappingEvidence, NoteDestination, RecordedNoteCount,
        RecordedPassCount, RecordingBytes, RecordingLimits, RecordingQuantization, SourceInterval,
    };
    use std::collections::BTreeMap;

    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(0, 840, 60, 0.85),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );

    let rate = DeviceSampleRate::DVD_QUALITY;
    let snap1 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap1, pattern_id, instrument_id, rate).unwrap();
    let mut buf = vec![0.0_f32; 512 * 2];
    let _ = player.render(&mut buf).unwrap();

    // Queue a pattern-length-changing replacement (960 -> 1920 ticks).
    let rev = service.read().snapshot().revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::Musical(
                    MusicalEdit::SetPatternProperties {
                        pattern: PatternTarget::Existing(pattern_id),
                        properties: PatternProperties {
                            name: "Longer".to_owned(),
                            description: String::new(),
                            length: ClipLength::try_from(1920).unwrap(),
                            note_graph: None,
                        },
                    },
                )),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap2 = service.read().snapshot().clone();
    assert_eq!(
        player.replace_running(&snap2, &BTreeMap::new()).unwrap(),
        ReplaceAttempt::Queued
    );

    // B2 & B4: seek and arm_recording are refused while replacement is queued.
    assert!(player.seek(ClipTick::new(120)).is_err());
    let dummy_arm = LoopNoteArmContext {
        base: snap1.clone(),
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
    let dummy_limits = RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(16),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(65_536),
        pinned_bytes: RecordingBytes::new(1 << 24),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    assert!(
        player
            .arm_recording(LoopRecordConfig {
                arm: dummy_arm,
                limits: dummy_limits,
                lateness_allowance: FrameCount::new(4096),
                monitor_input: true,
                count_in_frames: FrameCount::ZERO,
            })
            .is_err()
    );

    // B2: Intervening consumption, calibrated offset, and stop_playback BEFORE render must
    // survive lazy retargeting at fade start (never overwritten by stale queue-time clock).
    player.record_consumed_frames(FrameCount::new(256)).unwrap();
    player
        .clock_mut()
        .set_calibrated_offset(FrameDelta::new(-12))
        .unwrap();
    player.stop_playback().unwrap();
    assert!(!player.is_playing());

    let mut swap_buf = vec![0.0_f32; 128 * 2];
    let p = player.render(&mut swap_buf).unwrap();
    assert_eq!(p.replacement, Some(ReplacementStatus::Installed));
    assert!(!player.is_playing());
    assert_eq!(player.clock().consumed_frames(), FrameCount::new(256));
    assert_eq!(player.clock().calibrated_offset(), FrameDelta::new(-12));
    assert_eq!(player.clock().window().end(), ClipTick::new(1920));

    // B2: Resume, start a second replacement, trigger panic MID-FADE with active sequenced &
    // monitored voices on pending.stream -> zero stuck notes after fade finishes!
    player.resume_playback().unwrap();
    assert_eq!(
        player.replace_running(&snap2, &BTreeMap::new()).unwrap(),
        ReplaceAttempt::Queued
    );
    let mut partial = vec![0.0_f32; 20 * 2];
    let p_mid = player.render(&mut partial).unwrap();
    assert!(p_mid.replacement.is_none());
    assert_eq!(
        player.monitor_note_on(MidiNote::new(64).unwrap(), vel(0.8)),
        MonitorDispatchOutcome::Queued
    );
    player.panic().unwrap();
    assert!(!player.is_playing());

    let mut finish_buf = vec![0.0_f32; 64 * 2];
    let p_done = player.render(&mut finish_buf).unwrap();
    assert_eq!(p_done.replacement, Some(ReplacementStatus::Installed));
    assert_eq!(player.active_sequenced_notes(), 0);
    assert_eq!(player.active_monitored_notes(), 0);
    player.interrupt().unwrap();
}
