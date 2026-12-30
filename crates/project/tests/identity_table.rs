use perty_project::{
    identity::{AllocationState, NodeId, PatchId, ProjectNamespace, TrackId},
    identity_table::{
        EntityDeclaration as Declaration, EntityIdentity, EntityOwner, IdentityTable,
        IdentityTableError,
    },
};

fn allocation() -> AllocationState {
    serde_json::from_str(r#"{"namespace":"00000000000000000000000000000001","high_water":"10"}"#)
        .unwrap()
}

#[test]
fn reference_resolution_is_independent_of_traversal_order() {
    let patch = PatchId::try_from(1).unwrap();
    let node = NodeId::try_from(2).unwrap();
    let declarations = [Declaration::root(patch), Declaration::owned(node, patch)];
    for order in [declarations, [declarations[1], declarations[0]]] {
        let table = IdentityTable::validate(&allocation(), order).unwrap();
        table.require(node).unwrap();
        table.require(patch).unwrap();
        table
            .require_owner(node, EntityOwner::Entity(EntityIdentity::of(patch)))
            .unwrap();
        assert_eq!(
            table.namespace(),
            "00000000000000000000000000000001"
                .parse::<ProjectNamespace>()
                .unwrap()
        );
    }
}

#[test]
fn ordinal_uniqueness_is_global_across_kinds_and_owners() {
    let patch = PatchId::try_from(1).unwrap();
    let node = NodeId::try_from(1).unwrap();
    for declarations in [
        [Declaration::root(patch), Declaration::root(patch)],
        [Declaration::root(patch), Declaration::owned(node, patch)],
    ] {
        assert!(matches!(
            IdentityTable::validate(&allocation(), declarations),
            Err(IdentityTableError::Duplicate { .. })
        ));
    }
}

#[test]
fn a_reference_cannot_reinterpret_another_kinds_ordinal() {
    let patch = PatchId::try_from(1).unwrap();
    let table = IdentityTable::validate(&allocation(), [Declaration::root(patch)]).unwrap();
    assert!(matches!(
        table.require(TrackId::try_from(1).unwrap()),
        Err(IdentityTableError::KindMismatch { .. })
    ));
    assert!(matches!(
        table.require(NodeId::try_from(2).unwrap()),
        Err(IdentityTableError::Missing(_))
    ));
}

#[test]
fn undeclared_and_wrong_kind_owners_are_rejected() {
    let patch = PatchId::try_from(1).unwrap();
    let node = NodeId::try_from(2).unwrap();
    assert!(matches!(
        IdentityTable::validate(&allocation(), [Declaration::owned(node, patch)]),
        Err(IdentityTableError::Missing(_))
    ));
    assert!(matches!(
        IdentityTable::validate(
            &allocation(),
            [
                Declaration::root(patch),
                Declaration::owned(node, TrackId::try_from(1).unwrap())
            ]
        ),
        Err(IdentityTableError::KindMismatch { .. })
    ));
}

#[test]
fn exact_ownership_rejects_a_valid_entity_from_another_patch() {
    let first = PatchId::try_from(1).unwrap();
    let second = PatchId::try_from(2).unwrap();
    let node = NodeId::try_from(3).unwrap();
    let table = IdentityTable::validate(
        &allocation(),
        [
            Declaration::root(first),
            Declaration::root(second),
            Declaration::owned(node, first),
        ],
    )
    .unwrap();
    assert!(matches!(
        table.require_owner(node, EntityOwner::Entity(EntityIdentity::of(second))),
        Err(IdentityTableError::OwnerMismatch { .. })
    ));
}

#[test]
fn self_and_indirect_ownership_cycles_are_rejected() {
    let first = NodeId::try_from(1).unwrap();
    let second = NodeId::try_from(2).unwrap();
    for declarations in [
        vec![Declaration::owned(first, first)],
        vec![
            Declaration::owned(first, second),
            Declaration::owned(second, first),
        ],
    ] {
        assert!(matches!(
            IdentityTable::validate(&allocation(), declarations),
            Err(IdentityTableError::OwnershipCycle(_))
        ));
    }
}

#[test]
fn allocation_ceiling_is_checked_without_requiring_contiguous_survivors() {
    assert!(matches!(
        IdentityTable::validate(
            &allocation(),
            [Declaration::root(NodeId::try_from(11).unwrap())]
        ),
        Err(IdentityTableError::BeyondHighWater(_))
    ));
    let sparse = IdentityTable::validate(
        &allocation(),
        [Declaration::root(NodeId::try_from(10).unwrap())],
    )
    .unwrap();
    sparse.require(NodeId::try_from(10).unwrap()).unwrap();
    let empty = IdentityTable::validate(&allocation(), []).unwrap();
    assert!(matches!(
        empty.require(NodeId::try_from(10).unwrap()),
        Err(IdentityTableError::Missing(_))
    ));
}

#[test]
fn an_identity_reads_as_words_in_messages() {
    let node = EntityIdentity::of(NodeId::try_from(42).unwrap());
    assert_eq!(node.to_string(), "Node 42");
    assert_eq!(
        perty_project::identity::EntityKind::AutomationLane.name(),
        "Automation lane"
    );
}
