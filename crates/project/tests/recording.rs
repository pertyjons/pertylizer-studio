//! Serial recording transactions: retained results and adversarial final cuts.
#[path = "support/recording_fixture.rs"]
mod fixture;
use fixture::*;
use perty_project::{
    authoring::{operations::*, recording::*},
    notes::{ClipTick, TickSpan},
};

#[test]
fn lost_arm_commit_and_disposal_responses_are_recoverable_without_duplicate_effect() {
    let mut owner = owner();
    let baseline_charge = owner.charged_bytes();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    let recovered = owner.enumerate().unwrap()[0].attempt.clone();
    assert_eq!(recovered, attempt);
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(reply.projection.unwrap().notes[0].onset_error.as_i64(), -1);
    let (binding, revision, quality) = (
        reply.binding.clone(),
        reply.historical.result_revision(),
        reply.quality.version,
    );
    assert_eq!(owner.history().len(), 1);
    let reply = owner.commit(&attempt, draft).unwrap();
    assert_eq!(reply.binding, binding);
    assert_eq!(reply.historical.result_revision(), revision);
    assert_eq!(owner.history().len(), 1);
    assert_eq!(
        owner.read().snapshot().document().data().patterns[0]
            .notes
            .len(),
        2
    );
    assert!(matches!(owner.can_close(), Err(RecordingError::Unresolved)));
    let disposal = attempt.capture().disposal_identity();
    assert!(matches!(
        owner.dispose(&disposal),
        Err(RecordingError::Unresolved)
    ));
    owner.acknowledge_result(&binding).unwrap();
    owner
        .acknowledge_quality(attempt.capture(), quality)
        .unwrap();
    assert_eq!(owner.dispose(&disposal).unwrap(), RetainedStatus::Resolved);
    assert_eq!(
        owner.disposal_status(&disposal).unwrap(),
        RetainedStatus::Resolved
    );
    assert_eq!(owner.dispose(&disposal).unwrap(), RetainedStatus::Resolved);
    assert_eq!(owner.charged_bytes(), baseline_charge);
    owner.can_close().unwrap();
}

#[test]
fn late_quality_changes_do_not_rewrite_a_successful_historical_receipt() {
    let mut owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    let (binding, quality) = (reply.binding.clone(), reply.quality.version);
    owner
        .acknowledge_quality(attempt.capture(), quality)
        .unwrap();
    owner.input(attempt.capture(), Input::Fault).unwrap();
    let reply = owner.commit(&attempt, draft).unwrap();
    assert_eq!(reply.binding, binding);
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_ne!(reply.quality.version, quality);
    assert_eq!(reply.quality.observation.state, CaptureState::Interrupted);
    assert_eq!(
        owner
            .quality_acknowledgement(attempt.capture(), quality)
            .unwrap(),
        AcknowledgementStatus::NotAcknowledged
    );
    owner.acknowledge_result(&binding).unwrap();
    let successor = attempt.successor().unwrap();
    let fresh = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub).first_draft();
    assert!(owner.install_successor(&binding, successor, fresh).is_err());
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn fault_at_final_source_fence_and_intervening_arm_both_prevent_publication() {
    for at_fence in [true, false] {
        let mut owner = owner();
        let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
        let before = arm.base.clone();
        let draft = arm.first_draft();
        let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
        owner.input(attempt.capture(), Input::Seal).unwrap();
        owner.prepare_commit(&attempt, draft).unwrap();
        if at_fence {
            owner.input(attempt.capture(), Input::FailAtCut).unwrap();
        } else {
            let second = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
            let _second = owner.arm(second, vec![]).unwrap();
        }
        assert_eq!(
            owner.publish_commit(&attempt).unwrap().historical.effect(),
            OperationEffect::None
        );
        assert_eq!(owner.read().snapshot().revision(), before.revision());
        assert!(owner.history().is_empty());
        assert_eq!(
            owner.read().snapshot().document().data().allocation,
            before.document().data().allocation
        );
    }
}

#[test]
fn stale_first_attempt_retains_no_effect_and_acknowledged_retry_is_idempotent() {
    let mut owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let before = owner.read().snapshot().clone();
    let pattern = &before.document().data().patterns[0];
    let changed = owner
        .edit(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.notes[0].id,
                pitch: perty_core::MidiNote::new(62).unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(changed.operation().effect(), OperationEffect::Complete);
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::None);
    assert_eq!(
        reply.historical.diagnostics()[0].code,
        DiagnosticCode::StaleRevision
    );
    let binding = reply.binding.clone();
    assert_eq!(owner.commit(&attempt, draft).unwrap().binding, binding);
    let retry = attempt.successor().unwrap();
    let fresh = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub).first_draft();
    assert!(
        owner
            .install_successor(&binding, retry.clone(), fresh.clone())
            .is_err()
    );
    owner.acknowledge_result(&binding).unwrap();
    assert_eq!(
        owner
            .install_successor(&binding, retry.clone(), fresh.clone())
            .unwrap(),
        retry
    );
    assert_eq!(
        owner
            .install_successor(&binding, retry.clone(), fresh.clone())
            .unwrap(),
        retry
    );
    assert_eq!(
        owner.result_acknowledgement(&binding).unwrap(),
        AcknowledgementStatus::Acknowledged
    );
    assert_eq!(
        owner.commit(&retry, fresh).unwrap().historical.effect(),
        OperationEffect::Complete
    );
    assert!(matches!(
        owner.publish_commit(&attempt),
        Err(RecordingError::Expired)
    ));
    assert_eq!(owner.history().len(), 2);
}

#[test]
fn malformed_final_note_refuses_whole_attempt_and_replace_preserves_crossing_onset() {
    let mut owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner
        .arm(arm, vec![note(120, 240), note(960, 970)])
        .unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let refused = owner.commit(&attempt, draft).unwrap();
    assert_eq!(refused.historical.effect(), OperationEffect::None);
    assert!(
        refused.historical.diagnostics()[0]
            .message
            .contains("RecordedOccurrenceOrdinal(2)")
    );
    assert!(owner.history().is_empty());
    let mut arm = context(owner.read().snapshot().clone(), NoteCommitMode::Replace);
    arm.source = SourceInterval::new(
        perty_project::automation::SongTick::new(120),
        perty_project::automation::SongTick::new(360),
    )
    .unwrap();
    arm.destination.origin = ClipTick::new(120);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    assert_eq!(
        owner.commit(&attempt, draft).unwrap().historical.effect(),
        OperationEffect::Complete
    );
    let read = owner.read();
    let notes = &read.snapshot().document().data().patterns[0].notes;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].start, ClipTick::new(0));
    assert_eq!(notes[0].duration, Some(TickSpan::new(960)));
}

#[test]
fn full_ledger_still_commits_existing_row_and_expired_generation_cannot_alias_reuse() {
    let mut owner = owner();
    let mut attempts = Vec::new();
    for _ in 0..2 {
        let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
        let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
        owner.input(attempt.capture(), Input::Seal).unwrap();
        attempts.push(attempt);
    }
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    assert!(matches!(
        owner.arm(arm.clone(), vec![]),
        Err(RecordingError::Capacity(_))
    ));
    let reply = owner.commit(&attempts[0], arm.first_draft()).unwrap();
    let (binding, quality) = (reply.binding.clone(), reply.quality.version);
    owner.acknowledge_result(&binding).unwrap();
    owner
        .acknowledge_quality(attempts[0].capture(), quality)
        .unwrap();
    owner
        .dispose(&attempts[0].capture().disposal_identity())
        .unwrap();
    let fresh = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let _fresh = owner.arm(fresh, vec![]).unwrap();
    assert!(matches!(
        owner.current_attempt(attempts[0].capture()),
        Err(RecordingError::Expired)
    ));
}

#[test]
fn insufficient_preparation_entitlement_never_retains_an_oversized_refusal() {
    let mut limits = limits();
    limits.preparation_bytes = RecordingBytes::new(1);
    let mut owner = RecordingOwner::new(service::<()>(8), Backend::default(), limits).unwrap();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let charge = owner.charged_bytes();
    assert!(matches!(
        owner.prepare_commit(&attempt, draft),
        Err(RecordingError::Capacity(_))
    ));
    let listing = owner.enumerate().unwrap();
    assert_eq!(listing[0].status, RetainedStatus::Unattempted);
    assert!(listing[0].admission_refused);
    assert_eq!(owner.charged_bytes(), charge);
    assert!(owner.history().is_empty());
}

#[test]
fn candidate_budget_refuses_before_building_but_keeps_a_replayable_bounded_result() {
    let mut limits = limits();
    limits.preparation_bytes = RecordingBytes::new(16384);
    let mut owner = RecordingOwner::new(service::<()>(8), Backend::default(), limits).unwrap();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240); 64]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::None);
    assert_eq!(
        reply.historical.diagnostics()[0].code,
        DiagnosticCode::ResourceLimit
    );
    let binding = reply.binding.clone();
    assert_eq!(owner.commit(&attempt, draft).unwrap().binding, binding);
    assert!(owner.history().is_empty());
}

#[test]
fn applied_input_retains_its_success_receipt_even_if_later_observation_is_unavailable() {
    let mut owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner
        .input(attempt.capture(), Input::ObservationFailure)
        .unwrap();
    let listing = owner.enumerate().unwrap();
    assert_eq!(listing[0].attempt, attempt);
    assert!(listing[0].quality_observation_failure.is_some());
    owner
        .input(attempt.capture(), Input::ObservationHealthy)
        .unwrap();
    assert_eq!(owner.enumerate().unwrap().len(), 1);
}

#[test]
fn delayed_successor_install_reports_expired_after_a_newer_successor_replaces_it() {
    let mut owner = RecordingOwner::new(service::<()>(0), Backend::default(), limits()).unwrap();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let first = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(first.capture(), Input::Seal).unwrap();
    let first_reply = owner.commit(&first, draft.clone()).unwrap();
    assert_eq!(first_reply.historical.effect(), OperationEffect::None);
    let first_binding = first_reply.binding.clone();
    owner.acknowledge_result(&first_binding).unwrap();
    let second = first.successor().unwrap();
    let installed = owner
        .install_successor(&first_binding, second.clone(), draft.clone())
        .unwrap();
    assert_eq!(installed, second);
    let second_reply = owner.commit(&second, draft.clone()).unwrap();
    assert_eq!(second_reply.historical.effect(), OperationEffect::None);
    let second_binding = second_reply.binding.clone();
    owner.acknowledge_result(&second_binding).unwrap();
    let third = second.successor().unwrap();
    let installed = owner
        .install_successor(&second_binding, third.clone(), draft.clone())
        .unwrap();
    assert_eq!(installed, third);
    assert!(matches!(
        owner.install_successor(&first_binding, second, draft),
        Err(RecordingError::Expired)
    ));
    assert_eq!(owner.current_attempt(first.capture()).unwrap(), third);
    assert!(owner.history().is_empty());
}

#[test]
fn retained_capture_does_not_block_compilation_activation_or_revision_pinned_jobs() {
    use perty_project::authoring::{compilation::*, jobs::*};
    let mut owner = owner();
    let initial = owner.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        owner.finish_compilation(initial, Ok(())).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (_, token) = owner.take_activation().unwrap().unwrap().into_parts();
    owner.confirm_activation(token).unwrap();
    let audible = owner.read().runtime().audible();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    assert!(matches!(
        owner.begin_session(),
        Err(RecordingError::Unresolved)
    ));
    owner.input(attempt.capture(), Input::Seal).unwrap();
    let result = owner.commit(&attempt, draft).unwrap();
    assert_eq!(result.historical.effect(), OperationEffect::Complete);
    let committed = result.historical.result_revision();
    let work = owner.begin_compilation().unwrap().unwrap();
    let diagnostics = RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
        code: RuntimeDiagnosticCode::CompilationFailed,
        message: "injected compiler rejection".into(),
    }])
    .unwrap();
    assert!(matches!(
        owner.finish_compilation(work, Err(diagnostics)).unwrap(),
        CompilationCompletion::Failed
    ));
    assert_eq!(owner.read().runtime().audible(), audible);
    assert_eq!(owner.read().runtime().editing(), committed);
    owner.resume_scheduling().unwrap();
    let bound = JobLimits {
        records: JobCount::new(1),
        queued: JobCount::new(1),
        workers: JobCount::new(1),
        captured_bytes: JobBytes::new(1_000_000),
        result_bytes: JobBytes::new(1_000_000),
        items_per_job: WorkCount::new(0),
        frames_per_job: WorkCount::new(0),
        artifacts_per_job: JobCount::new(0),
        path_bytes: JobBytes::new(64),
    };
    fn worker(_: WorkerContext<(), (), ()>) -> Result<(), JobError> {
        Ok(())
    }
    let mut jobs = JobRegistry::new(bound, &[]).unwrap();
    let id = jobs
        .admit_canonical(
            owner.application(),
            committed.expected(),
            JobRequest {
                options: (),
                result_reservation: JobBytes::new(1),
                items: WorkCount::new(0),
                frames: WorkCount::new(0),
                outputs: vec![],
            },
            worker,
        )
        .unwrap();
    assert_eq!(
        jobs.status(id).unwrap().input,
        InputIdentity::Canonical(committed)
    );
    assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::Requested);
    jobs.forget(jobs.status(id).unwrap().token.unwrap())
        .unwrap();
    assert!(matches!(owner.can_close(), Err(RecordingError::Unresolved)));
}

#[test]
fn post_commit_observation_outage_cannot_hide_receipt_replay_or_acknowledgement() {
    let mut owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let draft = arm.first_draft();
    let attempt = owner.arm(arm, vec![note(120, 240)]).unwrap();
    owner.input(attempt.capture(), Input::Seal).unwrap();
    owner
        .input(attempt.capture(), Input::ObservationFailureAfterCut)
        .unwrap();
    let reply = owner.commit(&attempt, draft.clone()).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert!(reply.quality_observation_failure.is_some());
    let binding = reply.binding.clone();
    let listing = owner.enumerate().unwrap();
    assert_eq!(listing[0].result_binding, Some(binding.clone()));
    assert!(listing[0].quality_observation_failure.is_some());
    for _ in 0..3 {
        let replay = owner.commit(&attempt, draft.clone()).unwrap();
        assert_eq!(replay.binding, binding);
        assert_eq!(replay.historical.effect(), OperationEffect::Complete);
        assert!(replay.quality_observation_failure.is_some());
    }
    assert_eq!(
        owner.acknowledge_result(&binding).unwrap(),
        AcknowledgementStatus::Acknowledged
    );
    owner
        .input(attempt.capture(), Input::ObservationHealthy)
        .unwrap();
    let reply = owner.publish_commit(&attempt).unwrap();
    assert!(reply.quality_observation_failure.is_none());
    let quality = reply.quality.version;
    owner
        .acknowledge_quality(attempt.capture(), quality)
        .unwrap();
    owner
        .dispose(&attempt.capture().disposal_identity())
        .unwrap();
    owner.can_close().unwrap();
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn excess_owned_projection_capacity_refuses_before_allocating_note_drafts() {
    let owner = owner();
    let arm = context(owner.read().snapshot().clone(), NoteCommitMode::Overdub);
    let mut notes = Vec::with_capacity(1024);
    notes.push(note(120, 240));
    let projection = OwnedNoteProjection { notes };
    let mut outcome = None;
    let allocations = allocation_counter::measure(|| {
        outcome = Some(arm.prepare_edit(&arm.first_draft(), &projection, fixture::limits()));
    });
    assert!(matches!(
        outcome.unwrap(),
        Err(RecordingError::Capacity("owned projection and note drafts"))
    ));
    assert_eq!(allocations.count_total, 0);
}

#[test]
fn legacy_external_note_host_can_observe_retirement_after_losing_manual_token() {
    use perty_project::authoring::compilation::CompilationCompletion;
    let mut o = owner();
    let ticket = o.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        o.finish_compilation(ticket, Ok(())).unwrap(),
        CompilationCompletion::Prepared
    ));
    drop(o.take_activation().unwrap().unwrap());
    o.observe_session_ended().unwrap();
    assert!(o.read().runtime().is_ended());
    o.can_close().unwrap();
}
