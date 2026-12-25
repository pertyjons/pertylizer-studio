//! Refused edits leave every state unchanged.
use super::*;

#[test]
fn invalid_last_item_rolls_back_content_history_and_ids_and_retry_reuses_only_uncommitted_ids() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    // Both fresh track and placement IDs are staged before the final timeline
    // validation rejects an overflowing end, after the parameter edit too.
    let mut invalid = placement(&before, TrackTarget::CreatedBy(OperationPosition::new(0)));
    if let ProjectOperation::PlaceClip(draft) = &mut invalid {
        draft.start = SongTick::new(u64::MAX);
    }
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![create_track(), level(&before, node, 0.5), invalid]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert!(core.history().is_empty());
    let retry = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(retry.id().ordinal().as_u64(), 2);
    assert_eq!(
        retry.created()[0].ordinal().as_u64(),
        before.document().data().allocation.high_water().as_u64() + 1
    );
}

#[test]
fn stale_and_foreign_preconditions_report_actual_revision_without_publication() {
    let (mut core, node, _) = core(limits());
    let initial = core.snapshot();
    let committed = core
        .execute(
            initial.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(committed.effect(), OperationEffect::Complete);
    let current = core.snapshot();
    let stale = core
        .execute(
            initial.revision().expected(),
            AtomicEdit::single(level(&initial, node, 0.5)),
        )
        .unwrap();
    assert_unchanged(&core, &current, &stale);
    assert_eq!(stale.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    let (other, _, _) = self::core(limits());
    let foreign = core
        .execute(
            other.snapshot().revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_unchanged(&core, &current, &foreign);
    assert_eq!(
        foreign.diagnostics()[0].code,
        DiagnosticCode::ForeignInstance
    );
    assert_eq!(core.history().len(), 1);
}

#[test]
fn missing_wrong_owner_wrong_parameter_and_bad_local_dependencies_refuse() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let graph = before.document().data().master.effects.id;
    let mut missing = level(&before, NodeId::try_from(1_000_000).unwrap(), 0.5);
    let bad = [
        missing.clone(),
        {
            if let ProjectOperation::SetParameterBase { graph, .. } = &mut missing {
                *graph = GraphId::try_from(999_999).unwrap();
            }
            missing
        },
        ProjectOperation::SetParameterBase {
            graph,
            node,
            value: ParameterBaseValue::OscillatorFrequency(
                perty_project::values::Frequency::try_from(perty_core::Hertz::A4).unwrap(),
            ),
        },
        placement(&before, TrackTarget::CreatedBy(OperationPosition::new(1))),
    ];
    for (index, operation) in bad.into_iter().enumerate() {
        let result = core
            .execute(
                before.revision().expected(),
                AtomicEdit::new(vec![create_track(), operation]),
            )
            .unwrap();
        assert_unchanged(&core, &before, &result);
        assert_eq!(
            result.diagnostics()[0].path,
            match index {
                0 =>
                    DiagnosticPath::Entity(EntityIdentity::of(NodeId::try_from(1_000_000).unwrap())),
                1 =>
                    DiagnosticPath::Entity(EntityIdentity::of(GraphId::try_from(999_999).unwrap())),
                _ => DiagnosticPath::Operation(OperationPosition::new(1)),
            }
        );
        assert_eq!(
            result.diagnostics()[0].code,
            if index < 2 {
                DiagnosticCode::ReferenceMissing
            } else {
                DiagnosticCode::InvalidOperation
            }
        );
    }
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                level(&before, node, 0.5),
                placement(&before, TrackTarget::CreatedBy(OperationPosition::new(0))),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert!(core.history().is_empty());
}

#[test]
fn logical_limits_and_domain_id_exhaustion_leave_everything_unpublished() {
    let (mut core, _, _) = core(ApplicationLimits {
        operations: OperationCount::new(0),
        ..limits()
    });
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    let (mut candidate, assets, _, _) = fixture();
    candidate.allocation = serde_json::from_value(serde_json::json!({
        "namespace": candidate.allocation.namespace(), "high_water": u64::MAX.to_string()
    }))
    .unwrap();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry.open(candidate, assets).unwrap();
    let mut exhausted = ApplicationCore::new(owner, limits()).unwrap();
    let before = exhausted.snapshot();
    let result = exhausted
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_unchanged(&exhausted, &before, &result);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::CounterExhausted
    );
    assert!(exhausted.history().is_empty());
}

#[test]
fn initial_and_candidate_document_byte_limits_refuse_without_consuming_domain_ids() {
    let (candidate, assets, _, _) = fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(3));
    let owner = registry.open(candidate.clone(), assets.clone()).unwrap();
    assert!(matches!(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                document_bytes: DocumentByteCount::new(0),
                ..limits()
            }
        ),
        Err(OperationAdmissionError::InitialDocumentLimit)
    ));
    let owner = registry.open(candidate, assets).unwrap();
    let bytes = serde_json::to_vec(owner.snapshot().document())
        .unwrap()
        .len();
    let mut core = ApplicationCore::new(
        owner,
        ApplicationLimits {
            document_bytes: DocumentByteCount::new(bytes),
            ..limits()
        },
    )
    .unwrap();
    let before = core.snapshot();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(refused.diagnostics()[0].path, DiagnosticPath::Candidate);
    assert!(core.history().is_empty());
}

#[test]
fn a_reopened_identical_document_has_foreign_preconditions_and_separate_operation_ids() {
    let (mut first, _, _) = core(limits());
    let captured = first.snapshot();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open(captured.document().candidate(), captured.assets().clone())
        .unwrap();
    let mut reopened = ApplicationCore::new(owner, limits()).unwrap();
    let foreign = reopened
        .execute(
            captured.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(foreign.effect(), OperationEffect::None);
    assert_eq!(
        foreign.diagnostics()[0].code,
        DiagnosticCode::ForeignInstance
    );
    let one = first
        .execute(
            captured.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    let two = reopened
        .execute(
            reopened.snapshot().revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(one.effect(), OperationEffect::Complete);
    assert_eq!(two.effect(), OperationEffect::Complete);
    assert_eq!(first.snapshot().document(), reopened.snapshot().document());
    assert_eq!(one.created(), two.created());
    assert_eq!(one.affected(), two.affected());
    assert_eq!(one.diagnostics(), two.diagnostics());
    assert_ne!(one.id().instance(), two.id().instance());
}

#[test]
fn final_candidate_validation_rejects_missing_source_extra_binding_and_end_overflow() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let track = TrackTarget::Existing(before.document().data().tracks[0].id());
    let mut missing = placement(&before, track);
    let mut overflow = placement(&before, track);
    let mut unexpected_binding = placement(&before, track);
    if let ProjectOperation::PlaceClip(draft) = &mut missing {
        draft.source = ClipSource::Automation(ClipId::try_from(1_000_000).unwrap());
    }
    if let ProjectOperation::PlaceClip(draft) = &mut overflow {
        draft.start = SongTick::new(u64::MAX);
    }
    if let ProjectOperation::PlaceClip(draft) = &mut unexpected_binding {
        draft
            .node_bindings
            .push(perty_project::timeline::NodeBinding {
                slot: NodeBindingSlotId::try_from(1_000_000).unwrap(),
                node: Some(node),
            });
    }
    for operation in [missing, overflow, unexpected_binding] {
        let result = core
            .execute(
                before.revision().expected(),
                AtomicEdit::new(vec![create_track(), operation]),
            )
            .unwrap();
        assert_unchanged(&core, &before, &result);
        assert!(!result.diagnostics().is_empty());
        assert!(core.history().is_empty());
    }
}

#[test]
fn guessed_new_track_id_cannot_bypass_the_compound_creation_reference() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let guessed =
        TrackId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                placement(&before, TrackTarget::Existing(guessed)),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(guessed))
    );
    assert!(core.history().is_empty());
    let retry = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                placement(&before, TrackTarget::CreatedBy(OperationPosition::new(0))),
            ]),
        )
        .unwrap();
    assert_eq!(retry.effect(), OperationEffect::Complete);
    assert_eq!(retry.created()[0], EntityIdentity::of(guessed));
    assert_eq!(core.history().len(), 1);
}

#[test]
fn forward_creation_reference_refuses_before_allocating_any_domain_id() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                placement(&before, TrackTarget::CreatedBy(OperationPosition::new(1))),
                create_track(),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Operation(OperationPosition::new(0))
    );
    assert!(core.history().is_empty());
}

#[test]
fn unavailable_send_and_pattern_track_roles_report_missing_qualified_targets() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let master = before.document().data().master.id;
    let mut send_to_master = create_track();
    if let ProjectOperation::CreateTrack(CreateTrack::Instrument { sends, .. }) =
        &mut send_to_master
    {
        sends.push(perty_project::document::TrackSendBinding {
            target: master,
            level: UnitValue::try_from(0.5).unwrap(),
            pre_fader: false,
            enabled: true,
        });
    }
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(send_to_master),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(master))
    );
    assert!(core.history().is_empty());
    let create_automation = ProjectOperation::CreateTrack(CreateTrack::Automation {
        metadata: metadata(),
        enabled: true,
        target: None,
    });
    let prospective =
        TrackId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_automation.clone(),
                placement(&before, TrackTarget::CreatedBy(OperationPosition::new(0))),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(prospective))
    );
    assert!(core.history().is_empty());
    let created = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(create_automation),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    assert_eq!(created.created(), &[EntityIdentity::of(prospective)]);
    let current = core.snapshot();
    let refused = core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(placement(&current, TrackTarget::Existing(prospective))),
        )
        .unwrap();
    assert_unchanged(&core, &current, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(prospective))
    );
    assert_eq!(core.history().len(), 1);
}
