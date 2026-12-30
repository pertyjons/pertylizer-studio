//! Transport activation's own checks: the sequence, the loop interval, and the exchange.
//!
//! The parts that need a renderer are in the integration suite; these are the value types,
//! where a property can be pinned without building a stream.

use super::*;

#[test]
fn a_sequence_changes_only_by_being_taken_and_refuses_permanently_at_its_ceiling() {
    // ADR-0050 clause 6: the value in force moves at adoption alone, and a reissued
    // sequence would make a superseded candidate adoptable again — the one thing the type
    // exists to prevent. So exhaustion refuses rather than wraps.
    let first = ActivationSequence::INITIAL;
    let second = first.next().expect("the space is not spent");
    assert!(second > first, "sequences are strictly increasing");
    assert_eq!(second.next().expect("still room").as_u64(), 2);

    let ceiling = ActivationSequence(u64::MAX);
    assert_eq!(
        ceiling.next(),
        None,
        "the ceiling refuses rather than wrapping to a value already used"
    );
}

#[test]
fn the_exchange_tells_a_pending_candidate_from_an_uncollected_retirement() {
    // `HOST-INV-022`: an offer is refused either way, but only one of the two means the
    // off-thread half has not collected — and a diagnostic that reported one as the other
    // would send someone to fix the wrong half.
    assert_eq!(Exchange::Empty.occupied(), None);
    assert_eq!(
        Exchange::Pending(Box::new(activation())).occupied(),
        Some(ActivationRefused::AlreadyPending)
    );
    let mut adopted = activation();
    adopted.effective = Some(SampleTime::new(64));
    assert_eq!(
        Exchange::Retired(Box::new(adopted)).occupied(),
        Some(ActivationRefused::RetiredUncollected)
    );
}

/// A candidate with nothing in it. Only the exchange's own bookkeeping is under test here.
fn activation() -> TransportActivation {
    TransportActivation {
        epoch: StreamEpoch::from_raw(1),
        sequence: ActivationSequence(1),
        supersedes: ActivationSequence::INITIAL,
        requested: SampleTime::ZERO,
        position: PlanPosition::ZERO,
        events: Vec::new(),
        outstanding: Vec::new(),
        minter: crate::identity::IdentityTable::from_admitted_ranges(&[])
            .expect("an empty partition"),
        omitted_releases: 0,
        released_after_steal: 0,
        omitted_expressions: 0,
        expressions_after_steal: 0,
        catch_up: Vec::new(),
        producers: Vec::new(),
        ended: Vec::new(),
        late: false,
        effective: None,
        retired: None,
    }
}
