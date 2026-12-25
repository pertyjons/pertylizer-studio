use super::*;
use crate::identity::*;
use crate::identity_table::EntityDeclaration;
use std::collections::BTreeSet;

fn all_kinds() -> (AllocationState, OwnedEntityClosure) {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([1; 16])));
    let mut batch = authority.begin();
    let mut declarations = vec![];
    let mut selected = vec![];
    macro_rules! declare {
        ($($id:ident),+ $(,)?) => {$(
            let id = batch.allocate::<$id>().unwrap();
            declarations.push(EntityDeclaration::root(id));
            selected.push(EntityIdentity::of(id));
        )+};
    }
    declare!(
        ScriptStateId,
        PatchId,
        InstrumentId,
        NodeId,
        EdgeId,
        TrackId,
        PlacementId,
        PatternId,
        ClipId,
        AutomationLaneId,
        ChannelId,
        BusId,
        SampleId,
        SampleMapId,
        SampleZoneId,
        GraphId,
        MappingId,
        KeyboardMappingId,
        EditorLayoutId,
        GroupId,
        TuningId,
        SectionId,
        NoteId,
        NodeBindingSlotId
    );
    let allocation = batch.candidate_snapshot(&authority).unwrap();
    let table = IdentityTable::validate(&allocation, declarations).unwrap();
    (allocation, table.owned_closure(selected).unwrap())
}

#[test]
fn every_kind_maps_injectively_in_source_order_with_full_logical_freshness() {
    let (source, closure) = all_kinds();
    for namespace in [source.namespace(), ProjectNamespace::from_bytes([3; 16])] {
        let destination = AllocationState::new(namespace);
        let (mappings, allocation) = stage_mapping(&closure, &source, &destination).unwrap();
        assert_eq!(mappings.len(), 24);
        let destinations: BTreeSet<_> = mappings.values().copied().collect();
        assert_eq!(destinations.len(), 24);
        for (index, (old, new)) in mappings.iter().enumerate() {
            assert_eq!(old.kind(), new.kind());
            let offset = if namespace == source.namespace() {
                24
            } else {
                0
            };
            assert_eq!(
                new.ordinal().as_u64(),
                u64::try_from(index).unwrap() + 1 + offset
            );
            assert_ne!((source.namespace(), *old), (namespace, *new));
        }
        assert_eq!(
            allocation.high_water().as_u64(),
            if namespace == source.namespace() {
                48
            } else {
                24
            }
        );
        assert_eq!(destination.high_water(), AllocationHighWater::EMPTY);
    }
}

#[test]
fn partial_exhaustion_and_empty_selection_never_publish_a_floor() {
    let (source, closure) = all_kinds();
    let destination = AllocationState::new(source.namespace())
        .with_high_water((u64::MAX - 1).to_string().parse().unwrap());
    assert!(matches!(
        stage_mapping(&closure, &source, &destination),
        Err(AllocationError::Exhausted)
    ));
    assert_eq!(destination.high_water().as_u64(), u64::MAX - 1);
    let table = IdentityTable::validate(&source, []).unwrap();
    let empty = table.owned_closure([]).unwrap();
    let source = source.with_high_water(u64::MAX.to_string().parse().unwrap());
    let destination = AllocationState::new(source.namespace());
    let (mappings, allocation) = stage_mapping(&empty, &source, &destination).unwrap();
    assert!(mappings.is_empty());
    assert_eq!(allocation, destination);
}
