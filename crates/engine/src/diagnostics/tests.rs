use super::*;

#[test]
fn counters_start_at_zero_and_saturate_rather_than_wrap() {
    let mut report = DiagnosticsReport::default();
    assert_eq!(report.late_events(), 0);
    assert!(!report.needs_reprepare());

    report.count_late_event();
    assert_eq!(report.late_events(), 1);

    report.late_events = u64::MAX;
    report.count_late_event();
    assert_eq!(
        report.late_events(),
        u64::MAX,
        "a counter must saturate: wrapping to zero would read as 'nothing happened'"
    );
}

#[test]
fn the_pre_epoch_counter_exists_and_stays_at_zero_in_this_phase() {
    // Published, never incremented here. Phase 3's ingress mapper is what can
    // observe a pre-zero stamp at all.
    let report = DiagnosticsReport::default();
    assert_eq!(report.pre_epoch_clamps(), 0);
}

#[test]
fn a_limit_refusal_names_the_field_both_amounts_and_the_object() {
    use crate::ir::NodeId;
    use crate::quantities::NodeCount;

    let error = CompileError::LimitExceeded {
        field: ResourceField::MaxNodes,
        requested: ResourceAmount::Nodes(NodeCount::measured(5)),
        available: ResourceAmount::Nodes(NodeCount::measured(4)),
        responsible: IrObject::Node(NodeId::new(3)),
    };
    let rendered = error.to_string();
    for expected in ["max_nodes", "5 nodes", "4 nodes", "node 3"] {
        assert!(
            rendered.contains(expected),
            "a refusal must name {expected}; it said {rendered:?}"
        );
    }
}
