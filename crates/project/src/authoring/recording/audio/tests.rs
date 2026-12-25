//! Synthetic canonical-consumer witnesses; no native rendering qualification.
use super::super::test_support::*;
use super::*;
use crate::{assets::SourceChannelCount, authoring::operations::*, notes::TickSpan};
use perty_core::MidiNote;
#[test]
fn collapsed_closed_endpoint_preserves_whole_pcm_explicit_duration_and_residuals() {
    let mut core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let draft = first(&context);
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 30, 30));
    let asset = projection.pcm().asset();
    let edit = context.prepare_edit(&draft, &projection, limits()).unwrap();
    AudioArmContext::check_preparation(&core.snapshot(), &edit, &projection, limits()).unwrap();
    let expected_origin = draft.material.trigger.start.as_u64() + 20;
    let expected_length = draft.material.trigger.length;
    let result = core
        .execute(core.snapshot().revision().expected(), edit)
        .unwrap();
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    assert_eq!(result.created().len(), 12);
    assert_eq!(result.affected().len(), 13);
    let after = core.snapshot();
    assert_eq!(
        after
            .assets()
            .get(asset.id(), asset.encoding())
            .unwrap()
            .bytes(),
        asset.bytes()
    );
    let placement = after.document().data().placements.last().unwrap();
    let crate::timeline::Placement::Pattern(placement) = placement else {
        panic!("pattern placement")
    };
    assert_eq!(placement.start.as_u64(), expected_origin);
    assert_eq!(
        after
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == placement.pattern)
            .unwrap()
            .length,
        expected_length
    );
    assert!(placement.length_override.is_none());
    assert_eq!(
        projection.mapping().onset_error(),
        NativeFrameError::new(-2)
    );
    assert_eq!(projection.mapping().end_error(), NativeFrameError::new(3));
}
#[test]
fn projection_capacity_refuses_before_metadata_copy_and_accepts_exact_peak() {
    let core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let draft = first(&context);
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 11, 20));
    let required = projection.retained_bytes().unwrap().as_u64()
        + InsertRecordedSampler::preparation_bytes_for_copy(projection.pcm(), &draft.material)
            .unwrap()
            .as_u64();
    let mut limits = limits();
    limits.projection_bytes = RecordingBytes::new(required - 1);
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            context.prepare_edit(&draft, &projection, limits),
            Err(RecordingError::AudioMaterial(
                RecordedAudioMaterialError::Capacity { .. }
            ))
        ));
    });
    assert_eq!(measured.count_total, 0);
    limits.projection_bytes = RecordingBytes::new(required);
    let edit = context.prepare_edit(&draft, &projection, limits).unwrap();
    AudioArmContext::check_preparation(&core.snapshot(), &edit, &projection, limits).unwrap();
}
#[test]
fn omitting_exactly_the_confirmation_view_fails_the_common_evidence_floor() {
    let core = crate::authoring::operations::tests::core();
    let mut evidence = evidence(core.snapshot(), selection(), 11, 20);
    let full =
        OwnedAudioProjection::<Evidence>::minimum_retained_bytes(&evidence.source, &evidence.pcm)
            .unwrap();
    let view = crate::authoring::compilation::ConfirmationView::backing_bytes().unwrap();
    evidence.declared = Some(RecordingBytes::new(full.as_u64() - view.as_u64()));
    let refused = OwnedAudioProjection::from_evidence(evidence);
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            refused.retained_bytes(),
            Err(RecordingError::Capacity("audio evidence minimum retention"))
        ));
    });
    assert_eq!(measured.count_total, 0);
    let accepted = OwnedAudioProjection::from_evidence(evidence_with_pcm(
        core.snapshot(),
        selection(),
        11,
        20,
        refused.pcm().clone(),
    ));
    assert_eq!(accepted.retained_bytes().unwrap(), full);
}

#[test]
fn evidence_minimum_and_foreign_source_shape_window_and_revision_are_checked() {
    let mut core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let draft = first(&context);
    let original = core.snapshot();
    let pattern = &original.document().data().patterns[0];
    assert_eq!(
        core.execute(
            original.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.notes[0].id,
                pitch: MidiNote::new(62).unwrap(),
            })
        )
        .unwrap()
        .effect(),
        OperationEffect::Complete
    );
    for case in 0..7 {
        let mut bad = evidence(original.clone(), selection(), 11, 20);
        match case {
            0 => bad.source = crate::authoring::operations::tests::core().snapshot(),
            1 => bad.declared = Some(RecordingBytes::new(0)),
            2 => bad.selection = SourceInterval::new(SongTick::new(0), SongTick::new(30)).unwrap(),
            3 => bad.mapping.last = RecordedNominalFrame::new(109),
            4 => {
                bad.format = PcmShape::new(
                    bad.format.rate(),
                    SourceChannelCount::try_from(1).unwrap(),
                    bad.format.frames(),
                )
            }
            5 => bad.mapping.end = SongTick::new(31),
            _ => bad.source = core.snapshot(),
        }
        let bad = OwnedAudioProjection::from_evidence(bad);
        let measured = allocation_counter::measure(|| {
            assert!(context.prepare_edit(&draft, &bad, limits()).is_err());
        });
        assert_eq!(measured.count_total, 0);
    }
}
#[test]
fn quantization_ties_down_once_and_refuses_outside_closed_selection() {
    let mut core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Grid(TickSpan::new(20)));
    let draft = first(&context);
    // 30 ties down to 20. The start is mapped relative to selection start 10.
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 30, 30));
    let edit = context.prepare_edit(&draft, &projection, limits()).unwrap();
    let [ProjectOperation::InsertRecordedSampler(request)] = edit.operations() else {
        panic!("audio edit")
    };
    assert_eq!(request.pcm(), projection.pcm());
    assert_eq!(
        core.execute(core.snapshot().revision().expected(), edit)
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let after = core.snapshot();
    let crate::timeline::Placement::Pattern(placement) =
        after.document().data().placements.last().unwrap()
    else {
        panic!("pattern placement")
    };
    assert_eq!(
        placement.start.as_u64(),
        draft.material.trigger.start.as_u64() + 10
    );
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 10, 30));
    assert!(context.prepare_edit(&draft, &projection, limits()).is_err());
}
#[test]
fn attempt_copy_budget_and_successor_settings_are_checked_without_implicit_changes() {
    let core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let required = super::super::types::retained_pin_bytes(&core.snapshot()).unwrap()
        + u64::try_from(size_of::<ImportRecordedAudio>()).unwrap()
        + context.material.metadata_copy_bytes().unwrap().as_u64();
    let measured = allocation_counter::measure(|| {
        assert!(
            context
                .first_draft(RecordingBytes::new(required - 1))
                .is_err()
        );
    });
    assert_eq!(measured.count_total, 0);
    let mut first = context.first_draft(RecordingBytes::new(required)).unwrap();
    context.validate_draft(&first, true).unwrap();
    first.material.sample.description.push_str(" changed");
    assert!(context.validate_draft(&first, false).is_err());
    let mut successor = context
        .attempt(
            core.snapshot(),
            AudioDestination {
                track: context.material.track,
                origin: SongTick::new(500),
            },
            true,
            None,
            RecordingBytes::new(required),
        )
        .unwrap();
    assert!(context.validate_draft(&successor, true).is_err());
    context.validate_draft(&successor, false).unwrap();
    successor.material.trigger.start = SongTick::new(u64::MAX);
    assert!(context.validate_draft(&successor, false).is_err());
}
#[test]
fn candidate_and_receipt_preconstruction_bounds_cover_actual_retention() {
    let mut core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 11, 20));
    let edit = context
        .prepare_edit(&first(&context), &projection, limits())
        .unwrap();
    let [ProjectOperation::InsertRecordedSampler(request)] = edit.operations() else {
        panic!("audio edit")
    };
    let growth = u64::try_from(
        request
            .candidate_growth_bound(PreparationByteCount::new(1_000_000))
            .unwrap()
            .get(),
    )
    .unwrap();
    let (preparation, receipt) = candidate_bound(&core.snapshot(), request.pcm(), growth).unwrap();
    let mut limits = limits();
    limits.preparation_bytes = RecordingBytes::new(preparation - 1);
    assert!(
        AudioArmContext::check_preparation(&core.snapshot(), &edit, &projection, limits).is_err()
    );
    limits.preparation_bytes = RecordingBytes::new(preparation);
    limits.receipt_bytes = RecordingBytes::new(receipt - 1);
    assert!(
        AudioArmContext::check_preparation(&core.snapshot(), &edit, &projection, limits).is_err()
    );
    limits.receipt_bytes = RecordingBytes::new(receipt);
    AudioArmContext::check_preparation(&core.snapshot(), &edit, &projection, limits).unwrap();
    let prepared = core
        .prepare(core.snapshot().revision().expected(), edit)
        .unwrap();
    assert!(prepared.changes_document());
    assert!(prepared.retained_bytes().unwrap() <= preparation);
    assert!(prepared.receipt_bytes().unwrap() <= receipt);
    assert_eq!(core.history().len(), 0);
}

#[test]
fn positive_pcm_window_and_mapped_destination_overflow_are_checked() {
    let frame = RecordedNominalFrame::new(1);
    assert!(
        RecordedPcmMapping::new(
            frame,
            frame,
            SongTick::new(0),
            SongTick::new(0),
            NativeFrameError::new(0),
            NativeFrameError::new(0)
        )
        .is_err()
    );
    assert!(
        RecordedPcmMapping::new(
            frame,
            RecordedNominalFrame::new(2),
            SongTick::new(2),
            SongTick::new(1),
            NativeFrameError::new(0),
            NativeFrameError::new(0)
        )
        .is_err()
    );
    let core = crate::authoring::operations::tests::core();
    let mut material = draft(&core);
    material.trigger.start = SongTick::new(u64::MAX - material.trigger.length.as_u64());
    let context = AudioArmContext::<Evidence>::new(
        core.snapshot(),
        selection(),
        RecordingQuantization::Off,
        material,
    )
    .unwrap();
    let draft = first(&context);
    let projection =
        OwnedAudioProjection::from_evidence(evidence(core.snapshot(), selection(), 11, 20));
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            context.prepare_edit(&draft, &projection, limits()),
            Err(RecordingError::Capacity(_))
        ));
    });
    assert_eq!(measured.count_total, 0);
}

#[test]
fn same_lifetime_transport_relabel_is_refused_even_with_matching_confirmation() {
    use crate::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
    let core = crate::authoring::operations::tests::core();
    let base = core.snapshot();
    let mut revisions = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(base.document().candidate(), base.assets().clone())
        .unwrap();
    let original = revisions.snapshot();
    let context = AudioArmContext::<Evidence>::new(
        original.clone(),
        selection(),
        RecordingQuantization::Off,
        draft(&core),
    )
    .unwrap();
    let mut changed = original.document().candidate();
    changed.transport.default_tempo = crate::transport::TempoBpm::try_from(123.0).unwrap();
    let prepared = revisions
        .prepare(
            original.revision().expected(),
            changed,
            original.assets().clone(),
        )
        .unwrap();
    let _publication = revisions.commit(prepared).unwrap();
    let changed = revisions.snapshot();
    assert!(changed.shares_lifetime(&original));
    assert_ne!(
        changed.document().data().transport,
        original.document().data().transport
    );
    let projection = OwnedAudioProjection::from_evidence(evidence(changed, selection(), 11, 20));
    assert_eq!(
        projection.confirmation().revision(),
        projection.source_snapshot().revision()
    );
    let draft = first(&context);
    let measured = allocation_counter::measure(|| {
        assert!(context.prepare_edit(&draft, &projection, limits()).is_err());
    });
    assert_eq!(measured.count_total, 0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LateFault {
    None,
    Reserve,
    Active,
    Quality,
}
struct AudioBackend {
    fault: LateFault,
    base: ProjectSnapshot,
    pcm: CanonicalAssetLease,
    state: Option<super::super::CaptureState>,
    project_calls: usize,
    reserve_calls: std::rc::Rc<std::cell::Cell<usize>>,
}
impl super::super::CaptureBackend for AudioBackend {
    type Context = AudioArmContext<Evidence>;
    type Take = ();
    type Quality = u64;
    type ArmInput = ();
    type PreparedArm = ();
    type Input = ();
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;
    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(
            u64::try_from(size_of::<Self>() + size_of::<[usize; 3]>()).unwrap()
                + super::super::types::pin_bytes(&self.base).unwrap()
                + InsertRecordedSampler::canonical_lease_bytes(&self.pcm)
                    .unwrap()
                    .as_u64(),
        )
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(usize::from(self.state.is_some()))
    }
    fn has_active_capture(&self) -> bool {
        self.state == Some(super::super::CaptureState::ArmedOrActive)
            || (self.project_calls != 0 && self.fault == LateFault::Active)
    }
    fn prepare_arm(
        &self,
        context: &Self::Context,
        current: &crate::authoring::application::ApplicationRead,
        (): (),
    ) -> Result<(), BackendError> {
        assert!(current.same_project_lifetime(context.base()));
        assert!(context.base().shares_lifetime(&self.base));
        Ok(())
    }
    fn arm_bytes(&self, (): &()) -> RecordingBytes {
        RecordingBytes::new(0)
    }
    fn arm(&mut self, (): ()) -> Result<(), BackendError> {
        self.state = Some(super::super::CaptureState::ArmedOrActive);
        Ok(())
    }
    fn consume(&mut self, (): (), (): ()) -> Result<(), BackendError> {
        self.state = Some(super::super::CaptureState::Complete);
        Ok(())
    }
    fn observe(&self, (): ()) -> Result<super::super::BackendObservation<u64>, BackendError> {
        Ok(super::super::BackendObservation {
            state: self
                .state
                .ok_or_else(|| BackendError::Message("no synthetic audio".into()))?,
            quality: Some(
                if self.project_calls != 0 && self.fault == LateFault::Quality {
                    2
                } else {
                    1
                },
            ),
            sources_quiescent: !self.has_active_capture(),
            saturated: false,
        })
    }
    fn project(
        &mut self,
        (): (),
        limits: RecordingLimits,
    ) -> Result<OwnedAudioProjection<Evidence>, BackendError> {
        let required = evidence_bytes(&self.base, &self.pcm)
            .map_err(|e| BackendError::Message(e.to_string()))?;
        if required.as_u64() > limits.projection_bytes.as_u64() {
            return Err(BackendError::Message(
                "synthetic audio evidence capacity".into(),
            ));
        }
        self.project_calls += 1;
        Ok(OwnedAudioProjection::from_evidence(evidence_with_pcm(
            self.base.clone(),
            selection(),
            11,
            20,
            self.pcm.clone(),
        )))
    }
    fn reserve(
        &mut self,
        (): (),
        expected: super::super::BackendObservation<u64>,
    ) -> Result<&mut Self, BackendError> {
        assert_eq!(self.observe(())?, expected);
        assert!(!self.has_active_capture());
        self.reserve_calls.set(self.reserve_calls.get() + 1);
        if self.fault == LateFault::Reserve {
            return Err(BackendError::Message(
                "synthetic late reserve refusal".into(),
            ));
        }
        Ok(self)
    }
    fn discard(
        &mut self,
        (): (),
        expected: super::super::BackendObservation<u64>,
    ) -> Result<(), BackendError> {
        assert_eq!(self.observe(())?, expected);
        self.state = None;
        Ok(())
    }
}
#[test]
fn audio_owner_uses_shared_preparation_source_loan_and_historical_replay() {
    use crate::authoring::{application::ApplicationService, recording::RecordingOwner};
    let core = crate::authoring::operations::tests::core();
    let context = context(&core, RecordingQuantization::Off);
    let first = first(&context);
    let replay = context.first_draft(RecordingBytes::new(1_000_000)).unwrap();
    let base = core.snapshot();
    let reserve_calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let backend = AudioBackend {
        fault: LateFault::None,
        base: base.clone(),
        pcm: pcm().into_lease(),
        state: None,
        project_calls: 0,
        reserve_calls: reserve_calls.clone(),
    };
    let mut owner =
        RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits()).unwrap();
    let attempt = owner
        .arm_with_origin(
            context,
            (),
            crate::authoring::operations::OperationOrigin::External,
        )
        .unwrap();
    owner.input(attempt.capture(), ()).unwrap();
    owner.prepare_commit(&attempt, first).unwrap();
    assert_eq!(owner.read().snapshot().revision(), base.revision());
    let reply = owner.publish_commit(&attempt).unwrap();
    assert_eq!(reply.historical.effect(), OperationEffect::Complete);
    assert_eq!(
        reply.historical.origin(),
        crate::authoring::operations::OperationOrigin::External
    );
    assert!(reply.projection.is_some());
    let binding = reply.binding.clone();
    let published = owner.read().snapshot().revision();
    assert_ne!(published, base.revision());
    let reply = owner.commit(&attempt, replay).unwrap();
    assert_eq!(reply.binding, binding);
    assert_eq!(
        reply.historical.origin(),
        crate::authoring::operations::OperationOrigin::External
    );
    assert_eq!(
        owner.history()[0].origin(),
        crate::authoring::operations::OperationOrigin::External
    );
    assert_eq!(owner.read().snapshot().revision(), published);
    assert_eq!(owner.history().len(), 1);
    let crate::authoring::recording::RecordingClose::Retained(owner) = owner.close() else {
        panic!("unacknowledged audio must stay retained")
    };
    assert_eq!(reserve_calls.get(), 1);
    assert_eq!(owner.history().len(), 1);
}

#[test]
fn external_recording_origin_survives_late_source_and_quality_refusals() {
    use crate::authoring::{
        application::ApplicationService, operations::OperationOrigin, recording::RecordingOwner,
    };
    for fault in [LateFault::Reserve, LateFault::Active, LateFault::Quality] {
        let core = crate::authoring::operations::tests::core();
        let context = context(&core, RecordingQuantization::Off);
        let draft = first(&context);
        let base = core.snapshot();
        let reserve_calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let backend = AudioBackend {
            fault,
            base: base.clone(),
            pcm: pcm().into_lease(),
            state: None,
            project_calls: 0,
            reserve_calls: reserve_calls.clone(),
        };
        let mut owner =
            RecordingOwner::new(ApplicationService::<()>::new(core), backend, limits()).unwrap();
        let attempt = owner
            .arm_with_origin(context, (), OperationOrigin::External)
            .unwrap();
        owner.input(attempt.capture(), ()).unwrap();
        owner.prepare_commit(&attempt, draft).unwrap();
        let reply = owner.publish_commit(&attempt).unwrap();
        assert_eq!(reply.historical.origin(), OperationOrigin::External);
        assert_eq!(reply.historical.effect(), OperationEffect::None);
        assert!(!reply.historical.diagnostics().is_empty());
        let id = reply.historical.id();
        assert_eq!(owner.read().snapshot().revision(), base.revision());
        assert!(owner.history().is_empty());
        let replay = owner.publish_commit(&attempt).unwrap();
        assert_eq!(replay.historical.id(), id);
        assert_eq!(replay.historical.origin(), OperationOrigin::External);
        assert_eq!(
            reserve_calls.get(),
            usize::from(fault == LateFault::Reserve)
        );
    }
}
