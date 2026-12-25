use super::*;
#[test]
fn stale_gesture_owner_token_does_not_pin_trimmed_document_content() {
    use crate::authoring::operations::{
        AtomicEdit, GestureUpdateStatus, HistoryUnitCount, OperationEffect, OperationReservation,
        ProjectOperation,
    };
    let mut core = crate::authoring::operations::tests::core();
    let initial = core.snapshot();
    let content = Arc::downgrade(&initial.content);
    let pattern = &initial.document().data().patterns[0];
    let edit = || {
        AtomicEdit::single(ProjectOperation::SetNotePitch {
            pattern: pattern.id,
            note: pattern.note_order[0],
            pitch: perty_core::MidiNote::new(62).unwrap(),
        })
    };
    let mut draft = core.begin_gesture(initial.revision().expected()).unwrap();
    assert_eq!(
        core.execute(initial.revision().expected(), edit())
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    drop(initial);
    let _trim = core.trim_history(HistoryUnitCount::new(1)).unwrap();
    // The last prepared draft pins its original before snapshot until replaced.
    assert!(content.upgrade().is_some());
    let current = core.snapshot();
    let pattern = &current.document().data().patterns[0];
    let update = core
        .update_gesture(
            &mut draft,
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern: pattern.id,
                note: pattern.note_order[0],
                pitch: perty_core::MidiNote::new(63).unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(update.status(), GestureUpdateStatus::Refused);
    assert!(content.upgrade().is_none());
    let OperationReservation::Ready(reserved) = core.reserve(draft.finish().unwrap()) else {
        panic!("the latest draft is an admitted refusal")
    };
    assert_eq!(reserved.publish().effect(), OperationEffect::None);
}
#[test]
fn snapshot_storage_arc_layout_matches_the_isolated_request() {
    let (candidate, assets) = crate::canonical_test_fixture::fixture();
    let content = SnapshotContent {
        document: candidate.validate(&assets).unwrap(),
        assets,
        encoded: Vec::new().into_boxed_slice(),
    };
    let mut pin = None;
    let actual = allocation_counter::measure(|| {
        pin = Some(Arc::new(content));
    });
    assert_eq!(actual.count_total, 1);
    assert_eq!(
        u64::try_from(actual.bytes_current).unwrap(),
        crate::snapshot_storage::arc_body::<SnapshotContent>()
            .unwrap()
            .as_u64()
    );
    drop(pin);
}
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
