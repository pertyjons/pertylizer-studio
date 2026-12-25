use super::*;
use crate::authoring::{
    application::{ApplicationReservation, ApplicationService},
    compilation::RuntimeDiagnostics,
    operations::{AtomicEdit, OperationReservation, OperationResult, ProjectOperation},
};

mod grants;
mod trim;

fn pitch(core: &ApplicationCore, value: u8) -> AtomicEdit {
    let snapshot = core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    AtomicEdit::single(ProjectOperation::SetNotePitch {
        pattern: pattern.id,
        note: pattern.note_order[0],
        pitch: perty_core::MidiNote::new(value).unwrap(),
    })
}
fn set_pitch(core: &mut ApplicationCore, value: u8) {
    let result = core
        .execute(core.snapshot().revision().expected(), pitch(core, value))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
}
fn travel(core: &mut ApplicationCore, direction: HistoryDirection) -> OperationResult {
    let prepared = core
        .prepare_history(core.snapshot().revision().expected(), direction)
        .unwrap();
    core.finish_preparation(prepared).unwrap()
}

fn install_service_plan(service: &mut ApplicationService<()>) {
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        service.finish_compilation(ticket, Ok(())).unwrap(),
        crate::authoring::compilation::CompilationCompletion::Prepared
    ));
    let (_plan, token) = service.take_activation().unwrap().unwrap().into_parts();
    service.confirm_activation(token).unwrap();
    assert!(service.begin_compilation().unwrap().is_none());
}

#[test]
fn round_trip_restores_whole_transactions_as_fresh_revisions() {
    let mut core = super::super::tests::core();
    let initial = core.snapshot();
    let mut edit = pitch(&core, 62).0;
    edit.extend(pitch(&core, 63).0);
    // Both writes are one transaction; no intermediate undo state is exposed.
    let result = core
        .execute(initial.revision().expected(), AtomicEdit::new(edit))
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    let changed = core.snapshot();
    assert_eq!(core.history().len(), 1);
    let undone = travel(&mut core, HistoryDirection::Undo);
    assert_eq!(undone.effect(), OperationEffect::Complete);
    assert_eq!(undone.compile_impact(), CompileImpact::Plan);
    assert_eq!(core.snapshot().document(), initial.document());
    assert!(undone.result_revision().ordinal() > changed.revision().ordinal());
    assert_eq!(core.history_position().get(), 0);
    let redone = travel(&mut core, HistoryDirection::Redo);
    assert_eq!(redone.effect(), OperationEffect::Complete);
    assert_eq!(redone.compile_impact(), CompileImpact::Plan);
    assert_eq!(core.snapshot().document(), changed.document());
    assert!(redone.result_revision().ordinal() > undone.result_revision().ordinal());
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.history().len(), 1);
    assert_eq!(core.history()[0].operation(), result.id());
}

#[test]
fn only_successful_new_commits_discard_the_redo_branch() {
    let mut core = super::super::tests::core();
    set_pitch(&mut core, 62);
    set_pitch(&mut core, 63);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let noop = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::new(vec![]),
        )
        .unwrap();
    assert_eq!(noop.effect(), OperationEffect::None);
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.history_position().get(), 1);
    set_pitch(&mut core, 64);
    assert_eq!(core.history().len(), 2);
    assert_eq!(core.history_position().get(), 2);
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::None
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        core.snapshot().document(),
        core.history()[0].after().document()
    );
}

#[test]
fn abandoned_stale_and_foreign_preparations_cannot_move_history() {
    let mut core = super::super::tests::core();
    set_pitch(&mut core, 62);
    let expected = core.snapshot().revision().expected();
    drop(
        core.prepare_history(expected, HistoryDirection::Undo)
            .unwrap(),
    );
    assert_eq!(core.history_position().get(), 1);
    let prepared = core
        .prepare_history(expected, HistoryDirection::Undo)
        .unwrap();
    let mut other = super::super::tests::core();
    let OperationReservation::Foreign(prepared) = other.reserve(prepared) else {
        panic!("foreign history must retain its capability");
    };
    assert_eq!(other.history_position().get(), 0);
    set_pitch(&mut core, 63);
    let result = core.finish_preparation(prepared).unwrap();
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_eq!(core.history_position().get(), 2);
    assert_eq!(core.history().len(), 2);
}

#[test]
fn empty_history_still_checks_revision_and_exhaustion_is_atomic() {
    let mut core = super::super::tests::core();
    let initial = core.snapshot();
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::None
    );
    assert_eq!(core.snapshot().revision(), initial.revision());
    set_pitch(&mut core, 62);
    let prepared = core
        .prepare_history(initial.revision().expected(), HistoryDirection::Redo)
        .unwrap();
    let result = core.finish_preparation(prepared).unwrap();
    assert_eq!(result.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    core.owner.exhaust_revision_for_test();
    let before = core.snapshot();
    let result = travel(&mut core, HistoryDirection::Undo);
    assert_eq!(result.effect(), OperationEffect::None);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::CounterExhausted
    );
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
}

#[test]
fn a_full_history_allows_restoration_and_branch_replacement() {
    let mut core = super::super::tests::core();
    core.limits.history_units = super::super::HistoryUnitCount::new(1);
    set_pitch(&mut core, 62);
    let refused = core
        .execute(core.snapshot().revision().expected(), pitch(&core, 63))
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    set_pitch(&mut core, 64);
    assert_eq!(core.history().len(), 1);
}

#[test]
fn runtime_compile_failure_does_not_block_undo_or_rewrite_canonical_history() {
    let mut core = super::super::tests::core();
    let initial = core.snapshot();
    set_pitch(&mut core, 62);
    let mut service = ApplicationService::<()>::new(core);
    install_service_plan(&mut service);
    let audible = service.read().snapshot().revision();
    let prepared = service
        .prepare_history(
            service.read().snapshot().revision().expected(),
            HistoryDirection::Undo,
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("undo refused");
    };
    let outcome = reserved.publish().schedule();
    assert_eq!(outcome.operation().effect(), OperationEffect::Complete);
    assert_eq!(outcome.operation().compile_impact(), CompileImpact::Plan);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        ticket.snapshot().revision(),
        outcome.operation().result_revision()
    );
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    let _completion = service
        .finish_compilation(
            ticket,
            Err(
                RuntimeDiagnostics::new(vec![crate::authoring::compilation::RuntimeDiagnostic {
                    code: crate::authoring::compilation::RuntimeDiagnosticCode::CompilationFailed,
                    message: "history compile test".into(),
                }])
                .unwrap(),
            ),
        )
        .unwrap();
    assert_eq!(service.read().snapshot().document(), initial.document());
    assert_eq!(service.read().runtime().audible(), Some(audible));
    assert_eq!(service.history_position().get(), 0);
    assert_eq!(service.history().len(), 1);
    let prepared = service
        .prepare_history(
            service.read().snapshot().revision().expected(),
            HistoryDirection::Redo,
        )
        .unwrap();
    let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
        panic!("redo refused");
    };
    assert_eq!(
        reserved.publish().schedule().operation().effect(),
        OperationEffect::Complete
    );
    assert_eq!(service.history_position().get(), 1);
}

#[test]
fn undo_keeps_allocation_floors_and_branch_creation_mints_fresh_ids() {
    use crate::{
        authoring::operations::{CreateTrack, TrackMetadata, TrackPerformanceMix},
        sampling::UnitValue,
        values::{Pan, ProjectColor},
    };
    fn creation() -> AtomicEdit {
        AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
            metadata: TrackMetadata {
                name: "History creation".into(),
                description: String::new(),
                color: ProjectColor::new([0; 4]),
            },
            instrument: None,
            mix: TrackPerformanceMix {
                volume: UnitValue::try_from(1.0).unwrap(),
                pan: Pan::try_from(0.0).unwrap(),
                mute: false,
            },
            sends: vec![],
        }))
    }
    let mut core = super::super::tests::core();
    set_pitch(&mut core, 62);
    let initial = core.snapshot();
    let original_limits = core.limits;
    core.limits.history_bytes = super::super::HistoryByteCount::new(0);
    let refused = core
        .execute(initial.revision().expected(), creation())
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().document(), initial.document());
    core.limits = original_limits;
    let first = core
        .execute(initial.revision().expected(), creation())
        .unwrap();
    assert_eq!(first.effect(), OperationEffect::Complete);
    let high_water = core.snapshot().document().data().allocation.high_water();
    let created = first.created().to_vec();
    assert!(!created.is_empty());
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let restored = core.snapshot();
    assert_eq!(
        restored.document().data().tracks,
        initial.document().data().tracks
    );
    assert_eq!(
        restored.document().data().allocation.high_water(),
        high_water
    );
    let restored_ids = travel(&mut core, HistoryDirection::Redo);
    assert_eq!(restored_ids.effect(), OperationEffect::Complete);
    assert!(restored_ids.created().is_empty());
    assert!(created.iter().all(|id| {
        restored_ids
            .affected()
            .contains(&super::super::AffectedReference::Entity(*id))
    }));
    assert_eq!(
        core.snapshot().document().data().tracks,
        core.history()[1].after().document().data().tracks
    );
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    let _trim = core
        .trim_history(super::super::HistoryUnitCount::new(1))
        .unwrap();
    assert_eq!(
        core.snapshot().document().data().allocation.high_water(),
        high_water
    );
    let next = core
        .execute(core.snapshot().revision().expected(), creation())
        .unwrap();
    assert_eq!(next.effect(), OperationEffect::Complete);
    assert!(next.created().iter().all(|id| !created.contains(id)));
    assert!(core.snapshot().document().data().allocation.high_water() > high_water);
}

#[test]
fn history_publication_needs_no_allocation_and_pins_original_assets() {
    let mut core = super::super::tests::core();
    use crate::{
        assets::{
            CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate,
        },
        authoring::operations::{PcmSampleImport, SampleImportMetadata},
        sampling::{SampleDefaults, SampleOrigin, SampleSource},
    };
    let pcm = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(perty_core::DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(65_536).unwrap(),
        ),
        &vec![0.25; 65_536],
    )
    .unwrap();
    let import = PcmSampleImport::new(
        pcm,
        None,
        SampleImportMetadata {
            name: "Pinned history PCM".into(),
            description: String::new(),
            defaults: SampleDefaults::new(None, None, None).unwrap(),
            source: SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
        },
        None,
    )
    .unwrap();
    let imported = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import)),
        )
        .unwrap();
    assert_eq!(imported.effect(), OperationEffect::Complete);
    let initial = core.snapshot();
    let assets = initial
        .assets()
        .iter()
        .map(|asset| asset.bytes().as_ptr())
        .collect::<Vec<_>>();
    assert!(!assets.is_empty());
    set_pitch(&mut core, 62);
    let prepared = core
        .prepare_history(
            core.snapshot().revision().expected(),
            HistoryDirection::Undo,
        )
        .unwrap();
    let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
        panic!("undo reservation refused");
    };
    let mut result = None;
    let allocation = allocation_counter::measure(|| {
        result = Some(reserved.publish());
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(result.unwrap().effect(), OperationEffect::Complete);
    assert_eq!(
        core.snapshot()
            .assets()
            .iter()
            .map(|asset| asset.bytes().as_ptr())
            .collect::<Vec<_>>(),
        assets
    );
    assert_eq!(
        core.history()[1]
            .before()
            .assets()
            .iter()
            .map(|asset| asset.bytes().as_ptr())
            .collect::<Vec<_>>(),
        assets
    );
    // The import itself disappears from current content, while its redo capture
    // pins the same blob. Restoring it must not copy or replace the payload.
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert!(core.snapshot().assets().iter().next().is_none());
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(
        core.snapshot()
            .assets()
            .iter()
            .map(|asset| asset.bytes().as_ptr())
            .collect::<Vec<_>>(),
        assets
    );
    let before = core.snapshot();
    core.limits.retained_asset_bytes = super::super::RetainedAssetByteCount::new(0);
    let refused = travel(&mut core, HistoryDirection::Undo);
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.history_position().get(), 1);
    assert_eq!(core.snapshot().revision(), before.revision());
}

#[test]
fn script_name_reservations_survive_undo_absence_and_identical_content_restoration() {
    use crate::{
        authoring::operations::{GraphTarget, NativeNodeFactory, NodeDraft, NodeTarget},
        graph::NodeDefinition,
        scripts::ScriptDomain,
        values::ParameterKey,
    };
    let mut core = super::super::tests::core();
    set_pitch(&mut core, 62);
    let graph = core.snapshot().document().data().master.effects.id;
    let alpha = ParameterKey::try_from("alpha".to_owned()).unwrap();
    let beta = ParameterKey::try_from("beta".to_owned()).unwrap();
    let created = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: "History Script".into(),
                    factory: NativeNodeFactory::Script {
                        domain: ScriptDomain::AudioMono,
                        source: "invalid text".to_owned().into(),
                        reserve_names: vec![alpha.clone()],
                    },
                },
            }),
        )
        .unwrap();
    assert_eq!(created.effect(), OperationEffect::Complete);
    let snapshot = core.snapshot();
    let node = snapshot
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|node| matches!(node.definition, NodeDefinition::Script(_)))
        .unwrap();
    let id = node.id;
    let original_limits = core.limits;
    core.limits.history_bytes = super::super::HistoryByteCount::new(0);
    let refused = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetScriptSource {
                graph: GraphTarget::Existing(graph),
                node: NodeTarget::Existing(id),
                source: "invalid text".to_owned().into(),
                reserve_names: vec![ParameterKey::try_from("refused_name".to_owned()).unwrap()],
            }),
        )
        .unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().document(), snapshot.document());
    core.limits = original_limits;
    let commit = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetScriptSource {
                graph: GraphTarget::Existing(graph),
                node: NodeTarget::Existing(id),
                source: "invalid text".to_owned().into(),
                reserve_names: vec![beta],
            }),
        )
        .unwrap();
    assert_eq!(commit.effect(), OperationEffect::Complete);
    let with_names = core.snapshot();
    let NodeDefinition::Script(script) = &with_names
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap()
        .definition
    else {
        panic!("Script expected")
    };
    assert_eq!(script.parameters().entries().len(), 2);
    assert!(
        script
            .parameters()
            .get(&ParameterKey::try_from("refused_name".to_owned()).unwrap())
            .is_none()
    );
    // Script-name floors add a reservation to the alpha-only target. Charge
    // the actual reconciled capture; spare capacities can differ between pins.
    let prepared = core
        .prepare_history(with_names.revision().expected(), HistoryDirection::Undo)
        .unwrap();
    let target = core.history()[2]
        .before()
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap();
    let NodeDefinition::Script(target_script) = &target.definition else {
        panic!("Script expected")
    };
    assert_eq!(target_script.parameters().entries().len(), 1);
    let reconciled_quote = prepared
        .change
        .as_ref()
        .unwrap()
        .history
        .after
        .retained_storage_bytes()
        .unwrap()
        .as_u64();
    let restoration_limit = core.limits.restoration_bytes;
    core.limits.restoration_bytes = super::super::HistoryByteCount::new(reconciled_quote - 1);
    let refused = core.finish_preparation(prepared).unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(refused.diagnostics()[0].code, DiagnosticCode::ResourceLimit);
    assert_eq!(core.snapshot().revision(), with_names.revision());
    core.limits.restoration_bytes = super::super::HistoryByteCount::new(reconciled_quote);
    // Undo only the reservation: floor reconciliation keeps both names, so the
    // document can be identical while the history position and revision change.
    let position_only = travel(&mut core, HistoryDirection::Undo);
    assert_eq!(position_only.effect(), OperationEffect::Complete);
    assert!(position_only.affected().is_empty());
    assert!(position_only.created().is_empty());
    assert_eq!(position_only.compile_impact(), CompileImpact::None);
    assert_eq!(core.snapshot().document(), with_names.document());
    assert!(core.snapshot().revision().ordinal() > with_names.revision().ordinal());
    assert_eq!(core.history_position().get(), 2);
    core.limits.restoration_bytes = restoration_limit;
    assert_eq!(
        travel(&mut core, HistoryDirection::Undo).effect(),
        OperationEffect::Complete
    );
    assert!(
        core.snapshot()
            .document()
            .data()
            .master
            .effects
            .nodes
            .iter()
            .all(|node| node.id != id)
    );
    let _trim = core
        .trim_history(super::super::HistoryUnitCount::new(1))
        .unwrap();
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), with_names.document());
    assert_eq!(
        travel(&mut core, HistoryDirection::Redo).effect(),
        OperationEffect::Complete
    );
    assert_eq!(core.snapshot().document(), with_names.document());
    assert_eq!(core.history_position().get(), 2);
}

#[test]
fn editor_history_reports_actual_effects_without_requesting_compilation() {
    use crate::{
        authoring::operations::{AffectedReference, EditorEdit},
        editor::EditorRowCount,
    };
    let core = super::super::tests::core();
    let initial = core.snapshot();
    let mut grid = initial.document().data().editor.row_grid;
    grid.rows = EditorRowCount::try_from(32).unwrap();
    let mut service = ApplicationService::<()>::new(core);
    install_service_plan(&mut service);
    let edited = service
        .execute(
            initial.revision().expected(),
            AtomicEdit::single(ProjectOperation::Editor(EditorEdit::SetRowGrid(grid))),
        )
        .unwrap();
    assert_eq!(edited.operation().effect(), OperationEffect::Complete);
    assert_eq!(edited.operation().compile_impact(), CompileImpact::None);
    assert!(service.begin_compilation().unwrap().is_none());
    for direction in [HistoryDirection::Undo, HistoryDirection::Redo] {
        let prepared = service
            .prepare_history(service.read().snapshot().revision().expected(), direction)
            .unwrap();
        let ApplicationReservation::Ready(reserved) = service.reserve(prepared) else {
            panic!("editor history refused");
        };
        let result = reserved.publish().schedule();
        assert_eq!(result.operation().effect(), OperationEffect::Complete);
        assert_eq!(result.operation().compile_impact(), CompileImpact::None);
        assert_eq!(
            result.operation().affected(),
            &[AffectedReference::ProjectEditor]
        );
        assert!(service.begin_compilation().unwrap().is_none());
        if direction == HistoryDirection::Undo {
            assert_eq!(service.read().snapshot().document(), initial.document());
        } else {
            assert_eq!(
                service.read().snapshot().document().data().editor.row_grid,
                grid
            );
        }
    }
}
