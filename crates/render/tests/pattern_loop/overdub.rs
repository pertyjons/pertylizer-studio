//! Monitoring, take overlays and projection.
use super::*;

#[test]
fn live_monitoring_stop_panic_and_atomic_overlay_commit_prevent_double_playback() {
    let rate = DeviceSampleRate::new(48_000).unwrap();
    let (mut service, pattern_id, instrument_id) = open_subtractive_service(120.0, 960);
    let snap0 = service.read().snapshot().clone();
    let mut player =
        PatternLoopPlayback::prepare_pattern(&snap0, pattern_id, instrument_id, rate).unwrap();

    assert_eq!(
        player.monitor_note_on(MidiNote::new(60).unwrap(), vel(0.0)),
        MonitorDispatchOutcome::Refused(MonitorRefusalReason::SilentVelocity)
    );
    assert_eq!(
        player.monitor_note_on(MidiNote::new(60).unwrap(), vel(0.8)),
        MonitorDispatchOutcome::Queued
    );
    assert_eq!(player.active_monitored_notes(), 1);
    let mut mon_buf = vec![0.0f32; 1024 * 2];
    assert!(
        player
            .render(&mut mon_buf)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert!(peak_abs(&mon_buf) > 0.01);
    assert_eq!(
        player.monitor_note_off(MidiNote::new(60).unwrap()),
        MonitorDispatchOutcome::Queued
    );
    assert_eq!(player.active_monitored_notes(), 0);

    let overlay_id = OverlayTakeId::try_new(1).unwrap();
    let overlay_report = player
        .set_take_overlay(
            overlay_id,
            vec![OverlayNote {
                start: ClipTick::new(200),
                duration: TickSpan::new(400),
                pitch: MidiNote::new(64).unwrap(),
                velocity: vel(0.85),
            }],
        )
        .unwrap();
    assert!(matches!(
        overlay_report.deadlines.as_slice(),
        [RenderDeadlineCheck::ReachableInCurrentPass { .. }]
    ));

    // Render to frame 8000 (inside the sounding overlay note!).
    let mut into_note = vec![0.0f32; (8000 - 1024) * 2];
    assert!(
        player
            .render(&mut into_note)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert_eq!(player.active_sequenced_notes(), 1);

    // Atomically commit the exact same note to the project pattern and replace the overlay!
    let rev = snap0.revision().expected();
    assert_eq!(
        service
            .execute(
                rev,
                AtomicEdit::single(ProjectOperation::AddNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    draft: note_draft(200, 400, 64, 0.85),
                }),
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let snap1 = service.read().snapshot().clone();
    let commit_report = player
        .commit_overlay_revision(&snap0, &snap1, overlay_id)
        .unwrap();
    assert_eq!(commit_report.outcome, PatternUpdateOutcome::AppliedMidPass);
    // Adopted sounding overlay note is reported honestly as AdoptedFromOverlay, NOT MissedCurrentPass!
    assert_eq!(
        commit_report.deadlines,
        vec![RenderDeadlineCheck::AdoptedFromOverlay {
            pass: LoopPassIndex::ZERO,
            onset_frame: FrameCount::new(5000),
        }]
    );
    assert_eq!(player.active_sequenced_notes(), 1);

    // Render past frame 15,000: note releases ONCE cleanly.
    let mut past_end = vec![0.0f32; 8000 * 2];
    assert!(
        player
            .render(&mut past_end)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert_eq!(player.active_sequenced_notes(), 0);

    // Stop releases sequenced notes while keeping monitoring alive; Panic releases BOTH.
    player.seek(ClipTick::new(200)).unwrap();
    let mut start_again = vec![0.0f32; 512 * 2];
    assert!(
        player
            .render(&mut start_again)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    assert_eq!(player.active_sequenced_notes(), 1);
    assert_eq!(
        player.monitor_note_on(MidiNote::new(67).unwrap(), vel(0.8)),
        MonitorDispatchOutcome::Queued
    );
    player.stop_playback().unwrap();
    assert_eq!(player.active_sequenced_notes(), 0);
    assert_eq!(player.active_monitored_notes(), 1);

    player.panic().unwrap();
    assert_eq!(player.active_sequenced_notes(), 0);
    assert_eq!(player.active_monitored_notes(), 0);
    let mut drain = vec![0.0f32; 256 * 2];
    assert!(
        player
            .render(&mut drain)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    player.interrupt().unwrap();
}

#[test]
fn overdub_pass_selection_replaces_the_layer_and_preserves_the_raw_take() {
    use perty_project::authoring::{operations::NoteCommitMode, recording::*};
    let (service, pattern, instrument) = open_subtractive_service(120., 960);
    let base = service.read().snapshot().clone();
    let mut player = PatternLoopPlayback::prepare_pattern(
        &base,
        pattern,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
    )
    .unwrap();
    let limits = RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16384),
        receipt_bytes: RecordingBytes::new(32768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    };
    let arm = LoopNoteArmContext {
        base,
        pattern,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Grid(TickSpan::new(120)),
        max_passes: RecordedPassCount::try_new(2).unwrap(),
    };
    let first = RecordedPassId::try_new(11).unwrap();
    let last = RecordedPassId::try_new(25).unwrap();
    let segment = |pass, ordinal, pitch| ProjectedLoopSegment {
        pass,
        occurrence: RecordedOccurrence::new(
            RecordedSourceGeneration::try_new(4).unwrap(),
            RecordedOccurrenceOrdinal::try_new(ordinal).unwrap(),
        ),
        start: SongTick::new(60),
        end: SongTick::new(540),
        pitch: MidiNote::new(pitch).unwrap(),
        velocity: vel(0.9),
        onset_error: NativeFrameError::new(-1),
        release_error: NativeFrameError::new(2),
        attack: true,
        continues: false,
        ending: LoopSegmentEnding::KeyRelease,
    };
    let take = OwnedLoopNoteProjection {
        passes: vec![first, last],
        segments: vec![segment(first, 1, 60), segment(last, 2, 64)],
        controllers: false,
    };
    let original = take.clone();
    let overlay = OverlayTakeId::try_new(1).unwrap();
    let draft = |passes| {
        arm.draft(
            LoopPassSelection::try_new(passes).unwrap(),
            CarryOutPolicy::Refuse,
        )
    };
    let (preview, report) = player
        .preview_overdub(overlay, &draft(vec![first, last]), &take, limits)
        .unwrap();
    assert_eq!(report.deadlines.len(), 2);
    assert_eq!(preview.inserted_notes[0].draft.start, ClipTick::new(0));
    assert_eq!(preview.inserted_notes[0].draft.duration, TickSpan::new(480));
    let mut audio = [0.; 512];
    let _progress = player.render(&mut audio).unwrap();
    assert_eq!(player.active_sequenced_notes(), 2);
    let (preview, _report) = player
        .preview_overdub(overlay, &draft(vec![first]), &take, limits)
        .unwrap();
    assert_eq!(preview.inserted_notes.len(), 1);
    assert_eq!(player.active_sequenced_notes(), 1);
    let mut replace = draft(vec![first]);
    replace.mode = NoteCommitMode::Replace;
    assert!(
        player
            .preview_overdub(overlay, &replace, &take, limits)
            .is_err()
    );
    assert_eq!(player.active_sequenced_notes(), 1);
    player.clear_take_overlay(overlay).unwrap();
    assert_eq!(player.active_sequenced_notes(), 0);
    assert_eq!(take, original);
    assert_eq!(player.snapshot_revision(), arm.base.revision());
}

#[test]
fn completed_take_reaches_the_next_attack_only_before_the_render_frontier() {
    // At 48 kHz and 120 BPM the audible release is at tick 956 in pass zero.
    // The next onset is tick 4 in pass one, exactly 200 frames later.
    let (service, pattern, instrument) = open_subtractive_service(120., 960);
    let snapshot = service.read().snapshot().clone();
    for depth in [128usize, 200, 256] {
        let mut player = PatternLoopPlayback::prepare_pattern(
            &snapshot,
            pattern,
            instrument,
            DeviceSampleRate::DVD_QUALITY,
        )
        .unwrap();
        let mut before = vec![0.; (23900 + depth) * 2];
        let progress = player.render(&mut before).unwrap();
        assert!(progress.event_diagnostics.is_empty());
        player
            .clock_mut()
            .record_consumed_frames(FrameCount::new(23900))
            .unwrap();
        let clock = player.clock();
        let release = clock
            .map_input_timestamp(SampleTime::new(clock.consumed_frames().as_u64()))
            .unwrap();
        assert_eq!(release.capture_pass(), LoopPassIndex::ZERO);
        assert_eq!(release.tick(), ClipTick::new(956));
        assert_eq!(
            clock.producer_position().unwrap().pass(),
            LoopPassIndex::new(1)
        );
        let take = OverlayTakeId::try_new(12).unwrap();
        let note = OverlayNote {
            start: ClipTick::new(4),
            duration: TickSpan::new(952),
            pitch: MidiNote::C4,
            velocity: vel(0.9),
        };
        let report = player.set_take_overlay(take, vec![note]).unwrap();
        let mut after = [0.; 2048];
        let progress = player.render(&mut after).unwrap();
        assert!(progress.event_diagnostics.is_empty());
        if depth <= 200 {
            assert!(
                matches!(report.deadlines.as_slice(),[RenderDeadlineCheck::ReachableInCurrentPass{pass,..}] if *pass==LoopPassIndex::new(1))
            );
            assert!(peak_abs(&after) > 0.01);
        } else {
            assert!(
                matches!(report.deadlines.as_slice(),[RenderDeadlineCheck::MissedCurrentPass{next_pass,..}] if *next_pass==LoopPassIndex::new(2))
            );
            assert_eq!(peak_abs(&after), 0.);
            let mut retained = vec![0.; 48000];
            let progress = player.render(&mut retained).unwrap();
            assert!(progress.event_diagnostics.is_empty());
            assert!(peak_abs(&retained) > 0.01);
        }
    }
}

#[test]
fn loop_take_projection_rejects_each_exhausted_budget_and_keeps_the_take() {
    use perty_engine::recording::notes::{CaptureDisposition, Midi1Input};
    use perty_project::authoring::{operations::NoteCommitMode, recording::*};
    let (service, pattern, instrument) = open_subtractive_service(120., 960);
    let arm = LoopNoteArmContext {
        base: service.read().snapshot().clone(),
        pattern,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(1).unwrap(),
    };
    let (mut source, mut producer) =
        exact::exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
    source.prepare(&arm).unwrap();
    let (stream, _, _) = perty_render::owned_patch::jobs::loop_take::prepare_capture_stream(
        &arm,
        instrument,
        DeviceSampleRate::DVD_QUALITY,
        perty_engine::quantities::PreparedBytes::limit(32 << 20).unwrap(),
    )
    .unwrap();
    let minimum = (17 << 20) + stream.retained_backing_bound().unwrap().get();
    assert!(source.reserved_bytes() >= RecordingBytes::new(minimum));
    source.activate().unwrap();
    for (at, status) in [(0, 0x90), (200, 0x80)] {
        let input = Midi1Input::from_bytes([status, 64, 100]).unwrap();
        assert_eq!(
            producer
                .publish(SampleTime::new(at), input)
                .unwrap()
                .capture,
            CaptureDisposition::Recorded
        );
    }
    producer.render(&mut [0.; 512]).unwrap();
    producer.fence(SampleTime::new(256)).unwrap();
    assert_eq!(producer.finish().unwrap(), CaptureState::Complete);
    assert_eq!(source.poll().unwrap().state(), CaptureState::Complete);
    let bytes =
        u64::try_from(size_of::<RecordedPassId>() + size_of::<ProjectedLoopSegment>()).unwrap();
    let exact = RecordingLimits {
        rows: CaptureRowCount::new(1),
        total_bytes: RecordingBytes::new(128 << 20),
        projection_notes: RecordedNoteCount::new(1),
        projection_bytes: RecordingBytes::new(bytes),
        receipt_bytes: RecordingBytes::new(1 << 20),
        pinned_bytes: RecordingBytes::new(8 << 20),
        preparation_bytes: RecordingBytes::new(32 << 20),
    };
    for insufficient in [
        RecordingLimits {
            projection_notes: RecordedNoteCount::new(0),
            ..exact
        },
        RecordingLimits {
            projection_bytes: RecordingBytes::new(bytes - 1),
            ..exact
        },
    ] {
        assert!(matches!(
            source.project(insufficient),
            Err(BackendError::State("Loop projection exceeds budget"))
        ));
    }
    let take = source.project(exact).unwrap();
    assert_eq!(take.passes.len(), 1);
    assert_eq!(take.segments.len(), 1);
    assert_eq!(take.segments[0].end, SongTick::new(8));
}
