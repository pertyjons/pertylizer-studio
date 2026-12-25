use std::collections::BTreeSet;

use perty_project::authoring::{AllocationAuthority, NamespaceGenerationError, NamespaceGenerator};

use perty_project::identity::{
    AllocationError, AllocationHighWater, AllocationState, EntityOrdinal, InstrumentId,
    LogicalNodeIdentity, NodeId, ProjectNamespace, TrackId,
};

fn namespace(byte: u8) -> ProjectNamespace {
    ProjectNamespace::from_bytes([byte; 16])
}

#[test]
fn ordinal_encoding_rejects_numeric_zero_noncanonical_and_overflow() {
    for invalid in [
        "0",
        "01",
        "+1",
        "-1",
        " 1",
        "1 ",
        "1.0",
        "1e2",
        "",
        "١",
        "18446744073709551616",
    ] {
        assert!(invalid.parse::<NodeId>().is_err(), "{invalid:?}");
    }
    for json in [
        "0", "1", "1.0", "null", "true", "{}", "[]", r#""0""#, r#""01""#,
    ] {
        assert!(serde_json::from_str::<NodeId>(json).is_err(), "{json}");
    }
    let id = NodeId::try_from(u64::MAX).unwrap();
    assert_eq!(
        serde_json::to_string(&id).unwrap(),
        r#""18446744073709551615""#
    );
    assert_eq!(
        serde_json::from_str::<NodeId>(r#""18446744073709551615""#).unwrap(),
        id
    );
    assert!(EntityOrdinal::try_from(0).is_err());
    assert_eq!(
        "0".parse::<AllocationHighWater>().unwrap(),
        AllocationHighWater::EMPTY
    );
}

#[test]
fn namespace_has_exact_lowercase_encoding_without_normalization() {
    let text = "000102030405060708090a0b0c0d0e0f";
    let id: ProjectNamespace = text.parse().unwrap();
    assert_eq!(
        id.as_bytes(),
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
    );
    assert_eq!(id.to_string(), text);
    assert_eq!(
        serde_json::from_str::<ProjectNamespace>(&format!("\"{text}\"")).unwrap(),
        id
    );
    for invalid in [
        "",
        "0",
        "000102030405060708090A0B0C0D0E0F",
        "000102030405060708090a0b0c0d0e0g",
        "000102030405060708090a0b0c0d0e0f0",
        "000102030405060708090a0b0c0d0e0",
    ] {
        assert!(invalid.parse::<ProjectNamespace>().is_err(), "{invalid:?}");
    }
}

#[test]
fn closed_allocation_schema_rejects_unknown_missing_duplicate_and_invalid_fields() {
    let initial = AllocationState::new(namespace(0));
    let encoded = serde_json::to_string(&initial).unwrap();
    assert_eq!(
        encoded,
        r#"{"namespace":"00000000000000000000000000000000","high_water":"0"}"#
    );
    assert_eq!(
        serde_json::from_str::<AllocationState>(&encoded).unwrap(),
        initial
    );
    for invalid in [
        r#"{}"#,
        r#"{"namespace":"00000000000000000000000000000000"}"#,
        r#"{"namespace":"00000000000000000000000000000000","high_water":0}"#,
        r#"{"namespace":"00000000000000000000000000000000","high_water":null}"#,
        r#"{"namespace":"00000000000000000000000000000000","high_water":"0","extra":1}"#,
        r#"{"namespace":"00000000000000000000000000000000","high_water":"0","high_water":"1"}"#,
        r#"{"namespace":null,"high_water":"0"}"#,
    ] {
        assert!(
            serde_json::from_str::<AllocationState>(invalid).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn one_counter_spans_entity_kinds_and_only_commits_as_a_complete_batch() {
    let mut state = AllocationAuthority::open(AllocationState::new(namespace(1)));
    let mut batch = state.begin();
    let node: NodeId = batch.allocate().unwrap();
    let track: TrackId = batch.allocate().unwrap();
    let instrument: InstrumentId = batch.allocate().unwrap();
    assert_eq!(state.snapshot().high_water(), AllocationHighWater::EMPTY);
    assert_eq!(
        BTreeSet::from([node.as_u64(), track.as_u64(), instrument.as_u64()]),
        BTreeSet::from([1, 2, 3])
    );
    assert_eq!(
        state.snapshot().validate_id(node),
        Err(AllocationError::BeyondHighWater)
    );
    batch.commit(&mut state).unwrap();
    state.snapshot().validate_id(node).unwrap();
    state.snapshot().validate_id(track).unwrap();
    assert_eq!(state.snapshot().high_water().as_u64(), 3);
}

#[test]
fn abandoned_and_stale_batches_publish_no_allocator_change() {
    let mut state = AllocationAuthority::open(AllocationState::new(namespace(1)));
    let initial = state.snapshot().clone();
    {
        let mut abandoned = state.begin();
        let _: NodeId = abandoned.allocate().unwrap();
    }
    assert_eq!(state.snapshot(), &initial);
    let mut first = state.begin();
    let mut stale = state.begin();
    let _: NodeId = first.allocate().unwrap();
    let _: TrackId = stale.allocate().unwrap();
    first.commit(&mut state).unwrap();
    let committed = state.snapshot().clone();
    assert_eq!(stale.commit(&mut state), Err(AllocationError::StaleBatch));
    assert_eq!(state.snapshot(), &committed);
}

#[test]
fn exhaustion_aborts_the_entire_batch_without_publishing_earlier_candidates() {
    let encoded =
        r#"{"namespace":"00000000000000000000000000000000","high_water":"18446744073709551614"}"#;
    let mut state = AllocationAuthority::open(serde_json::from_str(encoded).unwrap());
    let original = state.snapshot().clone();
    let mut batch = state.begin();
    let last: NodeId = batch.allocate().unwrap();
    assert_eq!(last.as_u64(), u64::MAX);
    assert_eq!(batch.allocate::<NodeId>(), Err(AllocationError::Exhausted));
    assert_eq!(
        batch.allocate::<TrackId>(),
        Err(AllocationError::AbortedBatch)
    );
    assert_eq!(batch.commit(&mut state), Err(AllocationError::AbortedBatch));
    assert_eq!(state.snapshot(), &original);
}

#[test]
fn restoring_and_reloading_allocation_history_never_rewinds_a_committed_number() {
    let mut current = AllocationAuthority::open(AllocationState::new(namespace(2)));
    let old_snapshot = current.snapshot().clone();
    let mut stale = current.begin();
    let stale_node: NodeId = stale.allocate().unwrap();
    let mut batch = current.begin();
    let old: NodeId = batch.allocate().unwrap();
    assert_eq!(old, stale_node);
    batch.commit(&mut current).unwrap();
    current.restore(&old_snapshot).unwrap();
    assert_eq!(stale.commit(&mut current), Err(AllocationError::StaleBatch));
    assert_eq!(current.snapshot().high_water().as_u64(), old.as_u64());
    let encoded = serde_json::to_string(current.snapshot()).unwrap();
    let mut reloaded = AllocationAuthority::open(serde_json::from_str(&encoded).unwrap());
    let mut batch = reloaded.begin();
    let new: NodeId = batch.allocate().unwrap();
    assert!(new.as_u64() > old.as_u64());
    batch.commit(&mut reloaded).unwrap();
    reloaded.snapshot().validate_id(old).unwrap();
    let before = reloaded.snapshot().clone();
    assert_eq!(
        reloaded.restore(&AllocationState::new(namespace(3))),
        Err(AllocationError::NamespaceMismatch)
    );
    assert_eq!(reloaded.snapshot(), &before);
}

#[test]
fn restored_and_reopened_lifetimes_reject_old_batches_even_at_the_same_floor() {
    let mut authority = AllocationAuthority::open(AllocationState::new(namespace(2)));
    let snapshot = authority.snapshot().clone();
    let mut old = authority.begin();
    let _: NodeId = old.allocate().unwrap();
    authority.restore(&snapshot).unwrap();
    assert_eq!(old.commit(&mut authority), Err(AllocationError::StaleBatch));
    let mut old = authority.begin();
    let _: NodeId = old.allocate().unwrap();
    let mut reopened = AllocationAuthority::open(snapshot);
    assert_eq!(old.commit(&mut reopened), Err(AllocationError::StaleBatch));
    assert_eq!(reopened.snapshot().high_water(), AllocationHighWater::EMPTY);
}

#[test]
fn failed_namespace_restore_preserves_pending_batch_and_retained_floor() {
    let mut authority = AllocationAuthority::open(AllocationState::new(namespace(2)));
    let mut batch = authority.begin();
    let node: NodeId = batch.allocate().unwrap();
    assert_eq!(
        authority.restore(&AllocationState::new(namespace(3))),
        Err(AllocationError::NamespaceMismatch)
    );
    batch.commit(&mut authority).unwrap();
    authority.snapshot().validate_id(node).unwrap();
}

#[test]
fn namespaces_keep_equal_local_nodes_distinct_without_compact_hash_identity() {
    let node = NodeId::try_from(u64::MAX).unwrap();
    let a = LogicalNodeIdentity::new(namespace(1), node);
    let b = LogicalNodeIdentity::new(namespace(2), node);
    assert_ne!(a, b);
    assert_eq!(BTreeSet::from([a, b]).len(), 2);
    assert_eq!(a.namespace(), namespace(1));
    assert_eq!(a.node(), node);
}

#[test]
fn entropy_failures_and_eight_collisions_never_fall_back_to_a_fixture() {
    let mut attempts = 0;
    let result = NamespaceGenerator::generate_with(&[namespace(7)], |bytes| {
        attempts += 1;
        bytes.fill(7);
        Ok(())
    });
    assert!(matches!(
        result,
        Err(NamespaceGenerationError::CollisionLimit)
    ));
    assert_eq!(attempts, 8);
    let result = NamespaceGenerator::generate_with(&[], |_| Err(getrandom::Error::UNSUPPORTED));
    assert!(matches!(result, Err(NamespaceGenerationError::Entropy(_))));
    let mut attempts = 0;
    let chosen = NamespaceGenerator::generate_with(&[namespace(7)], |bytes| {
        attempts += 1;
        bytes.fill(if attempts == 1 { 7 } else { 8 });
        Ok(())
    })
    .unwrap();
    assert_eq!(attempts, 2);
    assert_eq!(chosen, namespace(8));
}

#[test]
fn candidate_validation_sees_staged_ids_without_publishing_or_reserving_them() {
    use perty_project::identity_table::{EntityDeclaration, IdentityTable};

    let mut authority = AllocationAuthority::open(AllocationState::new(namespace(7)));
    let original = authority.snapshot().clone();
    let mut batch = authority.begin();
    let node: NodeId = batch.allocate().unwrap();
    let preview = batch.candidate_snapshot(&authority).unwrap();
    assert_eq!(preview.namespace(), original.namespace());
    assert_eq!(preview.high_water().as_u64(), node.as_u64());
    assert_eq!(authority.snapshot(), &original);
    let table = IdentityTable::validate(&preview, [EntityDeclaration::root(node)]).unwrap();
    table.require(node).unwrap();
    // Reading twice neither advances the counter nor invalidates the batch.
    assert_eq!(batch.candidate_snapshot(&authority).unwrap(), preview);
    let track: TrackId = batch.allocate().unwrap();
    assert_eq!(track.as_u64(), node.as_u64() + 1);
    assert!(preview.validate_id(track).is_err());
    let final_preview = batch.candidate_snapshot(&authority).unwrap();
    let table = IdentityTable::validate(
        &final_preview,
        [
            EntityDeclaration::root(node),
            EntityDeclaration::root(track),
        ],
    )
    .unwrap();
    table.require(node).unwrap();
    table.require(track).unwrap();
    batch.commit(&mut authority).unwrap();
    assert_eq!(authority.snapshot(), &final_preview);
}

#[test]
fn failed_candidate_validation_can_discard_content_and_allocation_together() {
    use perty_project::identity_table::{EntityDeclaration, IdentityTable};

    let mut authority = AllocationAuthority::open(AllocationState::new(namespace(7)));
    let original = authority.snapshot().clone();
    let mut batch = authority.begin();
    let node: NodeId = batch.allocate().unwrap();
    let preview = batch.candidate_snapshot(&authority).unwrap();
    // The complete candidate contains a duplicate declaration. No allocator
    // commit is needed to discover that late content-validation failure.
    assert!(
        IdentityTable::validate(
            &preview,
            [EntityDeclaration::root(node), EntityDeclaration::root(node)]
        )
        .is_err()
    );
    drop(batch);
    assert_eq!(authority.snapshot(), &original);
    let mut next = authority.begin();
    assert_eq!(next.allocate::<NodeId>().unwrap(), node);
    next.commit(&mut authority).unwrap();
}

#[test]
fn candidate_preview_rejects_foreign_failed_and_invalidated_batches() {
    let mut authority = AllocationAuthority::open(AllocationState::new(namespace(7)));
    let original = authority.snapshot().clone();
    let batch = authority.begin();
    let mut other = AllocationAuthority::open(original.clone());
    assert_eq!(
        batch.candidate_snapshot(&other),
        Err(AllocationError::StaleBatch)
    );
    authority.restore(&original).unwrap();
    assert_eq!(
        batch.candidate_snapshot(&authority),
        Err(AllocationError::StaleBatch)
    );
    let batch = authority.begin();
    let _preview = batch.candidate_snapshot(&authority).unwrap();
    let mut winner = authority.begin();
    let _: NodeId = winner.allocate().unwrap();
    winner.commit(&mut authority).unwrap();
    let committed = authority.snapshot().clone();
    assert_eq!(
        batch.candidate_snapshot(&authority),
        Err(AllocationError::StaleBatch)
    );
    assert_eq!(
        batch.commit(&mut authority),
        Err(AllocationError::StaleBatch)
    );
    assert_eq!(authority.snapshot(), &committed);
    assert_eq!(other.snapshot(), &original);
    let exhausted = serde_json::from_str(
        r#"{"namespace":"00000000000000000000000000000007","high_water":"18446744073709551615"}"#,
    )
    .unwrap();
    other = AllocationAuthority::open(exhausted);
    let mut failed = other.begin();
    assert_eq!(failed.allocate::<NodeId>(), Err(AllocationError::Exhausted));
    assert_eq!(
        failed.candidate_snapshot(&other),
        Err(AllocationError::AbortedBatch)
    );
}
