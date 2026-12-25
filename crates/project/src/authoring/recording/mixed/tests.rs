//! Synthetic mixed-kind custody; no private native source qualification.
use super::super::test_support::*;
use super::*;
use crate::{
    assets::CanonicalAssetLease,
    authoring::{
        application::{ApplicationRead, ApplicationService},
        operations::*,
    },
    automation::SongTick,
    notes::{ClipTick, NoteVelocity},
    sampling::UnitValue,
};
use perty_core::MidiNote;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    Notes,
    Audio,
}
impl Take {
    const fn slot(self) -> usize {
        match self {
            Self::Notes => 0,
            Self::Audio => 1,
        }
    }
}
#[derive(Clone, Default)]
struct Telemetry {
    prepares: Rc<Cell<usize>>,
    projects: Rc<Cell<[usize; 2]>>,
    reserves: Rc<Cell<[usize; 2]>>,
}
struct Backend {
    source: ProjectSnapshot,
    pcm: CanonicalAssetLease,
    states: [Option<CaptureState>; 2],
    telemetry: Telemetry,
    wrong_projection: bool,
}
impl Backend {
    fn new(source: ProjectSnapshot) -> Self {
        Self {
            source,
            pcm: pcm().into_lease(),
            states: [None, None],
            telemetry: Telemetry::default(),
            wrong_projection: false,
        }
    }
    fn audio_projection(
        &self,
        limits: RecordingLimits,
    ) -> Result<RecordingProjection<Evidence>, BackendError> {
        let adjusted = RecordingProjection::<Evidence>::audio_limits(limits)
            .map_err(|e| BackendError::Message(e.to_string()))?;
        let required = evidence_bytes(&self.source, &self.pcm)
            .map_err(|e| BackendError::Message(e.to_string()))?;
        if required.as_u64() > adjusted.projection_bytes.as_u64() {
            return Err(BackendError::Message("synthetic audio source grant".into()));
        }
        let projection = OwnedAudioProjection::from_evidence(evidence_with_pcm(
            self.source.clone(),
            selection(),
            11,
            20,
            self.pcm.clone(),
        ));
        RecordingProjection::audio(projection, limits)
            .map_err(|e| BackendError::Message(e.to_string()))
    }
}
impl CaptureBackend for Backend {
    type Context = RecordingIntent<Evidence>;
    type Take = Take;
    type Quality = ();
    type ArmInput = ();
    type PreparedArm = Take;
    type Input = ();
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;
    fn base_bytes(&self) -> RecordingBytes {
        // Logical source pins plus pre-existing instrumentation Rc payloads.
        let telemetry = 3 * size_of::<[usize; 2]>()
            + size_of::<Cell<usize>>()
            + 2 * size_of::<Cell<[usize; 2]>>();
        RecordingBytes::new(
            u64::try_from(size_of::<Self>() + telemetry).unwrap()
                + super::super::types::pin_bytes(&self.source).unwrap()
                + InsertRecordedSampler::canonical_lease_bytes(&self.pcm)
                    .unwrap()
                    .as_u64(),
        )
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(self.states.iter().filter(|s| s.is_some()).count())
    }
    fn has_active_capture(&self) -> bool {
        self.states.contains(&Some(CaptureState::ArmedOrActive))
    }
    fn prepare_arm(
        &self,
        context: &Self::Context,
        current: &ApplicationRead,
        (): (),
    ) -> Result<Take, BackendError> {
        self.telemetry
            .prepares
            .set(self.telemetry.prepares.get() + 1);
        assert!(current.same_project_lifetime(context.base()));
        assert!(context.base().shares_lifetime(&self.source));
        let take = match context {
            RecordingIntent::Notes(_) => Take::Notes,
            RecordingIntent::Audio(_) => Take::Audio,
        };
        if self.states[take.slot()].is_some() {
            return Err(BackendError::Message(
                "synthetic source kind is retained".into(),
            ));
        }
        Ok(take)
    }
    fn arm_bytes(&self, _prepared: &Take) -> RecordingBytes {
        RecordingBytes::new(0)
    }
    fn arm(&mut self, take: Take) -> Result<Take, BackendError> {
        self.states[take.slot()] = Some(CaptureState::ArmedOrActive);
        Ok(take)
    }
    fn consume(&mut self, take: Take, (): ()) -> Result<(), BackendError> {
        self.states[take.slot()] = Some(CaptureState::Complete);
        Ok(())
    }
    fn observe(&self, take: Take) -> Result<BackendObservation<()>, BackendError> {
        let state = self.states[take.slot()]
            .ok_or_else(|| BackendError::Message("no retained synthetic source".into()))?;
        Ok(BackendObservation {
            state,
            quality: Some(()),
            sources_quiescent: state != CaptureState::ArmedOrActive,
            saturated: false,
        })
    }
    fn project(
        &mut self,
        take: Take,
        limits: RecordingLimits,
    ) -> Result<RecordingProjection<Evidence>, BackendError> {
        let mut calls = self.telemetry.projects.get();
        calls[take.slot()] += 1;
        self.telemetry.projects.set(calls);
        if matches!(
            (take, self.wrong_projection),
            (Take::Audio, false) | (Take::Notes, true)
        ) {
            return self.audio_projection(limits);
        }
        if limits.projection_notes.get() < 1
            || limits.projection_bytes.as_u64()
                < u64::try_from(size_of::<ProjectedRecordedNote>()).unwrap()
        {
            return Err(BackendError::Message("synthetic note source grant".into()));
        }
        Ok(RecordingProjection::Notes(OwnedNoteProjection {
            notes: vec![ProjectedRecordedNote {
                occurrence: RecordedOccurrence::new(
                    RecordedSourceGeneration::try_new(1).unwrap(),
                    RecordedOccurrenceOrdinal::try_new(1).unwrap(),
                ),
                start: SongTick::new(11),
                end: SongTick::new(20),
                pitch: MidiNote::new(64).unwrap(),
                velocity: NoteVelocity::new(UnitValue::MAX),
                onset_error: NativeFrameError::new(0),
                release_error: NativeFrameError::new(0),
            }],
        }))
    }
    fn reserve(
        &mut self,
        take: Take,
        expected: BackendObservation<()>,
    ) -> Result<&mut Self, BackendError> {
        assert_eq!(self.observe(take)?, expected);
        assert!(!self.has_active_capture());
        let mut calls = self.telemetry.reserves.get();
        calls[take.slot()] += 1;
        self.telemetry.reserves.set(calls);
        Ok(self)
    }
    fn discard(
        &mut self,
        take: Take,
        expected: BackendObservation<()>,
    ) -> Result<(), BackendError> {
        assert_eq!(self.observe(take)?, expected);
        self.states[take.slot()] = None;
        Ok(())
    }
}
fn notes(base: ProjectSnapshot) -> ArmContext {
    ArmContext {
        pattern: base.document().data().patterns[0].id,
        base,
        source: selection(),
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
        mode: NoteCommitMode::Overdub,
        quantization: RecordingQuantization::Off,
    }
}
fn intent(core: &ApplicationCore) -> RecordingIntent<Evidence> {
    RecordingIntent::audio(context(core, RecordingQuantization::Off))
}
fn first_intent(context: &RecordingIntent<Evidence>) -> RecordingDraft {
    context.first_draft(RecordingBytes::new(1_000_000)).unwrap()
}

#[test]
fn boxed_audio_headers_and_first_copy_are_charged_before_allocation() {
    let core = crate::authoring::operations::tests::core();
    let audio = context(&core, RecordingQuantization::Off);
    let original_arm = audio.arm_retained_bytes().unwrap().as_u64();
    let original_first = audio.first_draft_retained_bytes().unwrap().as_u64();
    let copied_metadata = audio.material().metadata_copy_bytes().unwrap().as_u64();
    let mut combined = None;
    let measured = allocation_counter::measure(|| {
        combined = Some(RecordingIntent::audio(audio));
    });
    let combined = combined.unwrap();
    assert_eq!(
        measured.bytes_total,
        u64::try_from(size_of::<AudioArmContext<Evidence>>()).unwrap()
    );
    assert_eq!(
        combined.arm_retained_bytes().unwrap().as_u64(),
        original_arm + measured.bytes_total
    );
    let first_bytes = original_first + u64::try_from(size_of::<ImportRecordedAudio>()).unwrap();
    assert_eq!(
        combined.first_draft_retained_bytes().unwrap().as_u64(),
        first_bytes
    );
    let measured = allocation_counter::measure(|| {
        assert!(
            combined
                .first_draft(RecordingBytes::new(first_bytes - 1))
                .is_err()
        );
    });
    assert_eq!(measured.count_total, 0);
    let mut draft = None;
    let measured = allocation_counter::measure(|| {
        draft = Some(
            combined
                .first_draft(RecordingBytes::new(first_bytes))
                .unwrap(),
        );
    });
    assert_eq!(
        measured.bytes_total,
        copied_metadata + u64::try_from(size_of::<ImportRecordedAudio>()).unwrap()
    );
    assert_eq!(
        RecordingIntent::<Evidence>::draft_retained_bytes(&draft.unwrap())
            .unwrap()
            .as_u64(),
        first_bytes
    );
}

#[test]
fn boxed_audio_arm_and_first_draft_refuse_one_byte_short_before_source_preflight() {
    for short in [false, true] {
        let core = crate::authoring::operations::tests::core();
        let context = intent(&core);
        let required = context.arm_retained_bytes().unwrap().as_u64()
            + context.first_draft_retained_bytes().unwrap().as_u64();
        let backend = Backend::new(core.snapshot());
        let telemetry = backend.telemetry.clone();
        let mut limits = limits();
        limits.pinned_bytes = RecordingBytes::new(required - u64::from(short));
        let mut owner =
            RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits).unwrap();
        let before = owner.charged_bytes();
        let result = owner.arm(context, ());
        if short {
            assert!(matches!(result, Err(RecordingError::Capacity(_))));
            assert_eq!(telemetry.prepares.get(), 0);
            assert_eq!(owner.charged_bytes(), before);
            assert!(owner.enumerate().unwrap().is_empty());
        } else {
            assert!(result.is_ok());
            assert_eq!(telemetry.prepares.get(), 1);
        }
    }
}

#[test]
fn projection_box_is_admitted_before_allocation_and_uses_its_actual_payload_header() {
    let core = crate::authoring::operations::tests::core();
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 11, 20));
    let required = projection.retained_bytes().unwrap().as_u64()
        + audio_projection_overhead::<Evidence>().unwrap();
    let base = core.snapshot();
    let source_pcm = pcm().into_lease();
    let mut constructed = None;
    let construction = allocation_counter::measure(|| {
        constructed = Some(evidence_with_pcm(
            base.clone(),
            selection(),
            11,
            20,
            source_pcm.clone(),
        ));
    });
    let constructed = constructed.unwrap();
    let minimum = OwnedAudioProjection::<Evidence>::minimum_retained_bytes(&base, &source_pcm)
        .unwrap()
        .as_u64();
    let view = crate::authoring::compilation::ConfirmationView::backing_bytes()
        .unwrap()
        .as_u64();
    assert!(
        constructed.retained_bytes().unwrap().as_u64() - (minimum - view)
            >= construction.bytes_total
    );
    assert!(construction.bytes_total > 0);
    let mut limits = limits();
    limits.projection_bytes = RecordingBytes::new(required - 1);
    let measured = allocation_counter::measure(|| {
        assert!(RecordingProjection::audio(projection, limits).is_err());
    });
    assert_eq!(measured.count_total, 0);
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 11, 20));
    limits.projection_bytes = RecordingBytes::new(required);
    let mut boxed = None;
    let measured = allocation_counter::measure(|| {
        boxed = Some(RecordingProjection::audio(projection, limits).unwrap());
    });
    assert!(matches!(boxed, Some(RecordingProjection::Audio(_))));
    assert_eq!(
        measured.bytes_total,
        u64::try_from(size_of::<OwnedAudioProjection<Evidence>>()).unwrap()
    );
}

#[test]
fn both_kinds_share_history_stale_refusal_successor_replay_and_row_limit() {
    use crate::authoring::operations::OperationOrigin;
    let core = crate::authoring::operations::tests::core();
    let original = core.snapshot();
    let original_notes = original.document().data().patterns[0].notes.len();
    let note_context = RecordingIntent::<Evidence>::Notes(notes(original.clone()));
    let note_draft = first_intent(&note_context);
    let audio_context = intent(&core);
    let audio_draft = first_intent(&audio_context);
    let backend = Backend::new(original.clone());
    let original_pcm = backend.pcm.clone();
    let telemetry = backend.telemetry.clone();
    let mut owner =
        RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits()).unwrap();
    let note = owner.arm(note_context, ()).unwrap();
    owner.input(note.capture(), ()).unwrap();
    let audio = owner
        .arm_with_origin(audio_context, (), OperationOrigin::External)
        .unwrap();
    owner.input(audio.capture(), ()).unwrap();
    assert_eq!(owner.enumerate().unwrap().len(), 2);
    let charged = owner.charged_bytes();
    let reply = owner.commit(&note, note_draft).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(reply.historical.origin(), OperationOrigin::Local);
    let note_binding = reply.binding.clone();
    let after_note = owner.read().snapshot().revision();
    let reply = owner.commit(&audio, audio_draft).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::None);
    assert_eq!(reply.historical.origin(), OperationOrigin::External);
    let audio_binding = reply.binding.clone();
    let Some(RecordingProjection::Audio(projection)) = reply.projection else {
        panic!("retained audio projection")
    };
    assert_eq!(projection.source_snapshot().revision(), original.revision());
    assert_eq!(projection.pcm(), &original_pcm);
    assert_eq!(owner.read().snapshot().revision(), after_note);
    assert_eq!(owner.history().len(), 1);
    assert_eq!(
        owner.read().snapshot().document().data().patterns[0]
            .notes
            .len(),
        original_notes + 1
    );
    let current = owner.read().snapshot().clone();
    let fresh = {
        let listing = owner.enumerate().unwrap();
        let row = listing
            .iter()
            .find(|r| r.capture == *audio.capture())
            .unwrap();
        let RecordingIntent::Audio(context) = row.arm else {
            panic!("audio kind")
        };
        RecordingDraft::Audio(Box::new(
            context
                .attempt(
                    current,
                    AudioDestination {
                        track: context.material().track,
                        origin: context.material().trigger.start,
                    },
                    false,
                    None,
                    RecordingBytes::new(1_000_000),
                )
                .unwrap(),
        ))
    };
    assert_eq!(
        owner.acknowledge_result(&audio_binding).unwrap(),
        AcknowledgementStatus::Acknowledged
    );
    let successor = audio.successor().unwrap();
    assert_eq!(
        owner
            .install_successor(&audio_binding, successor.clone(), fresh)
            .unwrap(),
        successor
    );
    let replay_base = owner.read().snapshot().clone();
    let replay = {
        let listing = owner.enumerate().unwrap();
        let RecordingIntent::Audio(context) = listing
            .iter()
            .find(|r| r.capture == *audio.capture())
            .unwrap()
            .arm
        else {
            panic!("audio kind")
        };
        RecordingDraft::Audio(Box::new(
            context
                .attempt(
                    replay_base,
                    AudioDestination {
                        track: context.material().track,
                        origin: context.material().trigger.start,
                    },
                    false,
                    None,
                    RecordingBytes::new(1_000_000),
                )
                .unwrap(),
        ))
    };
    owner.prepare_commit(&successor, replay).unwrap();
    let reply = owner.publish_commit(&successor).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(reply.historical.origin(), OperationOrigin::External);
    let completed = reply.binding.clone();
    let after_audio = owner.read().snapshot().revision();
    assert_ne!(after_audio, after_note);
    let replayed = owner.publish_commit(&successor).unwrap();
    assert_eq!(replayed.binding, completed);
    assert_eq!(replayed.historical.origin(), OperationOrigin::External);
    assert_eq!(owner.history()[0].origin(), OperationOrigin::Local);
    assert_eq!(owner.history()[1].origin(), OperationOrigin::External);
    assert_eq!(owner.read().snapshot().revision(), after_audio);
    assert_eq!(telemetry.projects.get(), [1, 2]);
    assert_eq!(owner.history().len(), 2);
    assert_eq!(
        owner.read().snapshot().document().data().patterns[0]
            .notes
            .len(),
        original_notes + 1
    );
    assert_eq!(owner.charged_bytes(), charged);
    assert_eq!(telemetry.reserves.get(), [1, 1]);
    assert_eq!(
        owner.result_acknowledgement(&note_binding).unwrap(),
        AcknowledgementStatus::NotAcknowledged
    );
    assert_eq!(
        owner.result_acknowledgement(&completed).unwrap(),
        AcknowledgementStatus::NotAcknowledged
    );
    let calls = telemetry.prepares.get();
    let third = RecordingIntent::Notes(notes(owner.read().snapshot().clone()));
    assert!(matches!(
        owner.arm(third, ()),
        Err(RecordingError::Capacity("retained capture rows"))
    ));
    assert_eq!(telemetry.prepares.get(), calls);
    assert_eq!(owner.enumerate().unwrap().len(), 2);
    assert_eq!(owner.history().len(), 2);
}

#[test]
fn the_other_kind_cannot_spend_one_byte_above_the_shared_aggregate_limit() {
    let core = crate::authoring::operations::tests::core();
    let note = RecordingIntent::<Evidence>::Notes(notes(core.snapshot()));
    let audio = intent(&core);
    let owner = RecordingOwner::new(
        ApplicationService::<()>::new(core),
        Backend::new(note.base().clone()),
        limits(),
    )
    .unwrap();
    let baseline = owner.charged_bytes().as_u64();
    let RecordingClose::Closed {
        application,
        backend,
    } = owner.close()
    else {
        panic!("empty owner")
    };
    let telemetry = backend.telemetry.clone();
    let mut limited = limits();
    let row_bytes = limited.projection_bytes.as_u64()
        + limited.receipt_bytes.as_u64()
        + limited.pinned_bytes.as_u64()
        + limited.preparation_bytes.as_u64();
    limited.total_bytes = RecordingBytes::new(baseline + 2 * row_bytes - 1);
    let mut owner = RecordingOwner::new(application, backend, limited).unwrap();
    let first = owner.arm(note, ()).unwrap();
    owner.input(first.capture(), ()).unwrap();
    let charged = owner.charged_bytes();
    let revision = owner.read().snapshot().revision();
    assert!(matches!(
        owner.arm(audio, ()),
        Err(RecordingError::Capacity("aggregate capture bytes"))
    ));
    assert_eq!(owner.charged_bytes(), charged);
    assert_eq!(owner.read().snapshot().revision(), revision);
    assert_eq!(owner.current_attempt(first.capture()).unwrap(), first);
    assert_eq!(owner.enumerate().unwrap().len(), 1);
    assert!(owner.history().is_empty());
    assert_eq!(telemetry.prepares.get(), 2);
    assert_eq!(telemetry.projects.get(), [0, 0]);
}

#[test]
fn wrong_draft_or_projection_kind_never_converts_or_changes_the_document() {
    for wrong_projection in [false, true] {
        let core = crate::authoring::operations::tests::core();
        let original = core.snapshot();
        let context = if wrong_projection {
            RecordingIntent::Notes(notes(original.clone()))
        } else {
            intent(&core)
        };
        let draft = if wrong_projection {
            first_intent(&context)
        } else {
            RecordingDraft::Notes(notes(original.clone()).first_draft())
        };
        let mut backend = Backend::new(original.clone());
        backend.wrong_projection = wrong_projection;
        let telemetry = backend.telemetry.clone();
        let mut owner =
            RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits()).unwrap();
        let attempt = owner.arm(context, ()).unwrap();
        owner.input(attempt.capture(), ()).unwrap();
        let reply = owner.commit(&attempt, draft).unwrap();
        assert_eq!(reply.historical.effect(), OperationEffect::None);
        assert!(reply.projection.is_none());
        assert!(
            reply
                .historical
                .diagnostics()
                .iter()
                .any(|d| d.message.contains("kind does not match"))
        );
        assert_eq!(owner.read().snapshot().revision(), original.revision());
        assert!(owner.history().is_empty());
        assert_eq!(
            telemetry.projects.get(),
            if wrong_projection { [1, 0] } else { [0, 0] }
        );
        assert_eq!(telemetry.reserves.get(), [0, 0]);
        let listing = owner.enumerate().unwrap();
        assert_eq!(listing.len(), 1);
        assert_eq!(
            matches!(listing[0].arm, RecordingIntent::Notes(_)),
            wrong_projection
        );
    }
}

#[test]
fn audio_successor_counts_old_and_new_boxed_drafts_before_replacing_custody() {
    for short in [false, true] {
        let core = crate::authoring::operations::tests::core();
        let context = intent(&core);
        let draft = first_intent(&context);
        let required = context.arm_retained_bytes().unwrap().as_u64()
            + 2 * RecordingIntent::<Evidence>::draft_retained_bytes(&draft)
                .unwrap()
                .as_u64();
        let mut backend = Backend::new(core.snapshot());
        // A wrong-kind projection obtains a truthful None receipt without
        // changing the base; both old/new audio drafts therefore pin that same
        // revision independently, with two actual boxed payload headers.
        backend.wrong_projection = true;
        let telemetry = backend.telemetry.clone();
        let mut limits = limits();
        limits.pinned_bytes = RecordingBytes::new(required - u64::from(short));
        let mut owner =
            RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits).unwrap();
        let attempt = owner.arm(context, ()).unwrap();
        owner.input(attempt.capture(), ()).unwrap();
        let reply = owner.commit(&attempt, draft).unwrap();
        assert_eq!(reply.historical.effect(), OperationEffect::None);
        let previous = reply.binding.clone();
        assert_eq!(
            owner.acknowledge_result(&previous).unwrap(),
            AcknowledgementStatus::Acknowledged
        );
        let fresh = {
            let rows = owner.enumerate().unwrap();
            first_intent(rows[0].arm)
        };
        let charged = owner.charged_bytes();
        let revision = owner.read().snapshot().revision();
        let next = attempt.successor().unwrap();
        let result = owner.install_successor(&previous, next.clone(), fresh);
        assert_eq!(owner.charged_bytes(), charged);
        assert_eq!(owner.read().snapshot().revision(), revision);
        assert!(owner.history().is_empty());
        assert_eq!(telemetry.projects.get(), [0, 1]);
        assert_eq!(telemetry.reserves.get(), [0, 0]);
        assert_eq!(
            owner.result_acknowledgement(&previous).unwrap(),
            AcknowledgementStatus::Acknowledged
        );
        if short {
            assert!(matches!(result, Err(RecordingError::Capacity(_))));
            assert_eq!(owner.current_attempt(attempt.capture()).unwrap(), attempt);
            assert_eq!(
                owner.enumerate().unwrap()[0].result_binding.as_ref(),
                Some(&previous)
            );
        } else {
            assert_eq!(result.unwrap(), next);
            assert_eq!(owner.current_attempt(attempt.capture()).unwrap(), next);
            assert!(owner.enumerate().unwrap()[0].result_binding.is_none());
        }
    }
}
