#[test]
fn epoch_issuance_keeps_zero_origin_and_permanently_refuses_at_the_ceiling() {
    let first = AtomicU32::new(0);
    assert_eq!(issue_epoch_from(&first).unwrap(), StreamEpoch::from_raw(0));
    assert_eq!(issue_epoch_from(&first).unwrap(), StreamEpoch::from_raw(1));
    let counter = AtomicU32::new(u32::MAX - 2);
    assert_eq!(
        issue_epoch_from(&counter).unwrap(),
        StreamEpoch::from_raw(u32::MAX - 2)
    );
    assert_eq!(
        issue_epoch_from(&counter).unwrap(),
        StreamEpoch::from_raw(u32::MAX - 1)
    );
    for _ in 0..16 {
        assert_eq!(
            issue_epoch_from(&counter),
            Err(TimeError::EpochSpaceExhausted)
        );
    }
    assert_eq!(counter.load(Ordering::Relaxed), u32::MAX);
}

use super::*;

#[test]
fn quantum_offset_refuses_a_value_at_or_beyond_the_quantum() {
    let last = u16::try_from(QUANTUM_FRAMES - 1).expect("Q fits u16 by the assertion above");
    assert!(QuantumOffset::new(last).is_ok());
    let at_q = u16::try_from(QUANTUM_FRAMES).expect("Q fits u16 by the assertion above");
    assert_eq!(
        QuantumOffset::new(at_q),
        Err(TimeError::OffsetOutsideQuantum {
            offset: at_q,
            quantum: QUANTUM_FRAMES,
        })
    );
    // The refusal is the point: a clamping constructor would place an event
    // at the wrong sample and type-check.
    assert!(QuantumOffset::new(u16::MAX).is_err());
}

#[test]
fn sample_time_derives_its_quantum_index_and_offset() {
    let quantum = u64::from(QUANTUM_FRAMES);
    let time = SampleTime::new(quantum * 3 + 7);
    assert_eq!(time.quantum_index(), 3);
    assert_eq!(time.quantum_offset().as_u16(), 7);
    assert_eq!(time.quantum_start(), SampleTime::new(quantum * 3));
}

#[test]
fn the_clock_refuses_to_wrap_rather_than_panicking() {
    let last = SampleTime::new(u64::MAX);
    assert_eq!(
        last.checked_advance_quantum(),
        Err(TimeError::ClockExhausted {
            position: u64::MAX,
            frames: u64::from(QUANTUM_FRAMES),
        })
    );
    assert!(SampleTime::ZERO.checked_advance_quantum().is_ok());
}

#[test]
fn subtracting_positions_yields_a_signed_delta() {
    let early = SampleTime::new(10);
    let late = SampleTime::new(74);
    assert_eq!(late.difference(early), Ok(FrameDelta::new(64)));
    // The reversed order is where a `u64` subtraction would produce a
    // position eighteen quintillion frames in the future.
    assert_eq!(early.difference(late), Ok(FrameDelta::new(-64)));
    assert!(
        early
            .difference(late)
            .is_ok_and(|delta| delta.is_negative())
    );
}

#[test]
fn plan_position_subtraction_is_also_signed() {
    let start = PlanPosition::new(48_000);
    let earlier = PlanPosition::new(0);
    assert_eq!(start.difference(earlier), Ok(FrameDelta::new(48_000)));
    assert_eq!(earlier.difference(start), Ok(FrameDelta::new(-48_000)));
}

#[test]
fn a_difference_too_large_to_represent_is_a_fault_rather_than_a_sign_flip() {
    // The case the wrapping form got wrong: a position at the top of the range,
    // measured from zero, came back as one frame in the *past*.
    let far = SampleTime::new(u64::MAX);
    assert_eq!(
        far.difference(SampleTime::ZERO),
        Err(TimeError::DifferenceUnrepresentable {
            later: u64::MAX,
            earlier: 0,
        })
    );
    // The largest representable difference still works, in both directions.
    let edge = SampleTime::new(i64::MAX as u64);
    assert_eq!(
        edge.difference(SampleTime::ZERO),
        Ok(FrameDelta::new(i64::MAX))
    );
    assert_eq!(
        SampleTime::ZERO.difference(edge),
        Ok(FrameDelta::new(-i64::MAX))
    );
    // And `i64::MIN`'s asymmetric magnitude is representable rather than refused.
    let min_edge = SampleTime::new(i64::MAX as u64 + 1);
    assert_eq!(
        SampleTime::ZERO.difference(min_edge),
        Ok(FrameDelta::new(i64::MIN))
    );
}

#[test]
fn plan_position_refuses_to_wrap() {
    assert_eq!(
        PlanPosition::new(u64::MAX).checked_add(FrameCount::QUANTUM),
        Err(TimeError::PlanPositionExhausted {
            position: u64::MAX,
            frames: u64::from(QUANTUM_FRAMES),
        })
    );
}

#[test]
fn an_anchor_maps_plan_positions_forward_only() {
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(1_000));
    assert_eq!(
        anchor.time_of(PlanPosition::new(1_064)),
        Some(SampleTime::new(64))
    );
    assert_eq!(
        anchor.time_of(PlanPosition::new(1_000)),
        Some(SampleTime::ZERO)
    );
    // Before the anchor is a scheduler error, not a clamp to zero.
    assert_eq!(anchor.time_of(PlanPosition::new(999)), None);
}

#[test]
fn locating_tells_a_pre_anchor_position_from_an_unnameable_one() {
    let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(1_000));
    assert_eq!(
        anchor.locate(PlanPosition::new(1_064)),
        Located::At(SampleTime::new(64))
    );
    assert_eq!(anchor.locate(PlanPosition::new(999)), Located::BeforeAnchor);
    // Forward, and too far forward to name.
    assert_eq!(
        anchor.locate(PlanPosition::new(u64::MAX)),
        Located::Unrepresentable
    );

    // **Ordered before subtracted.** This position is further behind the anchor than a
    // signed frame delta can express, so subtracting first would report the clearest
    // pre-anchor case there is as a representation failure — and clause 27 asks for a
    // pre-anchor scheduler error here, not a shrug.
    let far = StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(u64::MAX));
    assert_eq!(far.locate(PlanPosition::ZERO), Located::BeforeAnchor);
    assert_eq!(far.time_of(PlanPosition::ZERO), None);
}

#[test]
fn epochs_strictly_increase_and_are_never_reused() {
    let first = issue_epoch().expect("epoch space is not exhausted in a test process");
    let second = issue_epoch().expect("epoch space is not exhausted in a test process");
    let third = issue_epoch().expect("epoch space is not exhausted in a test process");
    assert!(first < second && second < third);
}

#[test]
fn ingress_provenance_is_what_the_forward_horizon_binds() {
    assert!(TimeSource::Hardware.is_ingress());
    assert!(TimeSource::Arrival.is_ingress());
    // A compiled list spans the whole piece; measuring it against a horizon
    // meant for live input would reject most of a song.
    assert!(!TimeSource::Compiled.is_ingress());
}

#[test]
fn frame_counts_span_whole_quanta_rounding_up() {
    assert_eq!(FrameCount::ZERO.quanta_spanned(), 0);
    assert_eq!(FrameCount::new(1).quanta_spanned(), 1);
    assert_eq!(FrameCount::QUANTUM.quanta_spanned(), 1);
    assert_eq!(
        FrameCount::new(u64::from(QUANTUM_FRAMES) + 1).quanta_spanned(),
        2
    );
}
