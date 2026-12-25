use super::*;
use std::sync::atomic::Ordering;
#[test]
fn software_connections_are_distinct_and_reopening_never_reuses_them() {
    let issuer = AtomicU64::new(0);
    let first = SoftwareInputPair::open_with_counter(&issuer).unwrap();
    let second = SoftwareInputPair::open_with_counter(&issuer).unwrap();
    let sources = [
        first.sources.first(),
        first.sources.second(),
        second.sources.first(),
        second.sources.second(),
    ];
    for (index, source) in sources.iter().enumerate() {
        assert!(!sources[..index].contains(source));
    }
}
#[test]
fn a_partial_pair_at_exhaustion_returns_no_owner_and_cannot_reuse_a_generation() {
    let issuer = AtomicU64::new(u64::MAX - 1);
    for _ in 0..2 {
        assert!(matches!(
            SoftwareInputPair::open_with_counter(&issuer),
            Err(SoftwareInputError::Host(HostError::GenerationExhausted))
        ));
        assert_eq!(issuer.load(Ordering::Relaxed), u64::MAX);
    }
}
