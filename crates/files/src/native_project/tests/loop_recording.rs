use super::*;
use perty_project::{
    authoring::recording::*,
    automation::SongTick,
    notes::{ClipTick, NoteVelocity},
    sampling::UnitValue,
};

enum Source {
    Terminal(CaptureState),
    RejectActivation,
    PanicOnActivation,
    PanicOnPrepare,
    FailFirstPoll,
}
impl NativeLoopSource for Source {
    fn activate(&mut self) -> Result<(), BackendError> {
        if matches!(self, Self::PanicOnActivation) {
            panic!("test adapter panic");
        }
        if matches!(self, Self::RejectActivation) {
            return Err(BackendError::State("activation refused"));
        }
        Ok(())
    }
    fn prepare(&mut self, _: &LoopNoteArmContext) -> Result<(), BackendError> {
        if matches!(self, Self::PanicOnPrepare) {
            panic!("test preparation panic");
        }
        Ok(())
    }
    fn reserved_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(1024)
    }
    fn poll(&mut self) -> Result<LoopSourceProgress, BackendError> {
        match self {
            Self::Terminal(state) => Ok(LoopSourceProgress::State(*state)),
            Self::FailFirstPoll => {
                *self = Self::Terminal(CaptureState::Complete);
                Err(BackendError::State("transient poll failure"))
            }
            Self::RejectActivation | Self::PanicOnActivation | Self::PanicOnPrepare => {
                panic!("a rejected source cannot be polled")
            }
        }
    }
    fn project(&mut self, _: RecordingLimits) -> Result<OwnedLoopNoteProjection, BackendError> {
        let pass = RecordedPassId::try_new(1).unwrap();
        Ok(OwnedLoopNoteProjection {
            passes: vec![pass],
            segments: vec![ProjectedLoopSegment {
                pass,
                occurrence: RecordedOccurrence::new(
                    RecordedSourceGeneration::try_new(1).unwrap(),
                    RecordedOccurrenceOrdinal::try_new(1).unwrap(),
                ),
                start: SongTick::new(1),
                end: SongTick::new(10),
                pitch: perty_core::MidiNote::new(72).unwrap(),
                velocity: NoteVelocity::new(UnitValue::MAX),
                attack: true,
                continues: false,
                onset_error: NativeFrameError::new(0),
                release_error: NativeFrameError::new(0),
                ending: LoopSegmentEnding::KeyRelease,
            }],
            controllers: false,
        })
    }
}
fn budget() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(1),
        total_bytes: RecordingBytes::new(64 << 20),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16384),
        receipt_bytes: RecordingBytes::new(1 << 20),
        pinned_bytes: RecordingBytes::new(8 << 20),
        preparation_bytes: RecordingBytes::new(32 << 20),
    }
}
fn context(base: ProjectSnapshot) -> LoopNoteArmContext {
    LoopNoteArmContext {
        pattern: base.document().data().patterns[0].id,
        base,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(120)).unwrap(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(10).unwrap(),
    }
}
#[test]
fn mounted_loop_conflict_retry_replay_undo_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("take.ptz.zip");
    seed(&source);
    let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let id = files.open(path(&source)).unwrap();
    let arm = context(files.snapshot(&id).unwrap());
    let attempt = files
        .arm_loop(
            &id,
            arm.clone(),
            Box::new(Source::Terminal(CaptureState::Complete)),
            budget(),
        )
        .unwrap();
    assert!(files.close(&id, CloseDisposition::Discard).is_err());
    assert!(
        files
            .stage_cold_open(&id, ColdOpenIntent::Native(path(&source)))
            .is_err()
    );
    assert!(files.project_loop(&id, attempt.capture()).is_err());
    let active = files.retained_loop(&id).unwrap().unwrap();
    assert!(files.dispose_loop(&id, &active).is_err());
    assert_eq!(
        files.poll_loop(&id, attempt.capture()).unwrap().state(),
        CaptureState::Complete
    );
    assert!(files.dispose_loop(&id, &active).is_err());
    let projection = files.project_loop(&id, attempt.capture()).unwrap();
    let mut draft = arm.draft(
        LoopPassSelection::try_new(projection.passes.clone()).unwrap(),
        CarryOutPolicy::Refuse,
    );
    assert_eq!(
        preview_loop_commit(&draft, &projection, budget())
            .unwrap()
            .inserted_notes
            .len(),
        1
    );
    let _previous = edit_pitch(&mut files, &id);
    let edited = files.snapshot(&id).unwrap();
    let conflict = files.commit_loop(&id, &attempt, draft.clone()).unwrap();
    assert_eq!(conflict.result.effect(), OperationEffect::None);
    let previous = conflict.binding;
    draft.base = edited.clone();
    assert!(files.retry_loop(&id, &previous, draft.clone()).is_err());
    files.acknowledge_loop_result(&id, &previous).unwrap();
    let retry = files.retry_loop(&id, &previous, draft.clone()).unwrap();
    let published = files.commit_loop(&id, &retry, draft.clone()).unwrap();
    assert_eq!(published.result.effect(), OperationEffect::Complete);
    assert!(published.scheduling_failure.is_none());
    assert!(published.quality_observation_failure.is_none());
    assert!(!published.original_tempo_differs);
    let binding = published.binding;
    let saved = files.snapshot(&id).unwrap();
    assert_eq!(
        files.commit_loop(&id, &retry, draft).unwrap().binding,
        binding
    );
    assert_eq!(files.snapshot(&id).unwrap().revision(), saved.revision());
    assert_eq!(
        saved.document().data().patterns[0].notes.len(),
        edited.document().data().patterns[0].notes.len() + 1
    );
    let _publication = files
        .save(&id, saved.revision().expected(), SaveIntent::Save)
        .unwrap();
    assert!(files.close(&id, CloseDisposition::Clean).is_err());
    let receipt = files.retained_loop(&id).unwrap().unwrap();
    assert!(files.dispose_loop(&id, &receipt).is_err());
    if let Some(result) = &receipt.result {
        files.acknowledge_loop_result(&id, result).unwrap();
    }
    files.acknowledge_loop_quality(&id, &receipt).unwrap();
    files.dispose_loop(&id, &receipt).unwrap();
    assert!(files.retained_loop(&id).unwrap().is_none());
    let _undo = files
        .change_history(&id, saved.revision().expected(), HistoryDirection::Undo)
        .unwrap();
    assert_eq!(
        files.snapshot(&id).unwrap().document().data().patterns,
        edited.document().data().patterns
    );
    let _closed = files.close(&id, CloseDisposition::Discard).unwrap();
    let reopened = files.open(path(&source)).unwrap();
    assert_eq!(
        files.snapshot(&reopened).unwrap().document().data(),
        saved.document().data()
    );
}
#[test]
fn failed_arm_and_partial_take_preserve_registration() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let (candidate, assets) = sample_fixture::fixture();
    let id = files
        .open_detached(LoadedProject::new(candidate, assets).unwrap())
        .unwrap();
    let arm = context(files.snapshot(&id).unwrap());
    let mut tiny = budget();
    tiny.total_bytes = RecordingBytes::new(1);
    assert!(
        files
            .arm_loop(
                &id,
                arm.clone(),
                Box::new(Source::Terminal(CaptureState::Complete)),
                tiny
            )
            .is_err()
    );
    let _previous = edit_pitch(&mut files, &id);
    assert!(
        files
            .arm_loop(
                &id,
                arm,
                Box::new(Source::Terminal(CaptureState::Complete)),
                budget()
            )
            .is_err()
    );
    let arm = context(files.snapshot(&id).unwrap());
    let attempt = files
        .arm_loop(
            &id,
            arm.clone(),
            Box::new(Source::Terminal(CaptureState::Partial)),
            budget(),
        )
        .unwrap();
    assert!(
        files
            .arm_loop(
                &id,
                arm,
                Box::new(Source::Terminal(CaptureState::Complete)),
                budget()
            )
            .is_err()
    );
    assert_eq!(
        files.poll_loop(&id, attempt.capture()).unwrap().state(),
        CaptureState::Partial
    );
    assert!(files.project_loop(&id, attempt.capture()).is_err());
    let receipt = files.retained_loop(&id).unwrap().unwrap();
    assert!(files.dispose_loop(&id, &receipt).is_err());
    if let Some(result) = &receipt.result {
        files.acknowledge_loop_result(&id, result).unwrap();
    }
    files.acknowledge_loop_quality(&id, &receipt).unwrap();
    files.dispose_loop(&id, &receipt).unwrap();
    let _closed = files.close(&id, CloseDisposition::Discard).unwrap();
}

#[test]
fn failed_activation_rolls_back_and_transient_poll_retains_the_same_take() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
    let (candidate, assets) = sample_fixture::fixture();
    let id = files
        .open_detached(LoadedProject::new(candidate, assets).unwrap())
        .unwrap();
    let arm = context(files.snapshot(&id).unwrap());
    assert!(matches!(
        files.arm_loop(
            &id,
            arm.clone(),
            Box::new(Source::RejectActivation),
            budget()
        ),
        Err(NativeServiceError::Recording(RecordingError::Backend(
            BackendError::State("activation refused")
        )))
    ));
    assert!(files.retained_loop(&id).unwrap().is_none());
    assert_eq!(files.snapshot(&id).unwrap().revision(), arm.base.revision());
    let attempt = files
        .arm_loop(&id, arm.clone(), Box::new(Source::FailFirstPoll), budget())
        .unwrap();
    assert!(matches!(
        files.poll_loop(&id, attempt.capture()),
        Err(NativeServiceError::Recording(RecordingError::Backend(
            BackendError::State("transient poll failure")
        )))
    ));
    let active = files.retained_loop(&id).unwrap().unwrap();
    assert_eq!(active.attempt, attempt);
    assert_eq!(active.state, CaptureState::ArmedOrActive);
    assert!(files.close(&id, CloseDisposition::Discard).is_err());
    assert!(files.project_loop(&id, attempt.capture()).is_err());
    assert_eq!(
        files.poll_loop(&id, attempt.capture()).unwrap().state(),
        CaptureState::Complete
    );
    assert_eq!(
        files
            .project_loop(&id, attempt.capture())
            .unwrap()
            .segments
            .len(),
        1
    );
    let sealed = files.retained_loop(&id).unwrap().unwrap();
    assert_eq!(sealed.attempt, attempt);
    files.acknowledge_loop_quality(&id, &sealed).unwrap();
    files.dispose_loop(&id, &sealed).unwrap();
    let _closed = files.close(&id, CloseDisposition::Discard).unwrap();
}

#[test]
#[cfg(panic = "unwind")]
fn panicking_adapter_preserves_unsaved_edits_and_allows_rearming() {
    for source in [Source::PanicOnPrepare, Source::PanicOnActivation] {
        let dir = tempfile::tempdir().unwrap();
        let mut files = NativeProjectFiles::new(limits(), recovery_root(&dir)).unwrap();
        let file = dir.path().join("before.ptz.zip");
        seed(&file);
        let id = files.open(path(&file)).unwrap();
        let _previous = edit_pitch(&mut files, &id);
        let arm = context(files.snapshot(&id).unwrap());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            files.arm_loop(&id, arm.clone(), Box::new(source), budget())
        }));
        assert!(result.is_err());
        assert!(files.retained_loop(&id).unwrap().is_none());
        assert_eq!(
            files.snapshot(&id).unwrap().document().data(),
            arm.base.document().data()
        );
        assert_eq!(files.observe(&id).unwrap().dirty, DirtyState::Dirty);
        let attempt = files
            .arm_loop(
                &id,
                arm,
                Box::new(Source::Terminal(CaptureState::Interrupted)),
                budget(),
            )
            .unwrap();
        let _progress = files.poll_loop(&id, attempt.capture()).unwrap();
        let receipt = files.retained_loop(&id).unwrap().unwrap();
        files.acknowledge_loop_quality(&id, &receipt).unwrap();
        files.dispose_loop(&id, &receipt).unwrap();
        let _closed = files.close(&id, CloseDisposition::Discard).unwrap();
    }
}
