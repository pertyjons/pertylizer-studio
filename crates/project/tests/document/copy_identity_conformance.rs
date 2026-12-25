use super::*;
use perty_project::authoring::{
    copy::CopyIdentityError,
    revision::{DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry},
};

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
fn registry() -> OpenInstanceRegistry {
    OpenInstanceRegistry::new(OpenInstanceCount::new(16))
}
fn raised(mut candidate: ProjectCandidate, high_water: u64) -> ProjectCandidate {
    candidate.allocation = serde_json::from_value(json!({"namespace":candidate.allocation.namespace().to_string(),"high_water":high_water.to_string()})).unwrap();
    candidate
}

#[test]
fn pinned_source_owned_mapping_is_typed_deterministic_and_unpublished() {
    let (candidate, assets, node) = saved_script_fixture();
    let mut registry = registry();
    let mut source = open(&mut registry, 1, candidate.clone(), assets.clone());
    let destination = open(&mut registry, 2, candidate, assets);
    let captured = source.snapshot();
    let before = destination.snapshot();
    let root = captured.document().data().instruments[0].id;
    let first = destination
        .plan_copy_identities(captured.clone(), [EntityIdentity::of(root)])
        .unwrap();
    let second = destination
        .plan_copy_identities(
            captured.clone(),
            [EntityIdentity::of(node), EntityIdentity::of(root)],
        )
        .unwrap();
    assert_eq!(
        first.mappings().collect::<Vec<_>>(),
        second.mappings().collect::<Vec<_>>()
    );
    let qualified = first.qualify_owned(node).unwrap();
    let mapped: NodeId = first.remap_owned(&qualified).unwrap();
    assert!(mapped.as_u64() > captured.document().data().allocation.high_water().as_u64());
    let state = script_definition(captured.document().data(), node).state();
    let new_state: ScriptStateId = first
        .remap_owned(&first.qualify_owned(state).unwrap())
        .unwrap();
    assert_ne!(new_state.as_u64(), mapped.as_u64());
    assert!(matches!(
        second.remap_owned(&qualified),
        Err(CopyIdentityError::ForeignSourceToken)
    ));
    assert!(matches!(
        first.qualify_owned(captured.document().data().default_tuning),
        Err(CopyIdentityError::External(_))
    ));
    assert!(matches!(
        first.qualify_owned(TrackId::try_from(node.as_u64()).unwrap()),
        Err(CopyIdentityError::Identity(
            IdentityTableError::KindMismatch { .. }
        ))
    ));
    assert!(matches!(
        first.qualify_owned(NodeId::try_from(u64::MAX).unwrap()),
        Err(CopyIdentityError::Identity(IdentityTableError::Missing(_)))
    ));
    let original_bytes = serde_json::to_vec(captured.document()).unwrap();
    let mut edit = captured.document().candidate();
    edit.metadata.name = "Later source".into();
    edit = raised(
        edit,
        captured.document().data().allocation.high_water().as_u64() + 100,
    );
    let prepared = source
        .prepare(
            captured.revision().expected(),
            edit,
            captured.assets().clone(),
        )
        .unwrap();
    let publication = source.commit(prepared).unwrap();
    assert_eq!(
        publication.effect(),
        perty_project::authoring::revision::SnapshotEffect::Published
    );
    assert_eq!(
        publication.snapshot().document().data().metadata.name,
        "Later source"
    );
    assert_eq!(
        publication
            .snapshot()
            .document()
            .data()
            .allocation
            .high_water()
            .as_u64(),
        captured.document().data().allocation.high_water().as_u64() + 100
    );
    assert!(source.is_current(publication.snapshot()));
    drop(source);
    let historical = destination
        .plan_copy_identities(captured.clone(), [EntityIdentity::of(root)])
        .unwrap();
    assert_eq!(
        historical.mappings().collect::<Vec<_>>(),
        first.mappings().collect::<Vec<_>>()
    );
    assert_eq!(
        serde_json::to_vec(first.source().document()).unwrap(),
        original_bytes
    );
    for asset in captured.assets().iter() {
        assert_eq!(
            first
                .source()
                .assets()
                .get(asset.id(), asset.encoding())
                .unwrap()
                .bytes(),
            asset.bytes()
        );
    }
    assert_eq!(first.source().revision(), captured.revision());
    first.check_destination(&destination).unwrap();
    assert!(destination.is_current(&before));
    assert_eq!(
        destination.snapshot().document().data().allocation,
        before.document().data().allocation
    );
    drop(first);
    drop(second);
    assert!(destination.is_current(&before));
}

#[test]
fn same_namespace_source_floor_is_captured_and_empty_selection_is_unchanged() {
    let (candidate, assets) = fixture();
    let high = candidate.allocation.high_water().as_u64() + 100;
    let mut registry = registry();
    let source = open(
        &mut registry,
        3,
        raised(candidate.clone(), high),
        assets.clone(),
    );
    let destination = open(&mut registry, 4, candidate.clone(), assets.clone());
    let snapshot = source.snapshot();
    let before = destination.snapshot();
    let root = snapshot.document().data().instruments[0].id;
    let plan = destination
        .plan_copy_identities(snapshot.clone(), [EntityIdentity::of(root)])
        .unwrap();
    assert!(
        plan.mappings()
            .all(|(_, new)| new.ordinal().as_u64() > high)
    );
    let empty = destination.plan_copy_identities(snapshot, []).unwrap();
    assert_eq!(
        empty.candidate_allocation(),
        &before.document().data().allocation
    );
    assert_eq!(empty.mappings().count(), 0);
    assert!(destination.is_current(&before));
    let full = open(&mut registry, 5, raised(candidate, u64::MAX - 1), assets);
    assert!(matches!(
        destination.plan_copy_identities(full.snapshot(), [EntityIdentity::of(root)]),
        Err(CopyIdentityError::Allocation(AllocationError::Exhausted))
    ));
    assert!(destination.is_current(&before));
}

#[test]
fn foreign_owner_with_identical_raw_revision_and_stale_destination_are_refused() {
    let (candidate, assets) = fixture();
    let mut first_registry = registry();
    let mut second_registry = registry();
    let mut destination = open(&mut first_registry, 7, candidate.clone(), assets.clone());
    let foreign = open(&mut second_registry, 7, candidate, assets);
    let snapshot = destination.snapshot();
    assert_eq!(snapshot.revision(), foreign.snapshot().revision());
    let plan = destination
        .plan_copy_identities(
            snapshot.clone(),
            [EntityIdentity::of(
                snapshot.document().data().instruments[0].id,
            )],
        )
        .unwrap();
    assert!(matches!(
        plan.check_destination(&foreign),
        Err(CopyIdentityError::DestinationNotCurrent)
    ));
    let noop = destination
        .prepare(
            snapshot.revision().expected(),
            snapshot.document().candidate(),
            snapshot.assets().clone(),
        )
        .unwrap();
    let publication = destination.commit(noop).unwrap();
    assert_eq!(
        publication.effect(),
        perty_project::authoring::revision::SnapshotEffect::Unchanged
    );
    plan.check_destination(&destination).unwrap();
    let mut changed = snapshot.document().candidate();
    changed.metadata.name = "content-only edit".into();
    let prepared = destination
        .prepare(
            snapshot.revision().expected(),
            changed,
            snapshot.assets().clone(),
        )
        .unwrap();
    let publication = destination.commit(prepared).unwrap();
    assert_eq!(
        publication.effect(),
        perty_project::authoring::revision::SnapshotEffect::Published
    );
    assert!(matches!(
        plan.check_destination(&destination),
        Err(CopyIdentityError::DestinationNotCurrent)
    ));
}
