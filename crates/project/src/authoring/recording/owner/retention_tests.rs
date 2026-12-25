//! Synthetic retention adversaries, not native capture/source qualification.
use super::*;
use crate::authoring::{
    operations::{NoteCommitMode, ProjectOperation},
    recording::{ArmContext, CommitDraft, OwnedNoteProjection, ProjectedRecordedNote},
    revision::ProjectSnapshot,
};
use std::{cell::Cell, rc::Rc};
fn service() -> ApplicationService<()> {
    ApplicationService::new(crate::authoring::operations::tests::core())
}
fn limits() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(16_384),
        receipt_bytes: RecordingBytes::new(32_768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    }
}
fn note_context(base: ProjectSnapshot) -> ArmContext {
    ArmContext {
        pattern: base.document().data().patterns[0].id,
        base,
        source: SourceInterval::new(
            crate::automation::SongTick::new(0),
            crate::automation::SongTick::new(960),
        )
        .unwrap(),
        destination: NoteDestination {
            origin: crate::notes::ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
    }
}

struct MetadataContext {
    notes: ArmContext,
    text: String,
    override_bytes: Option<RecordingBytes>,
}
// Deliberately not Clone: preparation must retain the supplied owner by move.
#[derive(Debug, PartialEq)]
struct MetadataDraft {
    notes: CommitDraft,
    text: String,
    override_bytes: Option<RecordingBytes>,
}
fn text(capacity: usize) -> String {
    let mut value = String::with_capacity(capacity);
    value.push_str("take");
    value
}
fn retention(base: &ProjectSnapshot, backing: usize) -> RecordingBytes {
    RecordingBytes::new(retained_pin_bytes(base).unwrap() + u64::try_from(backing).unwrap())
}
struct TrackedProjection {
    notes: OwnedNoteProjection,
    live: Rc<Cell<usize>>,
}
impl Drop for TrackedProjection {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}
impl super::super::context::sealed::Context for MetadataContext {}
impl RecordingContext for MetadataContext {
    type Draft = MetadataDraft;
    type Projection = TrackedProjection;
    fn base(&self) -> &ProjectSnapshot {
        &self.notes.base
    }
    fn draft_base(draft: &MetadataDraft) -> &ProjectSnapshot {
        &draft.notes.base
    }
    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        Ok(self
            .override_bytes
            .unwrap_or_else(|| retention(self.base(), self.text.capacity())))
    }
    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        Ok(retention(self.base(), self.text.len()))
    }
    fn draft_retained_bytes(draft: &MetadataDraft) -> Result<RecordingBytes, RecordingError> {
        Ok(draft
            .override_bytes
            .unwrap_or_else(|| retention(&draft.notes.base, draft.text.capacity())))
    }
    fn projection_retained_bytes(
        projection: &TrackedProjection,
    ) -> Result<RecordingBytes, RecordingError> {
        ArmContext::projection_retained_bytes(&projection.notes)
    }
    fn acknowledges_original_tempo(draft: &MetadataDraft) -> bool {
        ArmContext::acknowledges_original_tempo(&draft.notes)
    }
    fn validate_arm(&self) -> Result<(), RecordingError> {
        self.notes.validate_arm()
    }
    fn validate_draft(&self, draft: &MetadataDraft, first: bool) -> Result<(), RecordingError> {
        if self.text != draft.text {
            return Err(RecordingError::PayloadMismatch);
        }
        self.notes.validate_draft(&draft.notes, first)
    }
    fn validate_recovery(draft: &MetadataDraft) -> Result<(), RecordingError> {
        ArmContext::validate_recovery(&draft.notes)
    }
    fn prepare_edit(
        &self,
        draft: &MetadataDraft,
        projection: &TrackedProjection,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError> {
        self.notes
            .prepare_edit(&draft.notes, &projection.notes, limits)
    }
    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        projection: &TrackedProjection,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError> {
        ArmContext::check_preparation(snapshot, edit, &projection.notes, limits)
    }
}
#[derive(Default)]
struct Backend {
    prepare_calls: Cell<usize>,
    project_calls: usize,
    live_projections: Rc<Cell<usize>>,
    peak_projections: usize,
    observation: Option<BackendObservation<u64>>,
    refuse_observation: bool,
}
impl CaptureBackend for Backend {
    type Context = MetadataContext;
    type Take = ();
    type Quality = u64;
    type ArmInput = ();
    type PreparedArm = ();
    type Input = ();
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;
    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(u64::try_from(size_of::<Self>()).unwrap())
    }
    fn has_active_capture(&self) -> bool {
        self.observation
            .is_some_and(|o| o.state == CaptureState::ArmedOrActive)
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(usize::from(self.observation.is_some()))
    }
    fn prepare_arm(
        &self,
        context: &MetadataContext,
        current: &ApplicationRead,
        (): (),
    ) -> Result<(), BackendError> {
        // Test telemetry only: no source changes behind the readonly preflight.
        self.prepare_calls.set(self.prepare_calls.get() + 1);
        assert!(current.same_project_lifetime(context.base()));
        if self.observation.is_some() {
            return Err(BackendError::Message("retained synthetic take".into()));
        }
        Ok(())
    }
    fn arm_bytes(&self, (): &()) -> RecordingBytes {
        RecordingBytes::new(0)
    }
    fn arm(&mut self, (): ()) -> Result<(), BackendError> {
        self.observation = Some(BackendObservation {
            state: CaptureState::ArmedOrActive,
            quality: Some(1),
            sources_quiescent: false,
            saturated: false,
        });
        Ok(())
    }
    fn consume(&mut self, (): (), (): ()) -> Result<(), BackendError> {
        self.observation = Some(BackendObservation {
            state: CaptureState::Complete,
            quality: Some(1),
            sources_quiescent: true,
            saturated: false,
        });
        Ok(())
    }
    fn observe(&self, (): ()) -> Result<BackendObservation<u64>, BackendError> {
        if self.refuse_observation {
            return Err(BackendError::Message(
                "synthetic observation refusal".into(),
            ));
        }
        self.observation
            .ok_or_else(|| BackendError::Message("no synthetic take".into()))
    }
    fn project(
        &mut self,
        (): (),
        limits: RecordingLimits,
    ) -> Result<TrackedProjection, BackendError> {
        self.project_calls += 1;
        if limits.projection_notes.get() < 1
            || limits.projection_bytes.as_u64()
                < u64::try_from(size_of::<ProjectedRecordedNote>()).unwrap()
        {
            return Err(BackendError::Message(
                "synthetic projection capacity".into(),
            ));
        }
        self.live_projections.set(self.live_projections.get() + 1);
        self.peak_projections = self.peak_projections.max(self.live_projections.get());
        Ok(TrackedProjection {
            live: self.live_projections.clone(),
            notes: OwnedNoteProjection {
                notes: vec![ProjectedRecordedNote {
                    occurrence: RecordedOccurrence::new(
                        RecordedSourceGeneration::try_new(1).unwrap(),
                        RecordedOccurrenceOrdinal::try_new(1).unwrap(),
                    ),
                    start: crate::automation::SongTick::new(120),
                    end: crate::automation::SongTick::new(240),
                    pitch: perty_core::MidiNote::new(64).unwrap(),
                    velocity: crate::notes::NoteVelocity::new(crate::sampling::UnitValue::MAX),
                    onset_error: NativeFrameError::new(0),
                    release_error: NativeFrameError::new(0),
                }],
            },
        })
    }
    fn reserve(
        &mut self,
        (): (),
        expected: BackendObservation<u64>,
    ) -> Result<&mut Self, BackendError> {
        if self.observe(())? != expected || self.has_active_capture() {
            return Err(BackendError::Message("synthetic source changed".into()));
        }
        Ok(self)
    }
    fn discard(&mut self, (): (), expected: BackendObservation<u64>) -> Result<(), BackendError> {
        if self.observe(())? != expected || !expected.sources_quiescent {
            return Err(BackendError::Message("synthetic source retained".into()));
        }
        self.observation = None;
        Ok(())
    }
}
fn context(base: ProjectSnapshot, capacity: usize) -> MetadataContext {
    MetadataContext {
        notes: note_context(base),
        text: text(capacity),
        override_bytes: None,
    }
}
fn draft(base: ProjectSnapshot, capacity: usize) -> MetadataDraft {
    MetadataDraft {
        notes: note_context(base).first_draft(),
        text: text(capacity),
        override_bytes: None,
    }
}
fn owner(pinned: RecordingBytes) -> RecordingOwner<(), Backend> {
    let mut limits = limits();
    limits.pinned_bytes = pinned;
    RecordingOwner::new(service(), Backend::default(), limits).unwrap()
}

#[test]
fn fixed_registry_charge_covers_its_measured_allocations_and_owner_header() {
    let service = service();
    let backend = Backend::default();
    let baseline = u64::try_from(size_of::<RecordingOwner<(), Backend>>()).unwrap()
        + backend.base_bytes().as_u64();
    let mut built = None;
    let measured = allocation_counter::measure(|| {
        built = Some(RecordingOwner::new(service, backend, limits()).unwrap());
    });
    assert_eq!(
        built.unwrap().charged_bytes().as_u64() - baseline,
        measured.bytes_total
    );
}

#[test]
fn arm_checks_metadata_and_first_draft_before_backend_preflight() {
    for short in [false, true] {
        let application = service();
        let arm = context_for(&application, 32_768);
        let actual = draft(arm.base().clone(), 4);
        let allocations = allocation_counter::measure(|| {
            let _arm = arm.arm_retained_bytes().unwrap();
            let _first = arm.first_draft_retained_bytes().unwrap();
            let _actual = MetadataContext::draft_retained_bytes(&actual).unwrap();
        });
        assert_eq!(allocations.count_total, 0);
        let required = arm.arm_retained_bytes().unwrap().as_u64()
            + arm.first_draft_retained_bytes().unwrap().as_u64();
        let mut limits = limits();
        limits.pinned_bytes = RecordingBytes::new(required - u64::from(short));
        let mut owner = RecordingOwner::new(application, Backend::default(), limits).unwrap();
        let before = owner.charged_bytes();
        let result = owner.arm(arm, ());
        if short {
            assert!(matches!(result, Err(RecordingError::Capacity(_))));
            assert_eq!(owner.backend.prepare_calls.get(), 0);
            assert_eq!(owner.last_generation, 0);
            assert_eq!(owner.charged_bytes(), before);
        } else {
            assert!(result.is_ok());
            assert_eq!(owner.backend.prepare_calls.get(), 1);
        }
    }
}
fn context_for(application: &ApplicationService<()>, capacity: usize) -> MetadataContext {
    context(application.read().snapshot().clone(), capacity)
}

#[test]
fn non_clone_draft_moves_into_custody_and_replay_keeps_the_same_owner() {
    let mut owner = owner(RecordingBytes::new(1_000_000));
    let base = owner.read().snapshot().clone();
    let first = draft(base.clone(), 16_384);
    let pointer = first.text.as_ptr();
    let attempt = owner.arm(context(base, 8192), ()).unwrap();
    owner.input(attempt.capture(), ()).unwrap();
    owner.prepare_commit(&attempt, first).unwrap();
    assert_eq!(
        owner.row(0).unwrap().draft.as_ref().unwrap().text.as_ptr(),
        pointer
    );
    let reply = owner.publish_commit(&attempt).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    let binding = reply.binding.clone();
    let original = owner
        .row(0)
        .unwrap()
        .draft
        .as_ref()
        .unwrap()
        .notes
        .base
        .clone();
    assert_eq!(
        owner.commit(&attempt, draft(original, 4)).unwrap().binding,
        binding
    );
    assert_eq!(
        owner.row(0).unwrap().draft.as_ref().unwrap().text.as_ptr(),
        pointer
    );
    assert_eq!(owner.backend.project_calls, 1);
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn oversized_or_overflowing_first_draft_does_not_bind_an_attempt() {
    for overflow in [false, true] {
        let mut owner = owner(RecordingBytes::new(64_000));
        let base = owner.read().snapshot().clone();
        let attempt = owner.arm(context(base.clone(), 4), ()).unwrap();
        owner.input(attempt.capture(), ()).unwrap();
        let mut large = draft(base.clone(), if overflow { 4 } else { 100_000 });
        if overflow {
            large.override_bytes = Some(RecordingBytes::new(u64::MAX));
        }
        let charge = owner.charged_bytes();
        assert!(matches!(
            owner.prepare_commit(&attempt, large),
            Err(RecordingError::Capacity(_))
        ));
        assert!(owner.row(0).unwrap().draft.is_none());
        assert_eq!(owner.backend.project_calls, 0);
        assert_eq!(owner.charged_bytes(), charge);
        assert_eq!(owner.current_attempt(attempt.capture()).unwrap(), attempt);
        let reply = owner.commit(&attempt, draft(base, 4)).unwrap();
        assert_eq!(reply.historical.id().ordinal().as_u64(), 1);
        assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    }
}

#[test]
fn overflowing_arm_retention_refuses_before_source_admission() {
    let mut owner = owner(RecordingBytes::new(u64::MAX));
    let mut arm = context(owner.read().snapshot().clone(), 4);
    arm.override_bytes = Some(RecordingBytes::new(u64::MAX));
    assert!(matches!(
        owner.arm(arm, ()),
        Err(RecordingError::Capacity(_))
    ));
    assert_eq!(owner.backend.prepare_calls.get(), 0);
    assert_eq!(owner.last_generation, 0);
}

#[test]
fn successor_admission_counts_arm_old_and_new_metadata_before_replacing_custody() {
    for short in [false, true] {
        let application = service();
        let base = application.read().snapshot().clone();
        let arm = context(base.clone(), 4);
        let first = draft(base.clone(), 32);
        let prospective = draft(base.clone(), 65_536);
        let required = arm.arm_retained_bytes().unwrap().as_u64()
            + MetadataContext::draft_retained_bytes(&first)
                .unwrap()
                .as_u64()
            + MetadataContext::draft_retained_bytes(&prospective)
                .unwrap()
                .as_u64();
        let mut limits = limits();
        limits.pinned_bytes = RecordingBytes::new(required - u64::from(short));
        let mut owner = RecordingOwner::new(application, Backend::default(), limits).unwrap();
        let old_pointer = first.text.as_ptr();
        let attempt = owner.arm(arm, ()).unwrap();
        owner.input(attempt.capture(), ()).unwrap();
        let pattern = &base.document().data().patterns[0];
        let change = owner
            .edit(
                base.revision().expected(),
                AtomicEdit::single(ProjectOperation::SetNotePitch {
                    pattern: pattern.id,
                    note: pattern.notes[0].id,
                    pitch: perty_core::MidiNote::new(62).unwrap(),
                }),
            )
            .unwrap();
        assert_eq!(change.operation().effect(), OperationEffect::Complete);
        let refused = owner.commit(&attempt, first).unwrap();
        assert_eq!(refused.historical.effect(), OperationEffect::None);
        let binding = refused.binding.clone();
        owner.acknowledge_result(&binding).unwrap();
        let next = attempt.successor().unwrap();
        let fresh = draft(owner.read().snapshot().clone(), 65_536);
        let pointer = fresh.text.as_ptr();
        let row = owner.row(0).unwrap();
        assert_eq!(
            row.arm.arm_retained_bytes().unwrap().as_u64()
                + MetadataContext::draft_retained_bytes(row.draft.as_ref().unwrap())
                    .unwrap()
                    .as_u64()
                + MetadataContext::draft_retained_bytes(&fresh)
                    .unwrap()
                    .as_u64(),
            required
        );
        let charged = owner.charged_bytes();
        let result = owner.install_successor(&binding, next.clone(), fresh);
        assert_eq!(owner.charged_bytes(), charged);
        if short {
            assert!(matches!(result, Err(RecordingError::Capacity(_))));
            assert_eq!(owner.current_attempt(attempt.capture()).unwrap(), attempt);
            assert_eq!(
                owner.row(0).unwrap().draft.as_ref().unwrap().text.as_ptr(),
                old_pointer
            );
            assert_eq!(
                owner.row(0).unwrap().result.as_ref().unwrap().id(),
                binding.operation()
            );
            assert!(owner.row(0).unwrap().result_ack);
            assert_eq!(owner.history().len(), 1);
        } else {
            assert_eq!(result.unwrap(), next);
            assert_eq!(
                owner.row(0).unwrap().draft.as_ref().unwrap().text.as_ptr(),
                pointer
            );
            let reply = owner
                .commit(&next, draft(owner.read().snapshot().clone(), 4))
                .unwrap();
            assert_eq!(reply.historical.effect(), OperationEffect::Complete);
            assert_eq!(owner.history().len(), 2);
        }
    }
}

#[test]
fn observation_failure_retry_uses_the_fixed_non_clone_draft_before_any_result() {
    let mut owner = owner(RecordingBytes::new(1_000_000));
    let base = owner.read().snapshot().clone();
    let first = draft(base.clone(), 16_384);
    let pointer = first.text.as_ptr();
    let attempt = owner.arm(context(base.clone(), 4), ()).unwrap();
    owner.input(attempt.capture(), ()).unwrap();
    owner.backend.refuse_observation = true;
    let charge = owner.charged_bytes();
    assert!(matches!(
        owner.prepare_commit(&attempt, first),
        Err(RecordingError::ObservationUnavailable)
    ));
    let row = owner.row(0).unwrap();
    assert_eq!(row.draft.as_ref().unwrap().text.as_ptr(), pointer);
    assert!(row.prepared.is_none() && row.result.is_none());
    assert!(
        row.observation_failure
            .as_ref()
            .unwrap()
            .message
            .contains("synthetic observation refusal")
    );
    assert_eq!(owner.backend.project_calls, 0);
    owner.backend.refuse_observation = false;
    let replay = draft(base.clone(), 32_768);
    assert_ne!(replay.text.as_ptr(), pointer);
    owner.prepare_commit(&attempt, replay).unwrap();
    assert_eq!(
        owner.row(0).unwrap().draft.as_ref().unwrap().text.as_ptr(),
        pointer
    );
    let reply = owner.publish_commit(&attempt).unwrap();
    assert_eq!(reply.historical.id().ordinal().as_u64(), 1);
    assert_eq!(reply.historical.base_revision(), base.revision());
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(owner.backend.project_calls, 1);
    assert_eq!(owner.charged_bytes(), charge);
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn old_draft_addition_overflow_preserves_the_acknowledged_successor_source() {
    let mut owner = owner(RecordingBytes::new(1_000_000));
    let base = owner.read().snapshot().clone();
    let first = draft(base.clone(), 16_384);
    let pointer = first.text.as_ptr();
    let attempt = owner.arm(context(base.clone(), 4), ()).unwrap();
    owner.input(attempt.capture(), ()).unwrap();
    let pattern = &base.document().data().patterns[0];
    assert_eq!(
        owner
            .edit(
                base.revision().expected(),
                AtomicEdit::single(ProjectOperation::SetNotePitch {
                    pattern: pattern.id,
                    note: pattern.notes[0].id,
                    pitch: perty_core::MidiNote::new(62).unwrap(),
                })
            )
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let reply = owner.commit(&attempt, first).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::None);
    let binding = reply.binding.clone();
    owner.acknowledge_result(&binding).unwrap();
    let next = attempt.successor().unwrap();
    let arm_bytes = owner
        .row(0)
        .unwrap()
        .arm
        .arm_retained_bytes()
        .unwrap()
        .as_u64();
    let mut fresh = draft(owner.read().snapshot().clone(), 4);
    // Arm + new is representable at MAX; only adding the old draft overflows.
    fresh.override_bytes = Some(RecordingBytes::new(u64::MAX - arm_bytes));
    let charge = owner.charged_bytes();
    assert!(matches!(
        owner.install_successor(&binding, next, fresh),
        Err(RecordingError::Capacity("successor retention arithmetic"))
    ));
    assert_eq!(owner.current_attempt(attempt.capture()).unwrap(), attempt);
    let row = owner.row(0).unwrap();
    assert_eq!(row.draft.as_ref().unwrap().text.as_ptr(), pointer);
    assert_eq!(row.result.as_ref().unwrap().id(), binding.operation());
    assert!(row.result_ack && row.projection.is_some());
    assert_eq!(owner.backend.retained_count(), CaptureRowCount::new(1));
    assert_eq!(owner.charged_bytes(), charge);
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn failed_admission_retry_releases_previous_projection_before_rebuilding() {
    let mut owner = owner(RecordingBytes::new(1_000_000));
    let base = owner.read().snapshot().clone();
    let attempt = owner.arm(context(base.clone(), 4), ()).unwrap();
    owner.input(attempt.capture(), ()).unwrap();
    let charged = owner.charged_bytes();
    let receipt_limit = owner.limits.receipt_bytes;
    // Fault injection exercises the defensive post-build refusal path: even
    // its minimum refusal cannot fit, so no prepared result can be retained.
    owner.limits.receipt_bytes = RecordingBytes::new(0);
    for _ in 0..2 {
        assert!(matches!(
            owner.prepare_commit(&attempt, draft(base.clone(), 4)),
            Err(RecordingError::Capacity("prepared refusal storage"))
        ));
        let row = owner.row(0).unwrap();
        assert!(row.admission_refused && row.prepared.is_none() && row.result.is_none());
        assert!(row.projection.is_some());
        assert_eq!(owner.backend.live_projections.get(), 1);
        assert_eq!(owner.backend.peak_projections, 1);
        assert_eq!(owner.charged_bytes(), charged);
        assert!(owner.history().is_empty());
        assert_eq!(owner.read().snapshot().revision(), base.revision());
    }
    owner.limits.receipt_bytes = receipt_limit;
    assert_eq!(
        owner
            .commit(&attempt, draft(base, 4))
            .unwrap()
            .historical
            .effect(),
        OperationEffect::Complete
    );
    assert_eq!(owner.backend.project_calls, 3);
    assert_eq!(owner.backend.peak_projections, 1);
    assert_eq!(owner.history().len(), 1);
    let live = owner.backend.live_projections.clone();
    drop(owner);
    assert_eq!(live.get(), 0);
}
