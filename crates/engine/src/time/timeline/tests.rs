use super::*;

#[test]
fn linear_mapping_preserves_missing_positions_and_checked_exhaustion() {
    let last = QuantumOffset::new(63).unwrap();
    assert_eq!(QuantumTimeline::linear(None).position_at(last), None);
    assert_eq!(
        QuantumTimeline::linear(Some(PlanPosition::new(10))).position_at(last),
        Some(PlanPosition::new(73))
    );
    let end = QuantumTimeline::linear(Some(PlanPosition::new(u64::MAX)));
    assert_eq!(
        end.position_at(QuantumOffset::ZERO),
        Some(PlanPosition::new(u64::MAX))
    );
    assert_eq!(end.position_at(last), None);
}
