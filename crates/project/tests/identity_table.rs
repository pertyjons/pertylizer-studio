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
fn owned_closure_is_transitive_and_excludes_ancestors_siblings_and_other_roots() {
    use perty_project::identity::{GraphId, InstrumentId, ScriptStateId};
    let instrument = InstrumentId::try_from(1).unwrap();
    let patch = PatchId::try_from(2).unwrap();
    let graph = GraphId::try_from(3).unwrap();
    let node = NodeId::try_from(4).unwrap();
    let state = ScriptStateId::try_from(5).unwrap();
    let sibling = PatchId::try_from(6).unwrap();
    let track = TrackId::try_from(7).unwrap();
    let declarations = [
        Declaration::root(instrument),
        Declaration::owned(patch, instrument),
        Declaration::owned(graph, patch),
        Declaration::owned(node, graph),
        Declaration::owned(state, node),
        Declaration::owned(sibling, instrument),
        Declaration::root(track),
    ];
    let forward = IdentityTable::validate(&allocation(), declarations).unwrap();
    let reverse = IdentityTable::validate(&allocation(), declarations.into_iter().rev()).unwrap();
    let closure = forward.owned_closure([EntityIdentity::of(patch)]).unwrap();
    assert_eq!(closure.namespace(), allocation().namespace());
    assert_eq!(
        closure.roots().collect::<Vec<_>>(),
        [EntityIdentity::of(patch)]
    );
    assert_eq!(
        closure.entities().collect::<Vec<_>>(),
        [
            EntityIdentity::of(patch),
            EntityIdentity::of(graph),
            EntityIdentity::of(node),
            EntityIdentity::of(state),
        ]
    );
    assert!(closure.contains(patch));
    assert!(closure.contains(state));
    assert!(!closure.contains(instrument));
    assert!(!closure.contains(sibling));
    assert!(!closure.contains(track));
    assert!(!closure.contains(NodeId::try_from(patch.as_u64()).unwrap()));
    assert_eq!(
        closure,
        reverse.owned_closure([EntityIdentity::of(patch)]).unwrap()
    );
}

#[test]
fn overlapping_selections_have_one_minimal_attachment_frontier() {
    let parent = PatchId::try_from(1).unwrap();
    let middle = NodeId::try_from(2).unwrap();
    let leaf = NodeId::try_from(3).unwrap();
    let separate = TrackId::try_from(4).unwrap();
    let table = IdentityTable::validate(
        &allocation(),
        [
            Declaration::root(parent),
            Declaration::owned(middle, parent),
            Declaration::owned(leaf, middle),
            Declaration::root(separate),
        ],
    )
    .unwrap();
    let identities = [
        EntityIdentity::of(leaf),
        EntityIdentity::of(parent),
        EntityIdentity::of(middle),
        EntityIdentity::of(parent),
        EntityIdentity::of(separate),
    ];
    let closure = table.owned_closure(identities).unwrap();
    assert_eq!(closure.entities().count(), 4);
    assert_eq!(
        closure.roots().collect::<Vec<_>>(),
        [EntityIdentity::of(parent), EntityIdentity::of(separate)]
    );
    assert_eq!(
        closure,
        table.owned_closure(identities.into_iter().rev()).unwrap()
    );
    let gap = table
        .owned_closure([EntityIdentity::of(leaf), EntityIdentity::of(middle)])
        .unwrap();
    assert_eq!(
        gap.roots().collect::<Vec<_>>(),
        [EntityIdentity::of(middle)]
    );
    assert_eq!(gap.entities().count(), 2);
}

#[test]
fn closure_rejects_wrong_kind_and_missing_selection_without_changing_the_table() {
    let parent = PatchId::try_from(1).unwrap();
    let node = NodeId::try_from(2).unwrap();
    let table = IdentityTable::validate(
        &allocation(),
        [Declaration::root(parent), Declaration::owned(node, parent)],
    )
    .unwrap();
    let before = table.owned_closure([EntityIdentity::of(parent)]).unwrap();
    assert!(matches!(
        table.owned_closure([
            EntityIdentity::of(parent),
            EntityIdentity::of(TrackId::try_from(2).unwrap())
        ]),
        Err(IdentityTableError::KindMismatch { .. })
    ));
    assert!(matches!(
        table.owned_closure([
            EntityIdentity::of(parent),
            EntityIdentity::of(NodeId::try_from(9).unwrap())
        ]),
        Err(IdentityTableError::Missing(_))
    ));
    assert_eq!(
        before,
        table.owned_closure([EntityIdentity::of(parent)]).unwrap()
    );
    let empty = table.owned_closure([]).unwrap();
    assert_eq!(empty.roots().count(), 0);
    assert_eq!(empty.entities().count(), 0);
}

#[test]
fn deep_owned_closure_reaches_every_descendant_and_excludes_other_roots() {
    let allocation: AllocationState = serde_json::from_str(
        r#"{"namespace":"00000000000000000000000000000001","high_water":"20001"}"#,
    )
    .unwrap();
    let root = NodeId::try_from(1).unwrap();
    let mut declarations = vec![Declaration::root(root)];
    for ordinal in 2..=20_000 {
        declarations.push(Declaration::owned(
            NodeId::try_from(ordinal).unwrap(),
            NodeId::try_from(ordinal - 1).unwrap(),
        ));
    }
    declarations.push(Declaration::root(NodeId::try_from(20_001).unwrap()));
    let table = IdentityTable::validate(&allocation, declarations.into_iter().rev()).unwrap();
    let closure = table.owned_closure([EntityIdentity::of(root)]).unwrap();
    assert_eq!(closure.entities().count(), 20_000);
    assert_eq!(
        closure.roots().collect::<Vec<_>>(),
        [EntityIdentity::of(root)]
    );
    assert!(!closure.contains(NodeId::try_from(20_001).unwrap()));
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
