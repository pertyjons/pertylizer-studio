//! Automation lanes and their targets.
use super::*;

#[test]
fn automation_creation_update_and_deletion_share_history_and_truthful_affected_records() {
    let (mut core, node, _) = core(limits());
    let initial = core.snapshot();
    let track = initial.document().data().tracks[0].id();
    let draft = AutomationLaneDraft::Track {
        track: TrackTarget::Existing(track),
        target: TrackLaneTarget::Absolute(absolute(node)),
        points: points(),
    };
    let created = core
        .execute(
            initial.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                draft.clone(),
            ))),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    assert_eq!(created.created().len(), 1);
    assert_eq!(created.compile_impact(), CompileImpact::Plan);
    let before = core.snapshot();
    let Track::Instrument(instrument_track) = &before.document().data().tracks[0] else {
        panic!()
    };
    let lane = instrument_track.automation[0].id;
    let mut affected = [EntityIdentity::of(track), EntityIdentity::of(lane)];
    affected.sort();
    assert_eq!(
        created.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    let unchanged = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Update {
                lane,
                draft: draft.clone(),
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &unchanged);
    assert!(unchanged.diagnostics().is_empty());
    let mut changed = draft;
    if let AutomationLaneDraft::Track { points, .. } = &mut changed {
        points[0].value = UnitValue::try_from(0.5).unwrap();
    }
    let changed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Track(TrackEdit::SetMetadata {
                    track,
                    metadata: instrument_track.metadata.clone(),
                }),
                ProjectOperation::Automation(AutomationEdit::Update {
                    lane,
                    draft: changed,
                }),
            ]),
        )
        .unwrap();
    assert_eq!(changed.effect(), OperationEffect::Complete);
    assert_eq!(
        changed.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(lane))]
    );
    assert!(changed.created().is_empty());
    let before = core.snapshot();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::AutomationLane {
                owner: AutomationLaneOwner::Project,
                lane,
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    let deleted = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::AutomationLane {
                owner: AutomationLaneOwner::Track(track),
                lane,
            })),
        )
        .unwrap();
    assert_eq!(deleted.effect(), OperationEffect::Complete);
    assert!(deleted.created().is_empty());
    assert_eq!(
        deleted.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    assert_eq!(core.history().len(), 3);
}
#[test]
fn invalid_automation_rolls_back_its_fresh_id_and_all_preceding_edits() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let mut invalid = points();
    invalid[1].at = invalid[0].at;
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                level(&before, node, 0.5),
                ProjectOperation::Automation(AutomationEdit::Create(
                    AutomationLaneDraft::Project {
                        target: absolute(node),
                        points: invalid,
                    },
                )),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert!(core.history().is_empty());
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                AutomationLaneDraft::Project {
                    target: absolute(node),
                    points: points(),
                },
            ))),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.created()[0].ordinal().as_u64(),
        before.document().data().allocation.high_water().as_u64() + 1
    );
}
#[test]
fn relative_pattern_and_clip_automation_remain_instrument_neutral_and_owned() {
    let (mut core, _, clip) = core(limits());
    let before = core.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Automation(AutomationEdit::Create(
                    AutomationLaneDraft::Pattern {
                        pattern,
                        target: RelativeTarget::ThisTrackPitch,
                        points: clip_points(),
                    },
                )),
                ProjectOperation::Automation(AutomationEdit::Create(AutomationLaneDraft::Clip {
                    clip,
                    target: RelativeTarget::ThisTrackPitch,
                    points: clip_points(),
                })),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 2);
    assert_eq!(core.history().len(), 1);
    let current = core.snapshot();
    let lane = current.document().data().patterns[0].automation[0].id;
    let wrong_owner = core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Update {
                lane,
                draft: AutomationLaneDraft::Clip {
                    clip,
                    target: RelativeTarget::ThisTrackPitch,
                    points: clip_points(),
                },
            })),
        )
        .unwrap();
    assert_unchanged(&core, &current, &wrong_owner);
    assert_eq!(
        wrong_owner.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    let invalid_role = core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                AutomationLaneDraft::Pattern {
                    pattern,
                    target: RelativeTarget::ThisTarget(ParameterSelector::Native(key("volume"))),
                    points: clip_points(),
                },
            ))),
        )
        .unwrap();
    assert_unchanged(&core, &current, &invalid_role);
    assert_eq!(
        invalid_role.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
}
#[test]
fn automation_on_a_created_track_uses_explicit_local_identity_and_refuses_guesses() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let prospective =
        TrackId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let draft = |track| AutomationLaneDraft::Track {
        track,
        target: TrackLaneTarget::Absolute(absolute(node)),
        points: points(),
    };
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                ProjectOperation::Automation(AutomationEdit::Create(draft(TrackTarget::Existing(
                    prospective,
                )))),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert!(core.history().is_empty());
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                ProjectOperation::Automation(AutomationEdit::Create(draft(
                    TrackTarget::CreatedBy(OperationPosition::new(0)),
                ))),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.created().len(), 2);
    assert_eq!(result.created()[0], EntityIdentity::of(prospective));
}
#[test]
fn automation_target_roles_and_predicted_target_ids_never_gain_authority() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let track = before.document().data().tracks[0].id();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Automation(AutomationEdit::Create(
                AutomationLaneDraft::Track {
                    track: TrackTarget::Existing(track),
                    target: TrackLaneTarget::ThisTarget(ParameterSelector::Native(key("volume"))),
                    points: points(),
                },
            ))),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    let prospective =
        TrackId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                ProjectOperation::Automation(AutomationEdit::Create(
                    AutomationLaneDraft::Project {
                        target: AbsoluteTarget {
                            owner: TargetOwner::Track(prospective),
                            parameter: ParameterSelector::Native(key("volume")),
                        },
                        points: points(),
                    },
                )),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    let _checked_node = node;
}
