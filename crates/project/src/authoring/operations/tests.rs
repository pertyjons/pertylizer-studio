//! Private counter controls exercise the real facade, without public fault APIs.
use super::*;
use crate::canonical_test_fixture as canonical_fixture;
use crate::{
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
    sampling::UnitValue,
    values::ProjectColor,
};
pub(in crate::authoring) fn core() -> ApplicationCore {
    let (candidate, assets) = canonical_fixture::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    ApplicationCore::new(
        owner,
        ApplicationLimits {
            operations: OperationCount::new(8),
            document_bytes: DocumentByteCount::new(1_000_000),
            history_units: HistoryUnitCount::new(8),
            history_bytes: crate::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: crate::authoring::operations::HistoryByteCount::new(1 << 30),
            retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
            preparation_bytes: PreparationByteCount::new(4_000_000),
            copy_entities: crate::authoring::copy::CopyEntityCount::new(4096),
            copy_choices: crate::authoring::copy::CopyChoiceCount::new(4096),
        },
    )
    .unwrap()
}
fn edit() -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Instrument {
        metadata: TrackMetadata {
            name: "Counter control".into(),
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
#[test]
fn exhausted_operation_counter_rejects_before_admission_without_wrapping() {
    let mut core = core();
    core.last_operation = OperationOrdinal(u64::MAX - 1);
    let first = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::new(vec![]),
        )
        .unwrap();
    assert_eq!(first.id().ordinal().as_u64(), u64::MAX);
    let before = core.snapshot();
    assert!(matches!(
        core.execute(before.revision().expected(), edit()),
        Err(OperationAdmissionError::CounterExhausted)
    ));
    assert_eq!(core.last_operation.as_u64(), u64::MAX);
    assert_eq!(core.snapshot().revision(), before.revision());
    assert_eq!(core.snapshot().document(), before.document());
    assert!(core.history().is_empty());
}
#[test]
fn revision_exhaustion_rolls_back_fresh_domain_ids_but_allows_noop() {
    let mut core = core();
    core.owner.exhaust_revision_for_test();
    let before = core.snapshot();
    let refused = core.execute(before.revision().expected(), edit()).unwrap();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::CounterExhausted
    );
    assert!(refused.created().is_empty());
    assert!(refused.affected().is_empty());
    assert_eq!(core.snapshot().document(), before.document());
    assert_eq!(core.snapshot().revision(), before.revision());
    assert!(core.history().is_empty());
    let noop = core
        .execute(before.revision().expected(), AtomicEdit::new(vec![]))
        .unwrap();
    assert_eq!(noop.effect(), OperationEffect::None);
    assert!(noop.diagnostics().is_empty());
    assert_eq!(noop.result_revision(), before.revision());
}
#[test]
fn initial_history_reservation_failure_is_reported() {
    let core = core();
    let mut limits = core.limits;
    limits.history_units = HistoryUnitCount::new(usize::MAX);
    assert!(matches!(
        ApplicationCore::new(core.owner, limits),
        Err(OperationAdmissionError::HistoryCapacity)
    ));
}

#[test]
fn internal_preparation_failures_are_distinct_from_invalid_user_operations() {
    let encoding = serde_json::from_str::<u8>("{}").unwrap_err();
    let script = crate::script_parameters::ScriptParameterStateError::History(
        crate::scripts::ScriptDataError::HistoryConflict,
    );
    for error in [
        RevisionError::Encoding(encoding),
        RevisionError::Script(script),
        RevisionError::ForeignNamespace,
        RevisionError::ForeignPreparation,
        RevisionError::Mint(crate::authoring::revision::InstanceMintError::Capacity),
    ] {
        let diagnostic = revision_diagnostic(error);
        assert_eq!(diagnostic.code, DiagnosticCode::InternalFailure);
        assert_eq!(diagnostic.path, DiagnosticPath::Candidate);
    }
    let failure = Vec::<u8>::new().try_reserve(usize::MAX).unwrap_err();
    let resource = revision_diagnostic(RevisionError::Asset(
        crate::assets::AssetError::Allocation(failure),
    ));
    assert_eq!(resource.code, DiagnosticCode::ResourceLimit);
    let id = format!("sha256:{}", "0".repeat(64)).parse().unwrap();
    let missing = revision_diagnostic(RevisionError::Asset(crate::assets::AssetError::Missing(id)));
    assert_eq!(missing.code, DiagnosticCode::ReferenceMissing);
    assert_eq!(missing.path, DiagnosticPath::Asset(id));
}

#[test]
fn declaration_defects_are_internal_and_unavailable_qualified_references_are_missing() {
    use crate::{document::DocumentError, identity_table::EntityOwner};
    let expected = EntityIdentity::of(TrackId::try_from(7).unwrap());
    let other_kind = EntityIdentity::of(NodeId::try_from(7).unwrap());
    let other_owner = EntityOwner::Entity(EntityIdentity::of(GraphId::try_from(8).unwrap()));
    for cause in [
        IdentityTableError::Missing(expected),
        IdentityTableError::KindMismatch {
            expected,
            actual: other_kind,
        },
        IdentityTableError::OwnerMismatch {
            entity: expected,
            expected: EntityOwner::Document,
            actual: other_owner,
        },
    ] {
        let reference = document_diagnostic(&DocumentError::Reference {
            field: "test.target",
            error: cause,
        });
        assert_eq!(reference.code, DiagnosticCode::ReferenceMissing);
        assert_eq!(reference.path, DiagnosticPath::Entity(expected));
        let declaration = document_diagnostic(&DocumentError::Identity(cause));
        assert_eq!(declaration.code, DiagnosticCode::InternalFailure);
        assert_eq!(declaration.path, DiagnosticPath::Entity(expected));
    }
    for cause in [
        IdentityTableError::Duplicate {
            first: expected,
            second: other_kind,
        },
        IdentityTableError::BeyondHighWater(expected),
        IdentityTableError::OwnershipCycle(expected),
    ] {
        assert_eq!(
            document_diagnostic(&DocumentError::Identity(cause)).code,
            DiagnosticCode::InternalFailure
        );
    }
}

#[test]
fn unavailable_graph_and_node_roles_are_missing_qualified_targets() {
    use crate::document::DocumentError;
    let graph = EntityIdentity::of(GraphId::try_from(7).unwrap());
    let node = EntityIdentity::of(NodeId::try_from(8).unwrap());
    for (error, target) in [
        (
            DocumentError::GraphRole {
                field: "test.graph",
                target: graph,
            },
            graph,
        ),
        (
            DocumentError::NodeRole {
                field: "test.node",
                target: node,
            },
            node,
        ),
    ] {
        let diagnostic = document_diagnostic(&error);
        assert_eq!(diagnostic.code, DiagnosticCode::ReferenceMissing);
        assert_eq!(diagnostic.path, DiagnosticPath::Entity(target));
    }
}

#[test]
fn effect_audit_refuses_fabricated_duplicate_or_untracked_creations() {
    let mut core = core();
    let before = core.snapshot();
    let result = core.execute(before.revision().expected(), edit()).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    let track = after.document().data().tracks.last().unwrap().id();
    let tracked = BTreeSet::from([EditedEntity::Track(track)]);
    assert!(
        audit::detect(
            before.document(),
            after.document(),
            result.created(),
            &tracked
        )
        .is_ok()
    );
    assert!(
        audit::detect(
            before.document(),
            after.document(),
            result.created(),
            &BTreeSet::new()
        )
        .is_err()
    );
    assert!(audit::detect(before.document(), after.document(), &[], &tracked).is_err());
    let duplicate = vec![result.created()[0], result.created()[0]];
    assert!(audit::detect(before.document(), after.document(), &duplicate, &tracked).is_err());
    assert!(
        audit::detect(
            before.document(),
            before.document(),
            result.created(),
            &BTreeSet::new()
        )
        .is_err()
    );
}
#[test]
fn effect_audit_detects_unreported_existing_and_root_mutations_beside_real_creation() {
    let mut core = core();
    let before = core.snapshot();
    let result = core.execute(before.revision().expected(), edit()).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    let track = after.document().data().tracks.last().unwrap().id();
    let tracked = BTreeSet::from([EditedEntity::Track(track)]);
    let mut candidate = after.document().candidate();
    match &mut candidate.tracks[0] {
        Track::Instrument(t) => t.metadata.name.push_str(" unexpected"),
        Track::Automation(t) => t.metadata.name.push_str(" unexpected"),
    }
    let corrupted = candidate.validate(after.assets()).unwrap();
    assert!(audit::detect(before.document(), &corrupted, result.created(), &tracked).is_err());
    let mut candidate = after.document().candidate();
    candidate.metadata.name.push_str(" unexpected root");
    let corrupted = candidate.validate(after.assets()).unwrap();
    assert!(audit::detect(before.document(), &corrupted, result.created(), &tracked).is_err());
    let mut candidate = after.document().candidate();
    candidate.tracks.reverse();
    let corrupted = candidate.validate(after.assets()).unwrap();
    assert!(audit::detect(before.document(), &corrupted, result.created(), &tracked).is_err());
}

#[test]
fn fork_effect_audit_requires_complete_copied_closure_and_rejects_existing_source_mutation() {
    let original = core();
    let mut candidate = original.snapshot().document().candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let instrument: InstrumentId = batch.allocate().unwrap();
    let patch: PatchId = batch.allocate().unwrap();
    let channel: ChannelId = batch.allocate().unwrap();
    let graph: GraphId = batch.allocate().unwrap();
    let inserts: GraphId = batch.allocate().unwrap();
    candidate.instruments.push(serde_json::from_value(serde_json::json!({
        "id":instrument,"name":"Source","description":"Fork audit witness","category":"keys","color":null,
        "performance":{"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,
            "allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,
            "velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null},
        "trim":1.0,"patch":{"id":patch,"metadata":{"name":"Owned","version":"1","description":null,"notes":null,"author":null,"color":null,"tags":[]},
            "graph":{"id":graph,"nodes":[],"edges":[],"output":null},"output_trim":1.0},
        "channel":{"id":channel,"mix":{"volume":1.0,"pan":0.0,"mute":false},"inserts":{"id":inserts,"nodes":[],"edges":[],"output":null},"insert_order":[]}
    })).unwrap());
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, original.snapshot().assets().clone())
        .unwrap();
    let mut core = ApplicationCore::new(owner, original.limits).unwrap();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::ForkInstrument(ForkInstrument {
                source: instrument,
                rebind_tracks: vec![],
            })),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    let copy = after
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id != instrument)
        .unwrap();
    let old_entities = audit::entities(before.document().data());
    let mut touched: BTreeSet<_> = audit::entities(after.document().data())
        .difference(&old_entities)
        .copied()
        .collect();
    let observed = audit::detect(
        before.document(),
        after.document(),
        result.created(),
        &touched,
    )
    .unwrap();
    assert_eq!(observed.affected, result.affected());
    assert!(touched.remove(&EditedEntity::Graph(copy.patch.graph.id)));
    assert!(
        audit::detect(
            before.document(),
            after.document(),
            result.created(),
            &touched
        )
        .is_err()
    );
    assert!(touched.insert(EditedEntity::Graph(copy.patch.graph.id)));
    let mut candidate = after.document().candidate();
    candidate
        .instruments
        .iter_mut()
        .find(|i| i.id == instrument)
        .unwrap()
        .name
        .push_str(" wrong existing mutation");
    let corrupted = candidate.validate(after.assets()).unwrap();
    assert!(audit::detect(before.document(), &corrupted, result.created(), &touched).is_err());
}

#[test]
fn editor_root_changes_require_an_explicit_root_effect_and_do_not_hide_other_mutation() {
    let core = core();
    let before = core.snapshot();
    let mut candidate = before.document().candidate();
    let note = candidate.patterns[0].notes[0].id;
    candidate
        .editor
        .note_lanes
        .push(crate::editor::NoteLaneIntent {
            note,
            lane: crate::editor::VoiceLaneIndex::new(2),
        });
    let document = candidate.clone().validate(before.assets()).unwrap();
    assert!(audit::detect(before.document(), &document, &[], &BTreeSet::new()).is_err());
    let explicit = BTreeSet::from([EditedEntity::ProjectEditor]);
    let changes = audit::detect(before.document(), &document, &[], &explicit).unwrap();
    assert_eq!(changes.affected, vec![AffectedReference::ProjectEditor]);
    candidate.metadata.name.push_str(" unrelated mutation");
    let document = candidate.validate(before.assets()).unwrap();
    assert!(audit::detect(before.document(), &document, &[], &explicit).is_err());
}
