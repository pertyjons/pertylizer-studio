//! Track and instrument lifetime edits.
use super::*;

#[test]
fn track_deletion_requires_explicit_placement_removal_and_never_lowers_the_id_floor() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let track = before.document().data().tracks[0].id();
    let placement = before.document().data().placements[0].id();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Track(track))),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceInUse
    );
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Delete(DeleteEntity::Placement(placement)),
                ProjectOperation::Delete(DeleteEntity::Track(track)),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.created().is_empty());
    let after = core.snapshot();
    assert!(after.document().data().tracks.is_empty());
    assert!(after.document().data().placements.is_empty());
    assert_eq!(
        after.document().data().allocation,
        before.document().data().allocation
    );
    let new_track = core
        .execute(
            after.revision().expected(),
            AtomicEdit::single(create_track()),
        )
        .unwrap();
    assert_eq!(
        new_track.created()[0].ordinal().as_u64(),
        before.document().data().allocation.high_water().as_u64() + 1
    );
}
#[test]
fn metadata_mix_and_master_volume_have_truthful_none_controls_and_noop_effects() {
    let (mut core, node, _) = core(limits());
    let before = core.snapshot();
    let track = before.document().data().tracks[0].id();
    let mut metadata = metadata();
    metadata.name = "Changed label".into();
    let label = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Track(TrackEdit::SetMetadata {
                track,
                metadata: metadata.clone(),
            })),
        )
        .unwrap();
    assert_eq!(label.effect(), OperationEffect::Complete);
    assert_eq!(label.compile_impact(), CompileImpact::None);
    assert_eq!(
        label.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(track))]
    );
    let current = core.snapshot();
    let mix = TrackPerformanceMix {
        volume: UnitValue::try_from(0.375).unwrap(),
        pan: Pan::try_from(0.5).unwrap(),
        mute: true,
    };
    let controls = core
        .execute(
            current.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Track(TrackEdit::SetMetadata { track, metadata }),
                ProjectOperation::Track(TrackEdit::SetMix {
                    track,
                    mix: mix.clone(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
                    master: current.document().data().master.id,
                    volume: LinearGain::try_from(Gain::new(0.25).unwrap()).unwrap(),
                }),
            ]),
        )
        .unwrap();
    assert_eq!(controls.effect(), OperationEffect::Complete);
    assert_eq!(controls.compile_impact(), CompileImpact::Controls);
    let current = core.snapshot();
    let noop = core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(ProjectOperation::Track(TrackEdit::SetMix { track, mix })),
        )
        .unwrap();
    assert_unchanged(&core, &current, &noop);
    assert!(noop.diagnostics().is_empty());
    let real = core
        .execute(
            current.revision().expected(),
            AtomicEdit::single(level(&current, node, 0.5)),
        )
        .unwrap();
    assert_eq!(real.effect(), OperationEffect::Complete);
}
#[test]
fn instrument_deletion_refuses_editor_focus_until_explicit_clear() {
    let mut f = routed();
    let before = f.core.snapshot();
    let focused = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(
                Some(InstrumentTarget::Existing(f.instrument)),
            ))),
        )
        .unwrap();
    assert_eq!(focused.effect(), OperationEffect::Complete);
    assert_eq!(focused.compile_impact(), CompileImpact::None);
    let snapshot = f.core.snapshot();
    let denied = f
        .core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::Delete(DeleteEntity::Instrument(
                f.instrument,
            ))),
        )
        .unwrap();
    assert_unchanged(&f.core, &snapshot, &denied);
    assert_eq!(denied.diagnostics()[0].code, DiagnosticCode::ReferenceInUse);
    let deleted = f
        .core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Editor(EditorEdit::SetFocusedInstrument(None)),
                ProjectOperation::Delete(DeleteEntity::Instrument(f.instrument)),
            ]),
        )
        .unwrap();
    assert_eq!(deleted.effect(), OperationEffect::Complete);
    assert!(
        deleted
            .affected()
            .contains(&AffectedReference::ProjectEditor)
    );
    assert_eq!(f.core.snapshot().document().data().instruments.len(), 1);
}
