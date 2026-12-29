//! Indexed-policy boundaries.
use super::*;

#[test]
fn indexed_cells_keep_aliases_and_refuse_columns_before_the_next_row() {
    let plan = grouped_plan();
    let policy = GroupPolicy::prepare(&plan).unwrap().unwrap();
    assert_eq!(policy.producers, 2);
    assert_eq!(policy.lookup.len(), plan.note_targets().len() * 2);
    let _: &Vec<Option<LogicalInstrumentIdentity>> = &policy.targets;
    let _: &Vec<Option<Range>> = &policy.lookup;
    for node in [2, 22] {
        let note = plan.resolve_note(NodeId::new(node)).unwrap();
        assert_eq!(
            policy.note_range(ProducerId::new(0), note).unwrap(),
            Range { start: 0, len: 1 }
        );
        assert_eq!(
            policy.note_range(ProducerId::new(1), note).unwrap(),
            Range { start: 2, len: 1 }
        );
    }
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    assert_eq!(
        policy.note_range(ProducerId::new(0), b).unwrap(),
        Range { start: 1, len: 1 }
    );
    assert!(matches!(
        policy.note_range(ProducerId::new(1), b),
        Err(IdentityError::GroupNotGranted { .. })
    ));
    let other = grouped_plan();
    let foreign = other.resolve_note(NodeId::new(2)).unwrap();
    let observed = crate::tests::render_allocation::count_allocs(|| {
        for node in [2, 12, 22] {
            let note = plan.resolve_note(NodeId::new(node)).unwrap();
            for column in [2, u16::MAX] {
                assert!(matches!(
                    policy.note_range(ProducerId::new(column), note),
                    Err(IdentityError::GroupNotGranted { .. })
                ));
            }
        }
        // Wrong plan wins over the invalid producer column, as before indexing.
        assert!(matches!(
            policy.note_range(ProducerId::new(2), foreign),
            Err(IdentityError::GroupTarget { .. })
        ));
    });
    assert_eq!(observed, 0);
    let empty = GroupPolicy {
        plan: plan.id(),
        targets: vec![Some(instrument(1))],
        producers: 0,
        lookup: Vec::new(),
    };
    assert!(matches!(
        empty.note_range(ProducerId::new(0), crate::plan::NoteSlot::new(plan.id(), 0)),
        Err(IdentityError::GroupNotGranted { .. })
    ));
}
