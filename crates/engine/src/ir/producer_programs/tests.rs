use super::*;
#[test]
fn invalid_periods_and_duplicate_targets_refuse_and_bounds_include_initialization() {
    let entry = RuntimeParameterEntry::new(
        NodeId::new(1),
        ParameterId::FIRST,
        FrameCount::new(0),
        ParameterValue::ONE,
    );
    let program = |period, entries| {
        RuntimeParameterProgram::new(RuntimeProgramId::new(1), FrameCount::new(period), entries)
    };
    assert!(matches!(
        program(0, vec![entry]),
        Err(ProducerProgramError::Phase)
    ));
    assert!(matches!(
        program(1, vec![entry, entry]),
        Err(ProducerProgramError::Duplicate)
    ));
    assert!(matches!(
        program(1, vec![]),
        Err(ProducerProgramError::Empty)
    ));
    assert!(
        InternalProducerDeclaration::periodic_delay_clear(
            NodeId::new(1),
            FrameCount::new(0),
            FrameCount::new(0)
        )
        .is_err()
    );
    assert!(
        InternalProducerDeclaration::periodic_delay_clear(
            NodeId::new(1),
            FrameCount::new(2),
            FrameCount::new(2)
        )
        .is_err()
    );
    assert_eq!(
        program(1, vec![entry]).unwrap().destination_occupancy(),
        EventCount::measured(65)
    );
    assert_eq!(
        InternalProducerDeclaration::periodic_delay_clear(
            NodeId::new(1),
            FrameCount::new(22),
            FrameCount::new(21)
        )
        .unwrap()
        .per_quantum(),
        EventCount::measured(3)
    );
}
