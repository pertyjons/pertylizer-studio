//! Effect grants and nested operations.
use super::*;

#[test]
fn mcp_inv_002_route_effect_separation_nested_classification_asset_refusal_revocation_and_batches()
{
    let (service, pattern_id, instrument_id) = open_reference_service();
    // Default headless host is ReadOnly: even full grants cannot mutate without qualified custody.
    let mut readonly_host =
        LocalServiceHost::try_new(service, HostDeliveryLimits::default()).unwrap();
    let ro_session = readonly_host.attach(full_test_grants()).unwrap();
    let rev0 = readonly_host
        .owner()
        .read()
        .snapshot()
        .revision()
        .expected();
    let SubmitOutcome::Admitted { request_id } = readonly_host
        .submit(
            ro_session,
            ServiceRequest::ExecuteEdit {
                expected: rev0,
                operation: note_op(pattern_id, 0, 60),
            },
        )
        .unwrap()
    else {
        panic!("expected admitted");
    };
    assert_eq!(readonly_host.dispatch_next().unwrap(), Some(request_id));
    let reply = deliver_next(&mut readonly_host, ro_session, 0);
    assert_eq!(reply.outcome, Err(ServiceError::HeadlessMutationsDisabled));
    assert!(readonly_host.owner().history().is_empty());

    // Qualified mutable host: batch_edit WITHOUT direct_edit must be DENIED (`MCP-INV-002`).
    let (service, pattern_id, _) = open_reference_service();
    let mut no_direct_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let batch_only_grants = ServiceGrants {
        routes: RouteGrants {
            batch_edit: true,
            ..RouteGrants::NONE
        },
        effects: EffectGrants {
            edit_notes: true,
            ..EffectGrants::NONE
        },
    };
    let s_batch_only = no_direct_host.attach(batch_only_grants).unwrap();
    let rev = no_direct_host
        .owner()
        .read()
        .snapshot()
        .revision()
        .expected();
    let _ = no_direct_host
        .submit(
            s_batch_only,
            ServiceRequest::ExecuteBatch {
                expected: rev,
                operations: vec![note_op(pattern_id, 0, 60)],
            },
        )
        .unwrap();
    no_direct_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut no_direct_host, s_batch_only, 0).outcome,
        Err(ServiceError::Denied(_))
    ));
    assert!(no_direct_host.owner().history().is_empty());

    // Nested compound classification:
    // - edit_arrangement alone CANNOT DeleteEntity::Instrument
    // - edit_instruments alone CANNOT MusicalEdit::ReplaceNote
    // - full grants CANNOT ImportPcmSample (asset transfer disabled under MCP-INV-003)
    let (service, pattern_id, _) = open_reference_service();
    let existing_note_id = service.read().snapshot().document().data().patterns[0].notes[0].id;
    let mut nested_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let arr_and_inst_grants = ServiceGrants {
        routes: RouteGrants {
            direct_edit: true,
            ..RouteGrants::NONE
        },
        effects: EffectGrants {
            edit_arrangement: true,
            ..EffectGrants::NONE
        },
    };
    let s_nested = nested_host.attach(arr_and_inst_grants).unwrap();
    let rev = nested_host.owner().read().snapshot().revision().expected();
    let _ = nested_host
        .submit(
            s_nested,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: ProjectOperation::Delete(DeleteEntity::Instrument(instrument_id)),
            },
        )
        .unwrap();
    nested_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut nested_host, s_nested, 0).outcome,
        Err(ServiceError::Denied(_))
    ));

    let (service, _, _) = open_reference_service();
    let mut inst_only_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let s_inst = inst_only_host
        .attach(ServiceGrants {
            routes: RouteGrants {
                direct_edit: true,
                ..RouteGrants::NONE
            },
            effects: EffectGrants {
                edit_instruments: true,
                ..EffectGrants::NONE
            },
        })
        .unwrap();
    let rev = inst_only_host
        .owner()
        .read()
        .snapshot()
        .revision()
        .expected();
    let _ = inst_only_host
        .submit(
            s_inst,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: ProjectOperation::Musical(MusicalEdit::ReplaceNote {
                    pattern: PatternTarget::Existing(pattern_id),
                    note: existing_note_id,
                    draft: NoteDraft {
                        start: ClipTick::new(0),
                        duration: Some(TickSpan::new(120)),
                        pitch: MidiNote::new(65).unwrap(),
                        velocity: NoteVelocity::new(UnitValue::try_from(0.8).unwrap()),
                        legato: false,
                        glide: None,
                        expression: None,
                        ornament: None,
                        note_graph: None,
                    },
                }),
            },
        )
        .unwrap();
    inst_only_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut inst_only_host, s_inst, 0).outcome,
        Err(ServiceError::Denied(_))
    ));

    // Asset transfer / sample asset mutation refused even with full grants!
    let (service, _, _) = open_reference_service();
    let mut asset_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let s_asset = asset_host.attach(full_test_grants()).unwrap();
    let rev = asset_host.owner().read().snapshot().revision().expected();
    let _ = asset_host
        .submit(
            s_asset,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: ProjectOperation::Delete(DeleteEntity::Sample(
                    SampleId::try_from(1u64).unwrap(),
                )),
            },
        )
        .unwrap();
    asset_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut asset_host, s_asset, 0).outcome,
        Err(ServiceError::UnsupportedOperation(_))
    ));

    // Grant revocation AFTER admission blocks execution before owner commit!
    let (service, pattern_id, _) = open_reference_service();
    let mut rev_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let s_rev = rev_host.attach(full_test_grants()).unwrap();
    let rev = rev_host.owner().read().snapshot().revision().expected();
    let SubmitOutcome::Admitted { request_id: r_edit } = rev_host
        .submit(
            s_rev,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: note_op(pattern_id, 0, 64),
            },
        )
        .unwrap()
    else {
        panic!("expected admitted");
    };
    rev_host
        .revoke_grants(ServiceGrants::READ_ONLY_INSPECTION)
        .unwrap();
    assert_eq!(rev_host.dispatch_next().unwrap(), Some(r_edit));
    let reply = deliver_next(&mut rev_host, s_rev, 0);
    assert!(matches!(reply.outcome, Err(ServiceError::Denied(_))));
    assert!(!reply.committed);
    assert!(rev_host.owner().history().is_empty());

    // Atomic batch: forbidden member, invalid member (missing note ID), stale revision,
    // and >32 members all reject atomically with ZERO history change; valid batch + Undo/Redo work.
    let (service, pattern_id, _) = open_reference_service();
    let mut batch_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let batch_grants = ServiceGrants {
        routes: RouteGrants {
            batch_edit: true,
            direct_edit: true,
            ..RouteGrants::READ_ONLY
        },
        effects: EffectGrants {
            edit_notes: true,
            undo_redo: true,
            ..EffectGrants::NONE
        },
    };
    let b_session = batch_host.attach(batch_grants).unwrap();
    let rev = batch_host.owner().read().snapshot().revision().expected();

    // Forbidden member (CreatePattern without edit_patterns).
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::ExecuteBatch {
                expected: rev,
                operations: vec![
                    note_op(pattern_id, 0, 60),
                    ProjectOperation::CreatePattern(PatternDraft {
                        name: "Unpermitted".into(),
                        description: String::new(),
                        length: ClipLength::try_from(480).unwrap(),
                        notes: Vec::new(),
                        note_graph: None,
                    }),
                ],
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut batch_host, b_session, 0).outcome,
        Err(ServiceError::Denied(_))
    ));
    assert!(batch_host.owner().history().is_empty());

    // Invalid member (unknown NoteId) rejects entire batch atomically with zero history change!
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::ExecuteBatch {
                expected: rev,
                operations: vec![
                    note_op(pattern_id, 0, 60),
                    ProjectOperation::SetNotePitch {
                        pattern: pattern_id,
                        note: NoteId::try_from(999_999u64).unwrap(),
                        pitch: MidiNote::new(64).unwrap(),
                    },
                ],
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut batch_host, b_session, 0).outcome,
        Err(ServiceError::Execution(_))
    ));
    assert!(batch_host.owner().history().is_empty());

    // >32 members refused.
    let too_many: Vec<_> = (0u64..=u64::try_from(MAX_BATCH_OPERATIONS).unwrap())
        .map(|i| note_op(pattern_id, i * 10, 60))
        .collect();
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::ExecuteBatch {
                expected: rev,
                operations: too_many,
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut batch_host, b_session, 0).outcome,
        Err(ServiceError::InvalidRequest(_))
    ));

    // Valid 2-member batch commits atomically with OperationOrigin::External, and a queued
    // stale edit at the old revision fails StaleRevision without mutating history.
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::ExecuteBatch {
                expected: rev,
                operations: vec![note_op(pattern_id, 0, 60), note_op(pattern_id, 120, 64)],
            },
        )
        .unwrap();
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::ExecuteBatch {
                expected: rev, // will be stale once first batch commits!
                operations: vec![note_op(pattern_id, 240, 67)],
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    let ok_reply = deliver_next(&mut batch_host, b_session, 0);
    assert!(ok_reply.committed);
    let ServiceResponse::Edited(receipt) = ok_reply.outcome.unwrap() else {
        panic!("expected Edited receipt");
    };
    assert_eq!(receipt.operations_applied.get(), 2);
    assert_eq!(
        batch_host.owner().history()[0].origin(),
        OperationOrigin::External
    );

    batch_host.dispatch_next().unwrap();
    let stale_reply = deliver_next(&mut batch_host, b_session, 0);
    assert!(!stale_reply.committed);
    assert!(matches!(
        stale_reply.outcome,
        Err(ServiceError::StaleRevision { .. })
    ));
    assert_eq!(batch_host.owner().history().len(), 1);

    // Undo then Redo at exact revisions.
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::Undo {
                expected: receipt.after.expected(),
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    let ServiceResponse::Edited(undo_receipt) =
        deliver_next(&mut batch_host, b_session, 0).outcome.unwrap()
    else {
        panic!("expected Edited receipt");
    };
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::Redo {
                expected: undo_receipt.after.expected(),
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    assert!(deliver_next(&mut batch_host, b_session, 0).outcome.is_ok());
    // Undo refuses reverting a local GUI operator edit (`MCP-INV-002`)!
    let local_rev = batch_host.owner().read().snapshot().revision().expected();
    let _ = batch_host
        .owner_mut()
        .execute(local_rev, AtomicEdit::single(note_op(pattern_id, 360, 72)))
        .unwrap();
    let after_local = batch_host.owner().read().snapshot().revision().expected();
    let _ = batch_host
        .submit(
            b_session,
            ServiceRequest::Undo {
                expected: after_local,
            },
        )
        .unwrap();
    batch_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut batch_host, b_session, 0).outcome,
        Err(ServiceError::Denied(_))
    ));

    // Compound CreatePattern with notes requires BOTH edit_patterns AND edit_notes!
    let (service, _, _) = open_reference_service();
    let mut pat_host = LocalServiceHost::try_new(
        service,
        HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        },
    )
    .unwrap();
    let s_pat = pat_host
        .attach(ServiceGrants {
            routes: RouteGrants {
                direct_edit: true,
                ..RouteGrants::NONE
            },
            effects: EffectGrants {
                edit_patterns: true,
                ..EffectGrants::NONE
            },
        })
        .unwrap();
    let rev = pat_host.owner().read().snapshot().revision().expected();
    let _ = pat_host
        .submit(
            s_pat,
            ServiceRequest::ExecuteEdit {
                expected: rev,
                operation: ProjectOperation::CreatePattern(PatternDraft {
                    name: "WithNotes".into(),
                    description: String::new(),
                    length: ClipLength::try_from(480).unwrap(),
                    notes: vec![NoteDraft {
                        start: ClipTick::new(0),
                        duration: Some(TickSpan::new(120)),
                        pitch: MidiNote::new(60).unwrap(),
                        velocity: NoteVelocity::new(UnitValue::try_from(0.8).unwrap()),
                        legato: false,
                        glide: None,
                        expression: None,
                        ornament: None,
                        note_graph: None,
                    }],
                    note_graph: None,
                }),
            },
        )
        .unwrap();
    pat_host.dispatch_next().unwrap();
    assert!(matches!(
        deliver_next(&mut pat_host, s_pat, 0).outcome,
        Err(ServiceError::Denied(_))
    ));
}

/// Setting the seed needs the grants of all that it changes, and so does taking it back.
#[test]
fn the_project_seed_needs_the_same_grants_in_history_as_in_an_edit() {
    use perty_project::values::ProjectSeed;
    let effects = EffectGrants {
        edit_notes: true,
        edit_grids: true,
        edit_instruments: true,
        undo_redo: true,
        ..EffectGrants::NONE
    };
    let attempt = |granted: EffectGrants, history: EffectGrants| {
        let (service, _, _) = open_reference_service();
        let limits = HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        };
        let mut host = LocalServiceHost::try_new(service, limits).unwrap();
        let grants = |effects| ServiceGrants {
            routes: RouteGrants {
                direct_edit: true,
                ..RouteGrants::READ_ONLY
            },
            effects,
        };
        let session = host.attach(grants(granted)).unwrap();
        let send = |host: &mut LocalServiceHost<()>, request| {
            let _ = host.submit(session, request).unwrap();
            host.dispatch_next().unwrap();
            deliver_next(host, session, 0).outcome
        };
        let expected = host.owner().read().snapshot().revision().expected();
        let set = send(
            &mut host,
            ServiceRequest::ExecuteEdit {
                expected,
                operation: ProjectOperation::SetProjectSeed(ProjectSeed::new(4711)),
            },
        );
        if let Err(error) = set {
            assert!(matches!(error, ServiceError::Denied(_)));
            return None;
        }
        host.revoke_grants(grants(history)).unwrap();
        let expected = host.owner().read().snapshot().revision().expected();
        Some(send(&mut host, ServiceRequest::Undo { expected }).is_ok())
    };
    assert_eq!(attempt(effects, effects), Some(true));
    for missing in [
        EffectGrants {
            edit_notes: false,
            ..effects
        },
        EffectGrants {
            edit_grids: false,
            ..effects
        },
        EffectGrants {
            edit_instruments: false,
            ..effects
        },
    ] {
        assert_eq!(attempt(missing, missing), None);
        assert_eq!(attempt(effects, missing), Some(false));
    }
}

#[test]
fn a_node_slot_needs_the_same_grants_in_history_as_in_an_edit() {
    use perty_project::{
        authoring::operations::{AutomationEdit, NodeSlotDraft, SlotBinding},
        timeline::Placement,
        values::ParameterKey,
    };
    let effects = EffectGrants {
        edit_arrangement: true,
        edit_patterns: true,
        undo_redo: true,
        ..EffectGrants::NONE
    };
    let attempt = |granted: EffectGrants, history: EffectGrants| {
        let (service, pattern, _) = open_reference_service();
        let limits = HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        };
        let mut host = LocalServiceHost::try_new(service, limits).unwrap();
        let grants = |effects| ServiceGrants {
            routes: RouteGrants {
                direct_edit: true,
                ..RouteGrants::READ_ONLY
            },
            effects,
        };
        let session = host.attach(grants(granted)).unwrap();
        let send = |host: &mut LocalServiceHost<()>, request| {
            let _ = host.submit(session, request).unwrap();
            host.dispatch_next().unwrap();
            deliver_next(host, session, 0).outcome
        };
        let snapshot = host.owner().read().snapshot().clone();
        let bindings = (snapshot.document().data().placements.iter())
            .filter(|p| matches!(p, Placement::Pattern(p) if p.pattern == pattern))
            .map(|p| SlotBinding {
                placement: p.id(),
                node: None,
            })
            .collect();
        let draft = NodeSlotDraft {
            pattern,
            name: "Filter".into(),
            bindings,
            parameter: ParameterKey::try_from("cutoff".to_owned()).unwrap().into(),
            points: Vec::new(),
        };
        let created = send(
            &mut host,
            ServiceRequest::ExecuteEdit {
                expected: snapshot.revision().expected(),
                operation: ProjectOperation::Automation(AutomationEdit::CreateSlot(draft)),
            },
        );
        if let Err(error) = created {
            assert!(matches!(error, ServiceError::Denied(_)));
            return None;
        }
        host.revoke_grants(grants(history)).unwrap();
        let expected = host.owner().read().snapshot().revision().expected();
        let undone = send(&mut host, ServiceRequest::Undo { expected });
        assert!(matches!(undone, Ok(_) | Err(ServiceError::Denied(_))));
        Some(undone.is_ok())
    };
    assert_eq!(attempt(effects, effects), Some(true));
    let by_notes = EffectGrants {
        edit_patterns: false,
        edit_notes: true,
        ..effects
    };
    assert_eq!(attempt(by_notes, by_notes), Some(true));
    for missing in [
        EffectGrants {
            edit_arrangement: false,
            ..effects
        },
        EffectGrants {
            edit_patterns: false,
            ..effects
        },
    ] {
        assert_eq!(attempt(missing, missing), None);
        assert_eq!(attempt(effects, missing), Some(false));
    }
}

#[test]
fn a_note_with_a_voice_needs_the_grants_of_both() {
    let mut allowed = Vec::new();
    for (edit_notes, edit_editor) in [(true, false), (false, true), (true, true)] {
        let (service, pattern, _) = open_reference_service();
        let limits = HostDeliveryLimits {
            custody: HeadlessCustodyMode::QualifiedMutable,
            ..HostDeliveryLimits::default()
        };
        let mut host = LocalServiceHost::try_new(service, limits).unwrap();
        let mut grants = full_test_grants();
        grants.effects.edit_notes = edit_notes;
        grants.effects.edit_editor = edit_editor;
        let session = host.attach(grants).unwrap();
        let expected = host.owner().read().snapshot().revision().expected();
        let ProjectOperation::AddNote { pattern, draft } = note_op(pattern, 0, 60) else {
            panic!("expected a note");
        };
        let lane = perty_project::editor::VoiceLaneIndex::new(1);
        let operation = ProjectOperation::AddNoteInLane {
            pattern,
            draft,
            lane,
        };
        let request = ServiceRequest::ExecuteEdit {
            expected,
            operation,
        };
        let outcome = host.submit(session, request).unwrap();
        assert!(matches!(outcome, SubmitOutcome::Admitted { .. }));
        host.dispatch_next().unwrap();
        allowed.push(deliver_next(&mut host, session, 0).outcome.is_ok());
    }
    assert_eq!(allowed, [false, false, true]);
}
