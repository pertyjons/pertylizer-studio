//! Exercise the real Studio mount and project clock without a hardware device.
#[path = "../../../../render/tests/support/exact_loop.rs"]
mod exact;
use super::*;
use exact::exact_loop_source;
use perty_core::DeviceSampleRate;
use perty_engine::{
    quantities::SampleRate,
    recording::notes::{CaptureDisposition, Midi1Input},
    tempo::{Bpm, MusicalTick, TempoMap},
    time::SampleTime,
};
use perty_project::{
    authoring::recording::*, automation::SongTick, notes::ClipTick, transport::TempoBpm,
};
use perty_render::owned_patch::jobs::{OverlayTakeId, PatternLoopPlayback};

fn budget() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(1),
        total_bytes: RecordingBytes::new(128 << 20),
        projection_notes: RecordedNoteCount::new(512),
        projection_bytes: RecordingBytes::new(1 << 20),
        receipt_bytes: RecordingBytes::new(1 << 20),
        pinned_bytes: RecordingBytes::new(8 << 20),
        preparation_bytes: RecordingBytes::new(32 << 20),
    }
}
fn context(base: ProjectSnapshot) -> Result<LoopNoteArmContext, Error> {
    let pattern = &base.document().data().patterns[0];
    Ok(LoopNoteArmContext {
        pattern: pattern.id,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(pattern.length.as_u64()))?,
        base,
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(10)?,
    })
}

#[test]
fn tracker_ten_pass_take_crosses_threads_commits_once_and_undoes() -> Result<(), Error> {
    for (hz, bpm, block) in [(44100, 137., 37usize), (48000, 95., 256)] {
        let rate = DeviceSampleRate::new(hz)?;
        let mut candidate = crate::app::tracker_lab()?
            .core
            .snapshot()
            .document()
            .candidate();
        candidate.transport.default_tempo = TempoBpm::try_from(bpm)?;
        candidate.transport.tempo_changes.clear();
        let mut doc = crate::song::Song::of(candidate)?.core;
        let before = doc.snapshot();
        let arm = context(before.clone())?;
        let instrument = before.document().data().instruments[0].id;
        let (source, mut producer) = exact_loop_source(instrument, rate);
        let mut playback =
            PatternLoopPlayback::prepare_pattern(&before, arm.pattern, instrument, rate)?;
        let tempo = TempoMap::new(Bpm::new(bpm)?, &[], SampleRate::new(rate.as_f32())?)?;
        let frames = tempo
            .position_of(MusicalTick::new(arm.source.end().as_u64()))?
            .as_u64();
        assert_eq!(frames, playback.clock().loop_frames().as_u64());
        let attempt =
            doc.workspace
                .files
                .borrow_mut()
                .arm_loop(&doc.id, arm.clone(), source, budget())?;
        assert_eq!(
            doc.workspace
                .files
                .borrow_mut()
                .poll_loop(&doc.id, attempt.capture())?
                .state(),
            CaptureState::ArmedOrActive
        );
        assert!(doc.close_intent()?.finish().is_err());
        let worker = std::thread::spawn(move || -> Result<CaptureState, Error> {
            let mut pcm = [0.; 512];
            for pass in 0..10 {
                for (tick, message) in [
                    (120, [0x90, 72, 100]),
                    (120, [0x90, 76, 108]),
                    (240, [0x80, 72, 0]),
                    (360, [0x80, 76, 0]),
                ] {
                    let at = SampleTime::new(
                        pass * frames + tempo.position_of(MusicalTick::new(tick))?.as_u64(),
                    );
                    let receipt = producer.publish(at, Midi1Input::from_bytes(message)?)?;
                    assert_eq!(receipt.capture, CaptureDisposition::Recorded);
                }
                let mut left = usize::try_from(frames)?;
                while left > 0 {
                    let count = block.min(left);
                    producer.render(&mut pcm[..count * 2])?;
                    left -= count;
                }
                producer.fence(SampleTime::new((pass + 1) * frames))?;
            }
            Ok(producer.finish()?)
        });
        assert_eq!(
            worker.join().map_err(|_| "capture worker panicked")??,
            CaptureState::Complete
        );
        let mut files = doc.workspace.files.borrow_mut();
        assert_eq!(
            files.poll_loop(&doc.id, attempt.capture())?.state(),
            CaptureState::Complete
        );
        let projection = files.project_loop(&doc.id, attempt.capture())?;
        assert_eq!(projection.passes.len(), 10);
        assert_eq!(projection.segments.len(), 20);
        for pass in &projection.passes {
            let ticks: Vec<_> = projection
                .segments
                .iter()
                .filter(|s| s.pass == *pass)
                .map(|s| (s.start.as_u64(), s.end.as_u64()))
                .collect();
            assert_eq!(ticks, [(120, 240), (120, 360)]);
        }
        let draft = arm.draft(
            LoopPassSelection::try_new(vec![projection.passes[9]])?,
            CarryOutPolicy::Refuse,
        );
        let overlay = OverlayTakeId::try_new(1)?;
        let (preview, _report) =
            playback.preview_overdub(overlay, &draft, &projection, budget())?;
        assert_eq!(preview.inserted_notes.len(), 2);
        let reply = files.commit_loop(&doc.id, &attempt, draft.clone())?;
        assert_eq!(reply.result.effect(), OperationEffect::Complete);
        assert!(reply.scheduling_failure.is_none());
        assert!(reply.quality_observation_failure.is_none());
        let binding = reply.binding;
        assert_eq!(
            files.commit_loop(&doc.id, &attempt, draft)?.binding,
            binding
        );
        files.acknowledge_loop_result(&doc.id, &binding)?;
        let after = files.snapshot(&doc.id)?;
        let _handoff = playback.commit_overlay_revision(&before, &after, overlay)?;
        assert_eq!(
            after.document().data().patterns[0].notes.len(),
            before.document().data().patterns[0].notes.len() + 2
        );
        let receipt = files.retained_loop(&doc.id)?.ok_or("lost take")?;
        files.acknowledge_loop_quality(&doc.id, &receipt)?;
        files.dispose_loop(&doc.id, &receipt)?;
        drop(files);
        doc.snapshot = after;
        doc.change_history(doc.snapshot().revision().expected(), HistoryDirection::Undo)?;
        assert_eq!(
            doc.snapshot().document().data().patterns,
            before.document().data().patterns
        );
    }
    Ok(())
}

#[test]
fn tracker_capture_requires_a_fence_and_explicit_disposal() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let arm = context(doc.snapshot())?;
    let instrument = arm.base.document().data().instruments[0].id;
    let mut files = doc.workspace.files.borrow_mut();
    for state in [
        CaptureState::Interrupted,
        CaptureState::Complete,
        CaptureState::Partial,
    ] {
        let (source, mut producer) = exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
        let attempt = files.arm_loop(&doc.id, arm.clone(), source, budget())?;
        let mut pcm = [0.; 512];
        match state {
            CaptureState::Interrupted => {
                producer.render(&mut pcm)?;
                assert!(producer.finish().is_err(), "no source fence");
            }
            CaptureState::Complete => {
                let pedal = producer
                    .publish(SampleTime::new(1), Midi1Input::from_bytes([0xb0, 64, 127])?)?;
                assert_eq!(pedal.capture, CaptureDisposition::Recorded);
                producer.render(&mut pcm)?;
                producer.fence(SampleTime::new(256))?;
                assert_eq!(producer.finish()?, state);
            }
            CaptureState::Partial => {
                let mut stopped = false;
                for i in 0..4100 {
                    let status = if i % 2 == 0 { 0x90 } else { 0x80 };
                    let receipt = producer.publish(
                        SampleTime::new(i),
                        Midi1Input::from_bytes([status, 64, 100])?,
                    )?;
                    if matches!(receipt.capture, CaptureDisposition::Stopped(_)) {
                        stopped = true;
                        break;
                    }
                }
                assert!(stopped);
                for _ in 0..17 {
                    producer.render(&mut pcm)?;
                }
                producer.fence(SampleTime::new(4352))?;
                assert_eq!(producer.finish()?, state);
            }
            CaptureState::ArmedOrActive => unreachable!(),
        }
        assert_eq!(files.poll_loop(&doc.id, attempt.capture())?.state(), state);
        let error = files.project_loop(&doc.id, attempt.capture()).unwrap_err();
        if state == CaptureState::Complete {
            assert!(
                error
                    .to_string()
                    .contains("cannot represent sustain or expression"),
                "{error}"
            );
        } else {
            assert!(matches!(
                error,
                perty_files::native_project::NativeServiceError::Recording(
                    RecordingError::Unresolved
                )
            ));
        }
        assert_eq!(files.snapshot(&doc.id)?.revision(), arm.base.revision());
        assert!(files.close(&doc.id, CloseDisposition::Discard).is_err());
        let receipt = files.retained_loop(&doc.id)?.ok_or("lost take")?;
        files.acknowledge_loop_quality(&doc.id, &receipt)?;
        files.dispose_loop(&doc.id, &receipt)?;
        assert!(files.poll_loop(&doc.id, attempt.capture()).is_err());
    }
    Ok(())
}

#[test]
fn tracker_wrap_pairs_repeated_pitch_and_retains_pass_selection() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let arm = context(doc.snapshot())?;
    let instrument = arm.base.document().data().instruments[0].id;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let playback = PatternLoopPlayback::prepare_pattern(&arm.base, arm.pattern, instrument, rate)?;
    let wrap = playback.clock().loop_frames().as_u64();
    let (source, mut producer) = exact_loop_source(instrument, rate);
    let mut files = doc.workspace.files.borrow_mut();
    let attempt = files.arm_loop(&doc.id, arm.clone(), source, budget())?;
    for (frame, status) in [
        (wrap - 800, 0x90),
        (wrap - 400, 0x90),
        (wrap, 0x80),
        (wrap + 400, 0x80),
    ] {
        let receipt = producer.publish(
            SampleTime::new(frame),
            Midi1Input::from_bytes([status, 64, 100])?,
        )?;
        assert_eq!(receipt.capture, CaptureDisposition::Recorded);
    }
    let blocks = (wrap + 800).div_ceil(256);
    for _ in 0..blocks {
        producer.render(&mut [0.; 512])?;
    }
    producer.fence(SampleTime::new(blocks * 256))?;
    assert_eq!(producer.finish()?, CaptureState::Complete);
    assert_eq!(
        files.poll_loop(&doc.id, attempt.capture())?.state(),
        CaptureState::Complete
    );
    let projection = files.project_loop(&doc.id, attempt.capture())?;
    assert_eq!(projection.passes.len(), 2);
    let [first, second, carry] = projection.segments.as_slice() else {
        return Err("Expected two attacks and a continuation".into());
    };
    assert!(first.attack && !first.continues && second.attack && second.continues && !carry.attack);
    assert_eq!(first.end, arm.source.end());
    assert_eq!(second.occurrence, carry.occurrence);
    assert_ne!(first.occurrence, second.occurrence);
    let isolated = arm.draft(
        LoopPassSelection::try_new(vec![carry.pass])?,
        CarryOutPolicy::Refuse,
    );
    assert!(preview_loop_commit(&isolated, &projection, budget()).is_err());
    let joined = arm.draft(
        LoopPassSelection::try_new(projection.passes.clone())?,
        CarryOutPolicy::Refuse,
    );
    assert_eq!(
        preview_loop_commit(&joined, &projection, budget())?
            .inserted_notes
            .len(),
        2
    );
    let receipt = files.retained_loop(&doc.id)?.ok_or("lost take")?;
    files.acknowledge_loop_quality(&doc.id, &receipt)?;
    files.dispose_loop(&doc.id, &receipt)?;
    Ok(())
}

#[test]
fn tracker_rejects_an_unfunded_producer_before_activation() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let arm = context(doc.snapshot())?;
    let instrument = arm.base.document().data().instruments[0].id;
    let mut files = doc.workspace.files.borrow_mut();
    let (source, mut producer) = exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
    let mut limits = budget();
    // Enough to hold the registry and the project-side grants, but not the raw session.
    limits.total_bytes = RecordingBytes::new(44 << 20);
    assert!(matches!(
        files.arm_loop(&doc.id, arm.clone(), source, limits),
        Err(perty_files::native_project::NativeServiceError::Recording(
            RecordingError::Capacity(_)
        ))
    ));
    assert!(producer.render(&mut [0.; 512]).is_err());
    assert!(files.retained_loop(&doc.id)?.is_none());
    assert_eq!(files.snapshot(&doc.id)?.revision(), arm.base.revision());
    Ok(())
}

#[test]
fn abandoned_tracker_source_reports_why_and_allows_disposal() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let arm = context(doc.snapshot())?;
    let instrument = arm.base.document().data().instruments[0].id;
    let (source, producer) = exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
    let mut files = doc.workspace.files.borrow_mut();
    let attempt = files.arm_loop(&doc.id, arm, source, budget())?;
    drop(producer);
    let progress = files.poll_loop(&doc.id, attempt.capture())?;
    assert_eq!(
        progress,
        LoopSourceProgress::Failed("Loop producer dropped before finish")
    );
    let receipt = files.retained_loop(&doc.id)?.ok_or("lost take")?;
    assert_eq!(receipt.state, CaptureState::Interrupted);
    assert_eq!(
        receipt.diagnostic,
        Some("Loop producer dropped before finish")
    );
    files.acknowledge_loop_quality(&doc.id, &receipt)?;
    files.dispose_loop(&doc.id, &receipt)?;
    Ok(())
}

#[test]
fn tracker_replace_preserves_overlapping_and_end_boundary_notes() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let before = doc.snapshot();
    let original = &before.document().data().patterns[0];
    let instrument = before.document().data().instruments[0].id;
    let mut arm = context(before.clone())?;
    // The chord at 960 overlaps this window. A second chord starts at its exclusive end.
    arm.source = SourceInterval::new(SongTick::new(1440), SongTick::new(1920))?;
    arm.destination.origin = ClipTick::new(1440);
    arm.mode = NoteCommitMode::Replace;
    let (source, mut producer) = exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
    let mut files = doc.workspace.files.borrow_mut();
    let attempt = files.arm_loop(&doc.id, arm.clone(), source, budget())?;
    for (frame, status) in [(0, 0x90), (200, 0x80)] {
        let receipt = producer.publish(
            SampleTime::new(frame),
            Midi1Input::from_bytes([status, 72, 100])?,
        )?;
        assert_eq!(receipt.capture, CaptureDisposition::Recorded);
    }
    producer.render(&mut [0.; 512])?;
    producer.fence(SampleTime::new(256))?;
    assert_eq!(producer.finish()?, CaptureState::Complete);
    assert_eq!(
        files.poll_loop(&doc.id, attempt.capture())?.state(),
        CaptureState::Complete
    );
    let projection = files.project_loop(&doc.id, attempt.capture())?;
    let draft = arm.draft(
        LoopPassSelection::try_new(projection.passes.clone())?,
        CarryOutPolicy::Refuse,
    );
    let preview = preview_loop_commit(&draft, &projection, budget())?;
    let removed = original
        .notes
        .iter()
        .find(|note| note.start == ClipTick::new(1447))
        .ok_or("missing off-grid note")?;
    assert_eq!(preview.replaced_notes, [removed.id]);
    assert_eq!(preview.inserted_notes.len(), 1);
    assert_eq!(files.snapshot(&doc.id)?.revision(), before.revision());
    let reply = files.commit_loop(&doc.id, &attempt, draft)?;
    assert_eq!(reply.result.effect(), OperationEffect::Complete);
    assert!(reply.scheduling_failure.is_none() && reply.quality_observation_failure.is_none());
    let binding = reply.binding;
    let after = files.snapshot(&doc.id)?;
    let notes = &after.document().data().patterns[0].notes;
    assert_eq!(notes.len(), original.notes.len());
    assert!(!notes.iter().any(|note| note.id == removed.id));
    for note in original.notes.iter().filter(|n| n.id != removed.id) {
        assert!(notes.contains(note));
    }
    assert!(
        notes
            .iter()
            .any(|note| note.start == ClipTick::new(1440) && note.pitch.as_u8() == 72)
    );
    files.acknowledge_loop_result(&doc.id, &binding)?;
    let receipt = files.retained_loop(&doc.id)?.ok_or("lost take")?;
    files.acknowledge_loop_quality(&doc.id, &receipt)?;
    files.dispose_loop(&doc.id, &receipt)?;
    let undo =
        files.change_history(&doc.id, after.revision().expected(), HistoryDirection::Undo)?;
    assert_eq!(undo.effect(), OperationEffect::Complete);
    assert_eq!(
        &files.snapshot(&doc.id)?.document().data().patterns[0],
        original
    );
    Ok(())
}

#[test]
fn failed_render_reports_interruption_after_producer_retirement() -> Result<(), Error> {
    let doc = crate::app::tracker_lab()?.core;
    let arm = context(doc.snapshot())?;
    let instrument = arm.base.document().data().instruments[0].id;
    let (mut source, mut producer) = exact_loop_source(instrument, DeviceSampleRate::DVD_QUALITY);
    source.prepare(&arm)?;
    source.activate()?;
    assert!(producer.render(&mut [0.; 3]).is_err());
    assert_eq!(
        source.poll()?,
        LoopSourceProgress::State(CaptureState::ArmedOrActive)
    );
    drop(producer);
    assert_eq!(
        source.poll()?,
        LoopSourceProgress::Failed("Loop producer operation failed")
    );
    Ok(())
}
