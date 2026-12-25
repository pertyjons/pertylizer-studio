use super::*;
use perty_project::authoring::{
    copy::{
        CopyAdmissionError, CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyIdentityError,
        CopyIdentityPlan, CopyLimits, CopyModelBindings, CopyModelError, CopyPolicies,
        DefaultTuningCopy, EditorProjectIntentCopy, MasterBusCopy, RootProjectIntentCopy,
        TransportClockCopy,
    },
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect},
};

mod limits;

pub(super) fn limits() -> CopyLimits {
    CopyLimits {
        selected_entities: CopyEntityCount::new(10000),
        binding_choices: CopyChoiceCount::new(10000),
        captured_document_bytes: CopyByteCount::new(10_000_000),
        prepared_document_bytes: CopyByteCount::new(10_000_000),
        referenced_asset_bytes: CopyByteCount::new(10_000_000),
    }
}

fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(32))
}
fn open(
    registry: &mut OpenInstanceRegistry,
    token: u8,
    candidate: ProjectCandidate,
    assets: CanonicalAssets,
) -> DocumentRevisionOwner {
    registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(token);
            Ok(())
        })
        .unwrap()
}
fn mapped<I: PersistentId>(plan: &CopyIdentityPlan, id: I) -> I {
    plan.remap_owned(&plan.qualify_owned(id).unwrap()).unwrap()
}
fn policies() -> CopyPolicies {
    CopyPolicies {
        project: RootProjectIntentCopy::KeepDestination,
        master: MasterBusCopy::KeepDestination,
        clock: TransportClockCopy::KeepDestination,
        editor: EditorProjectIntentCopy::KeepDestination,
    }
}
fn destination_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([9; 16])));
    let mut batch = authority.begin();
    for _ in 0..512 {
        let _padding: NoteId = mint(&mut batch);
    }
    fixture_with_allocation(batch.candidate_snapshot(&authority).unwrap())
}
pub(super) fn all_roots(data: &ProjectCandidate) -> Vec<EntityIdentity> {
    data.tunings
        .iter()
        .map(|t| EntityIdentity::of(t.id()))
        .chain(
            data.sampling
                .samples()
                .iter()
                .map(|s| EntityIdentity::of(s.id())),
        )
        .chain(
            data.sampling
                .maps()
                .iter()
                .map(|m| EntityIdentity::of(m.id())),
        )
        .chain(data.patterns.iter().map(|p| EntityIdentity::of(p.id)))
        .chain(data.note_graphs.iter().map(|g| EntityIdentity::of(g.id)))
        .chain(
            data.mod_grids
                .iter()
                .map(|g| EntityIdentity::of(g.data().id)),
        )
        .chain(
            data.automation_clips
                .iter()
                .map(|c| EntityIdentity::of(c.id)),
        )
        .chain(data.placements.iter().map(|p| EntityIdentity::of(p.id())))
        .chain(
            data.transport
                .sections
                .iter()
                .map(|s| EntityIdentity::of(s.id)),
        )
        .chain(data.instruments.iter().map(|i| EntityIdentity::of(i.id)))
        .chain(data.tracks.iter().map(|t| EntityIdentity::of(t.id())))
        .chain([EntityIdentity::of(data.master.id)])
        .chain(data.returns.iter().map(|b| EntityIdentity::of(b.id)))
        .chain(data.automation.iter().map(|l| EntityIdentity::of(l.id)))
        .chain(data.editor.layouts.iter().map(|l| EntityIdentity::of(l.id)))
        .collect()
}
pub(super) fn all_fixture() -> (ProjectCandidate, CanonicalAssets) {
    let (candidate, assets, _, _) = copy_sampling_conformance::rich(b"exact original source");
    let (candidate, assets) = copy_bus_conformance::enrich(candidate, assets);
    let (candidate, assets) = add_timeline_fixture(candidate, assets);
    add_note_grid_fixture(candidate, assets)
}
fn instance_roots(data: &ProjectCandidate) -> Vec<EntityIdentity> {
    let graphs = [
        data.instruments[0].patch.graph.id,
        data.instruments[0].channel.inserts.id,
    ];
    std::iter::once(EntityIdentity::of(data.instruments[0].id))
        .chain(
            data.editor
                .layouts
                .iter()
                .filter(|l| l.scope.graph().is_some_and(|graph| graphs.contains(&graph)))
                .map(|l| EntityIdentity::of(l.id)),
        )
        .collect()
}
fn partial_bindings<'a>(plan: &'a CopyIdentityPlan) -> CopyModelBindings<'a> {
    let source = plan.source().document().data();
    let destination = plan.destination().document().data();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind(
            source.sampling.maps()[0].id(),
            destination.sampling.maps()[0].id(),
        )
        .unwrap();
    bindings
        .bind_default_tuning(
            source.instruments[0].id,
            DefaultTuningCopy::FollowDestinationDefault,
        )
        .unwrap();
    bindings.omit_sidechain(source.instruments[0].id).unwrap();
    bindings
}
#[test]
fn complete_current_schema_import_publishes_all_sections_and_survives_source_teardown() {
    let (mut candidate, assets) = all_fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    candidate.instruments[0].performance.glide_override = None;
    candidate.metadata.name = "Imported root intent".into();
    candidate.editor.row_grid = EditorRowGrid {
        rows: 32.try_into().unwrap(),
        ticks_per_row: 120.try_into().unwrap(),
    };
    candidate.transport.default_tempo = TempoBpm::try_from(67.25).unwrap();
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: TempoBpm::try_from(89.5).unwrap(),
            shape: TempoShape::Step,
        },
        TempoChange {
            at: SongTick::new(3840),
            bpm: TempoBpm::try_from(177.25).unwrap(),
            shape: TempoShape::LinearPeriod,
        },
    ];
    candidate.transport.default_meter = Meter {
        numerator: 3.try_into().unwrap(),
        denominator: 8.try_into().unwrap(),
    };
    candidate.transport.meter_changes = vec![MeterChange {
        at: SongTick::new(960),
        meter: Meter {
            numerator: 5.try_into().unwrap(),
            denominator: 4.try_into().unwrap(),
        },
    }];
    candidate.transport.loop_region = Some(TransportLoop {
        start: SongTick::new(240),
        end: SongTick::new(4000),
        enabled: false,
    });

    candidate.seed = None;
    candidate.default_glide = GlideTime::try_from(Seconds::new(0.45).unwrap()).unwrap();
    let mut registry = registry();
    let source_owner = open(&mut registry, 1, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let expected_assets = source
        .assets()
        .iter()
        .map(|a| (a.id(), a.encoding(), a.bytes().to_vec()))
        .collect::<Vec<_>>();
    let (candidate, assets) = destination_fixture();
    let (candidate, assets) = copy_bus_conformance::enrich(candidate, assets);
    let mut destination = open(&mut registry, 2, candidate, assets);
    let before = destination.snapshot();
    let old = before.document().data();
    assert_ne!(data.editor.row_grid, old.editor.row_grid);
    assert_ne!(data.transport.default_tempo, old.transport.default_tempo);
    assert_ne!(data.transport.tempo_changes, old.transport.tempo_changes);
    assert_ne!(data.transport.default_meter, old.transport.default_meter);
    assert_ne!(data.transport.meter_changes, old.transport.meter_changes);
    assert_ne!(data.transport.loop_region, old.transport.loop_region);

    let old_master = old.master.id;
    let old_master_graph = old.master.effects.id;
    let plan = destination
        .plan_copy_identities(source.clone(), all_roots(data))
        .unwrap();
    let mut bindings = plan.model_bindings().unwrap();
    bindings
        .bind_default_tuning(
            data.instruments[0].id,
            DefaultTuningCopy::FollowDestinationDefault,
        )
        .unwrap();
    let policies = CopyPolicies {
        project: RootProjectIntentCopy::CopySource,
        master: MasterBusCopy::ReplaceSelectedSource,
        clock: TransportClockCopy::CopySource,
        editor: EditorProjectIntentCopy::CopySource,
    };
    let prepared = destination
        .prepare_copy(&plan, &bindings, policies, limits())
        .unwrap();
    assert!(destination.is_current(&before));
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot().document();
    let new = current.data();
    assert_eq!(new.metadata, data.metadata);
    assert_eq!(new.editor.row_grid, data.editor.row_grid);
    assert_eq!(
        new.transport.default_tempo.as_f64().to_bits(),
        data.transport.default_tempo.as_f64().to_bits()
    );
    assert_eq!(new.transport.tempo_changes, data.transport.tempo_changes);
    assert_eq!(new.transport.default_meter, data.transport.default_meter);
    assert_eq!(new.transport.meter_changes, data.transport.meter_changes);
    assert_eq!(new.transport.loop_region, data.transport.loop_region);

    assert_eq!(new.seed, None);
    assert_eq!(new.default_glide, data.default_glide);
    assert_eq!(new.default_tuning, mapped(&plan, data.default_tuning));
    assert_eq!(new.master.id, mapped(&plan, data.master.id));
    assert_ne!(new.master.id, old_master);
    assert_eq!(
        new.instruments.len(),
        old.instruments.len() + data.instruments.len()
    );
    assert_eq!(new.returns.len(), old.returns.len() + data.returns.len());
    assert_eq!(new.tracks.len(), old.tracks.len() + data.tracks.len());
    assert_eq!(new.patterns.len(), old.patterns.len() + data.patterns.len());
    assert_eq!(new.note_graphs.len(), data.note_graphs.len());
    assert_eq!(new.automation_clips.len(), data.automation_clips.len());
    assert_eq!(new.placements.len(), data.placements.len());
    assert_eq!(
        new.automation.len(),
        old.automation.len() + data.automation.len()
    );
    assert_eq!(
        new.transport.sections.len(),
        old.transport.sections.len() + data.transport.sections.len()
    );
    assert_eq!(new.tunings.len(), old.tunings.len() + data.tunings.len());
    assert_eq!(
        new.sampling.samples().len(),
        old.sampling.samples().len() + data.sampling.samples().len()
    );
    assert_eq!(
        new.sampling.maps().len(),
        old.sampling.maps().len() + data.sampling.maps().len()
    );
    assert_eq!(&new.instruments[..old.instruments.len()], &old.instruments);
    assert_eq!(&new.returns[..old.returns.len()], &old.returns);
    assert_eq!(&new.tracks[..old.tracks.len()], &old.tracks);
    assert_eq!(&new.automation[..old.automation.len()], &old.automation);
    assert!(
        new.editor
            .layouts
            .iter()
            .all(|l| l.scope.graph() != Some(old_master_graph))
    );
    assert_eq!(
        new.editor.layouts.len(),
        old.editor.layouts.len() - 1 + data.editor.layouts.len()
    );
    assert_eq!(
        new.editor.focused_instrument,
        Some(mapped(&plan, data.instruments[0].id))
    );
    assert_eq!(
        new.editor.note_lanes.len(),
        old.editor.note_lanes.len() + data.editor.note_lanes.len()
    );
    let instrument = new
        .instruments
        .iter()
        .find(|i| i.id == mapped(&plan, data.instruments[0].id))
        .unwrap();
    assert_eq!(
        instrument.performance.tuning,
        TuningSelection::ProjectDefault {}
    );
    assert_eq!(
        instrument.performance.glide_override,
        data.instruments[0].performance.glide_override
    );
    let census = current.identity_table().unwrap();
    for (source_id, destination_id) in plan.mappings() {
        assert_ne!(source_id, destination_id);
        assert!(
            census
                .owned_closure([destination_id])
                .unwrap()
                .entities()
                .any(|id| id == destination_id)
        );
    }
    assert!(matches!(
        census.require(old_master),
        Err(IdentityTableError::Missing(_))
    ));
    assert!(source_owner.is_current(&source));
    drop(bindings);
    drop(plan);
    drop(source);
    drop(source_owner);
    for (id, encoding, bytes) in expected_assets {
        assert_eq!(
            publication
                .snapshot()
                .assets()
                .get(id, encoding)
                .unwrap()
                .bytes(),
            bytes
        );
    }
}
#[test]
fn binding_consumption_is_operation_local_and_reusable_after_refusal() {
    let (mut candidate, assets) = fixture();
    candidate.instruments[0].performance.tuning = TuningSelection::ProjectDefault {};
    let mut registry = registry();
    let source_owner = open(&mut registry, 3, candidate, assets);
    let source = source_owner.snapshot();
    let data = source.document().data();
    let (candidate, assets) = destination_fixture();
    let mut destination = open(&mut registry, 4, candidate, assets);
    let before = destination.snapshot();
    let plan = destination
        .plan_copy_identities(source.clone(), instance_roots(data))
        .unwrap();
    let mut bindings = partial_bindings(&plan);
    bindings
        .bind(data.default_tuning, before.document().data().default_tuning)
        .unwrap();
    let mut source_policy = policies();
    source_policy.project = RootProjectIntentCopy::CopySource;
    let mut too_small = limits();
    too_small.prepared_document_bytes = CopyByteCount::new(0);
    assert!(matches!(
        destination.prepare_copy(&plan, &bindings, source_policy, too_small),
        Err(CopyModelError::Admission(
            CopyAdmissionError::PreparedDocumentBytes { .. }
        ))
    ));
    assert!(destination.is_current(&before));
    assert!(
        matches!(destination.prepare_copy(&plan,&bindings,policies(),limits()),Err(CopyModelError::UnusedReferenceBinding(id))if id==EntityIdentity::of(data.default_tuning))
    );
    assert!(destination.is_current(&before));
    let prepared = destination
        .prepare_copy(&plan, &bindings, source_policy, limits())
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let new = publication
        .snapshot()
        .document()
        .data()
        .instruments
        .last()
        .unwrap();
    assert_eq!(new.performance.tuning, TuningSelection::ProjectDefault {});
    assert_eq!(new.performance.sidechain, None);
}

fn unchanged(
    owner: &DocumentRevisionOwner,
    before: &perty_project::authoring::revision::ProjectSnapshot,
) {
    let current = owner.snapshot();
    assert_eq!(current.revision(), before.revision());
    assert!(owner.is_current(before));
    assert!(std::ptr::eq(current.document(), before.document()));
    assert!(std::ptr::eq(current.assets(), before.assets()));
    assert_eq!(
        current.document().data().allocation,
        before.document().data().allocation
    );
}
#[test]
fn custody_and_required_bindings_do_not_infer_equal_namespace_or_raw_tokens() {
    let (candidate, assets) = fixture();
    let mut sources = registry();
    let source_owner = open(&mut sources, 7, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = fixture();
    let mut destinations = registry();
    let mut destination = open(&mut destinations, 7, candidate, assets);
    let before = destination.snapshot();
    assert_eq!(source.revision(), before.revision());
    assert_eq!(
        source.document().data().allocation,
        before.document().data().allocation
    );
    let plan = destination
        .plan_copy_identities(source.clone(), instance_roots(source.document().data()))
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    assert!(
        matches!(destination.prepare_copy(&plan,&bindings,policies(),limits()),Err(CopyModelError::Reference(perty_project::authoring::copy::CopyReferenceError::MissingBinding(id)))if id==EntityIdentity::of(source.document().data().default_tuning))
    );
    unchanged(&destination, &before);
    let empty = destination
        .plan_copy_identities(source.clone(), [])
        .unwrap();
    let empty_bindings = empty.model_bindings().unwrap();
    assert!(matches!(
        source_owner.prepare_copy(&empty, &empty_bindings, policies(), limits()),
        Err(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        ))
    ));
    let current = destination.snapshot();
    let mut candidate = current.document().candidate();
    candidate.metadata.description = "Concurrent canary".into();
    let prepared = destination
        .prepare(
            current.revision().expected(),
            candidate,
            current.assets().clone(),
        )
        .unwrap();
    let canary = destination.commit(prepared).unwrap();
    assert!(matches!(
        destination.prepare_copy(&empty, &empty_bindings, policies(), limits()),
        Err(CopyModelError::Plan(
            CopyIdentityError::DestinationNotCurrent
        ))
    ));
    unchanged(&destination, canary.snapshot());
}
#[test]
fn unsupported_child_and_master_policy_mismatch_never_advance_allocation() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 8, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = destination_fixture();
    let destination = open(&mut registry, 9, candidate, assets);
    let before = destination.snapshot();
    let data = source.document().data();
    let node = data.instruments[0].patch.graph.nodes[0].id;
    let orphan = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(node)])
        .unwrap();
    assert!(
        matches!(destination.prepare_copy(&orphan,&orphan.model_bindings().unwrap(),policies(),limits()),Err(CopyModelError::MissingCopiedEntity(id))if id==EntityIdentity::of(mapped(&orphan,node)))
    );
    unchanged(&destination, &before);
    let master = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(data.master.id)])
        .unwrap();
    assert!(
        matches!(destination.prepare_copy(&master,&master.model_bindings().unwrap(),policies(),limits()),Err(CopyModelError::MasterReplacementRequired(id))if id==data.master.id)
    );
    let empty = destination
        .plan_copy_identities(source.clone(), [])
        .unwrap();
    let mut replacement = policies();
    replacement.master = MasterBusCopy::ReplaceSelectedSource;
    assert!(
        matches!(destination.prepare_copy(&empty,&empty.model_bindings().unwrap(),replacement,limits()),Err(CopyModelError::MasterNotSelected(id))if id==data.master.id)
    );
    unchanged(&destination, &before);
}

#[test]
fn all_current_entities_can_duplicate_within_the_same_document() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 17, candidate, assets);
    let before = owner.snapshot();
    let old = before.document().data();
    let plan = owner
        .plan_copy_identities(before.clone(), all_roots(old))
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    let mut policy = policies();
    policy.master = MasterBusCopy::ReplaceSelectedSource;
    let prepared = owner
        .prepare_copy(&plan, &bindings, policy, limits())
        .unwrap();
    unchanged(&owner, &before);
    let publication = owner.commit(prepared).unwrap();
    assert_eq!(publication.effect(), SnapshotEffect::Published);
    let current = publication.snapshot().document();
    assert_eq!(
        current.data().allocation.namespace(),
        old.allocation.namespace()
    );
    assert_eq!(current.data().instruments.len(), 2 * old.instruments.len());
    assert_eq!(current.data().patterns.len(), 2 * old.patterns.len());
    assert_eq!(current.data().note_graphs.len(), 2 * old.note_graphs.len());
    assert_eq!(
        current.data().editor.layouts.len(),
        2 * old.editor.layouts.len() - 1
    );
    assert_eq!(current.data().master.id, mapped(&plan, old.master.id));
    assert_eq!(current.data().default_tuning, old.default_tuning);
    let census = current.identity_table().unwrap();
    for (source, target) in plan.mappings() {
        assert_ne!(source, target);
        assert!(
            census
                .owned_closure([target])
                .unwrap()
                .entities()
                .any(|id| id == target)
        );
    }
}
#[test]
fn empty_equal_value_policies_remain_unchanged_and_prepared_commits_check_epoch() {
    let (candidate, assets) = fixture();
    let mut registry = registry();
    let mut owner = open(&mut registry, 18, candidate, assets);
    let before = owner.snapshot();
    let plan = owner.plan_copy_identities(before.clone(), []).unwrap();
    let bindings = plan.model_bindings().unwrap();
    for source_values in [false, true] {
        let mut policy = policies();
        if source_values {
            policy.project = RootProjectIntentCopy::CopySource;
            policy.clock = TransportClockCopy::CopySource;
            policy.editor = EditorProjectIntentCopy::CopySource;
        }
        let prepared = owner
            .prepare_copy(&plan, &bindings, policy, limits())
            .unwrap();
        assert_eq!(
            owner.commit(prepared).unwrap().effect(),
            SnapshotEffect::Unchanged
        );
        unchanged(&owner, &before);
    }
    let prepared_copy = owner
        .prepare_copy(&plan, &bindings, policies(), limits())
        .unwrap();
    let mut candidate = before.document().candidate();
    candidate.metadata.description = "Commit-epoch canary".into();
    let canary = owner
        .prepare(
            before.revision().expected(),
            candidate,
            before.assets().clone(),
        )
        .unwrap();
    let publication = owner.commit(canary).unwrap();
    assert!(matches!(
        owner.commit(prepared_copy),
        Err(perty_project::authoring::revision::RevisionError::StaleRevision { .. })
    ));
    unchanged(&owner, publication.snapshot());
}
#[test]
fn master_replacement_leaves_unrelated_incoming_references_to_validate() {
    let (candidate, assets) = all_fixture();
    let mut registry = registry();
    let source_owner = open(&mut registry, 19, candidate, assets);
    let source = source_owner.snapshot();
    let (candidate, assets) = destination_fixture();
    let (mut candidate, assets) = copy_bus_conformance::enrich(candidate, assets);
    let old_master = candidate.master.id;
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    candidate.automation.push(ProjectAutomationLane {
        id: mint(&mut batch),
        target: AbsoluteTarget {
            owner: TargetOwner::Bus(old_master),
            parameter: key("volume").into(),
        },
        points: points(),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let destination = open(&mut registry, 20, candidate, assets);
    let before = destination.snapshot();
    let data = source.document().data();
    let roots = std::iter::once(EntityIdentity::of(data.master.id)).chain(
        data.editor
            .layouts
            .iter()
            .filter(|l| l.scope.graph() == Some(data.master.effects.id))
            .map(|l| EntityIdentity::of(l.id)),
    );
    let plan = destination
        .plan_copy_identities(source.clone(), roots)
        .unwrap();
    let bindings = plan.model_bindings().unwrap();
    let mut policy = policies();
    policy.master = MasterBusCopy::ReplaceSelectedSource;
    let CopyModelError::Publication(error) = destination
        .prepare_copy(&plan, &bindings, policy, limits())
        .unwrap_err()
    else {
        panic!()
    };
    let perty_project::authoring::revision::RevisionError::Document(error) = *error else {
        panic!()
    };
    assert!(
        matches!(*error,DocumentError::Reference{field:"target.bus",error:IdentityTableError::Missing(id)}if id==EntityIdentity::of(old_master))
    );
    unchanged(&destination, &before);
}
#[test]
fn asset_encoding_conflict_refuses_the_complete_path_without_retaining_partial_data() {
    let (candidate, assets) = destination_fixture();
    let old_pcm = assets
        .iter()
        .find(|a| a.encoding() == perty_project::assets::AssetEncoding::PcmF32LeV1)
        .unwrap()
        .bytes()
        .to_vec();
    let (mut source_candidate, source_assets, samples, _) =
        copy_sampling_conformance::rich(&old_pcm);
    source_candidate.metadata.name = "Valid source bytes conflict with destination PCM role".into();
    let mut registry = registry();
    let source_owner = open(&mut registry, 21, source_candidate, source_assets);
    let source = source_owner.snapshot();
    let mut destination = open(&mut registry, 22, candidate, assets);
    let before = destination.snapshot();
    let conflicting = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(samples[0])])
        .unwrap();
    assert!(matches!(
        destination.prepare_copy(
            &conflicting,
            &conflicting.model_bindings().unwrap(),
            policies(),
            limits()
        ),
        Err(CopyModelError::Asset(
            perty_project::assets::AssetError::EncodingMismatch { .. }
        ))
    ));
    unchanged(&destination, &before);
    let clean = destination
        .plan_copy_identities(source.clone(), [EntityIdentity::of(samples[1])])
        .unwrap();
    let prepared = destination
        .prepare_copy(
            &clean,
            &clean.model_bindings().unwrap(),
            policies(),
            limits(),
        )
        .unwrap();
    assert_eq!(
        destination.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
}
