use super::*;
#[test]
fn token_encoding_is_exact_and_preconditions_are_not_registry_admission() {
    let registry = OpenInstanceRegistry::new(OpenInstanceCount::new(4));
    for value in [
        "000102030405060708090a0b0c0d0e0f:0",
        "ffffffffffffffffffffffffffffffff:18446744073709551615",
    ] {
        let parsed = value.parse::<ExpectedRevision>().unwrap();
        assert_eq!(parsed.to_string(), value);
    }
    for value in [
        "",
        ":0",
        "000102030405060708090A0B0C0D0E0F:0",
        "000102030405060708090a0b0c0d0e0f:00",
        "000102030405060708090a0b0c0d0e0f:+1",
        "000102030405060708090a0b0c0d0e0f:1e0",
        "000102030405060708090a0b0c0d0e0f:18446744073709551616",
        "000102030405060708090a0b0c0d0e0f:0:1",
        "000102030405060708090a0b0c0d0e0f: 1",
    ] {
        assert!(value.parse::<ExpectedRevision>().is_err(), "{value}");
    }
    assert_eq!(registry.registered_count(), OpenInstanceCount::new(0));
}
#[test]
fn registry_uses_eight_attempts_and_keeps_exclusions_without_snapshot_leases() {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    let first = registry
        .mint(|bytes| {
            bytes.fill(7);
            Ok(())
        })
        .unwrap();
    let mut attempts = 0;
    assert!(matches!(
        registry.mint(|bytes| {
            attempts += 1;
            bytes.fill(7);
            Ok(())
        }),
        Err(InstanceMintError::CollisionLimit)
    ));
    assert_eq!(attempts, 8);
    assert_eq!(registry.registered_count().get(), 1);
    let mut attempts = 0;
    let second = registry
        .mint(|bytes| {
            attempts += 1;
            bytes.fill(if attempts == 1 { 7 } else { 8 });
            Ok(())
        })
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(attempts, 2);
    let mut entropy_called = false;
    assert!(matches!(
        registry.mint(|_| {
            entropy_called = true;
            Ok(())
        }),
        Err(InstanceMintError::Capacity)
    ));
    assert!(!entropy_called);
}
#[test]
fn entropy_and_zero_capacity_fail_without_registering_any_token() {
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(2));
    assert!(matches!(
        registry.mint(|_| Err(getrandom::Error::UNSUPPORTED)),
        Err(InstanceMintError::Entropy(_))
    ));
    assert_eq!(registry.registered_count().get(), 0);
    let mut disabled = OpenInstanceRegistry::new(OpenInstanceCount::new(0));
    assert!(matches!(
        disabled.mint(|_| panic!("capacity must precede entropy")),
        Err(InstanceMintError::Capacity)
    ));
}
#[test]
fn publication_counter_never_wraps_and_noop_at_max_remains_unchanged() {
    let mut base = ProjectRevision {
        instance: OpenInstanceId([0; 16]),
        ordinal: RevisionOrdinal::ZERO,
    };
    assert_eq!(publication_ordinal(base, false).unwrap(), None);
    assert_eq!(
        publication_ordinal(base, true).unwrap().unwrap().as_u64(),
        1
    );
    base.ordinal = RevisionOrdinal(u64::MAX - 1);
    assert_eq!(
        publication_ordinal(base, true).unwrap().unwrap().as_u64(),
        u64::MAX
    );
    base.ordinal = RevisionOrdinal(u64::MAX);
    assert_eq!(publication_ordinal(base, false).unwrap(), None);
    assert!(matches!(
        publication_ordinal(base, true),
        Err(RevisionError::CounterExhausted)
    ));
    assert_eq!(base.ordinal.as_u64(), u64::MAX);
}
