use super::*;
#[test]
fn partial_collection_preserves_collision_and_encoding_checks_for_pinned_entries() {
    let mut assets = CanonicalAssets::default();
    let original = CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(1).unwrap(),
        ),
        &[0.25],
    )
    .unwrap();
    let id = original.id();
    let same_bytes_other_encoding = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        original.bytes().to_vec().into_boxed_slice(),
    )
    .unwrap();
    assert_eq!(same_bytes_other_encoding.id(), id);
    assert_eq!(assets.insert(original).unwrap(), id);
    let unrelated = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"orphan".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let pin = assets.lease(id, AssetEncoding::PcmF32LeV1).unwrap();
    assets.release_exclusive_where(|_| true);
    assert!(!assets.contains(unrelated));
    assert!(assets.contains(id));
    assert!(
        matches!(assets.insert(same_bytes_other_encoding), Err(AssetError::EncodingMismatch { id: found, .. }) if found == id)
    );
    let incoming_encoding = CanonicalAssets::default()
        .admit_batch([CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            pin.asset().bytes().to_vec().into_boxed_slice(),
        )
        .unwrap()])
        .unwrap();
    assert!(matches!(assets.retain_admitted(&incoming_encoding),
        Err(AssetError::EncodingMismatch { id: found, .. }) if found == id));
    let make_collision = || {
        let mut asset = CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            b"different".to_vec().into_boxed_slice(),
        )
        .unwrap();
        asset.id = id;
        asset
    };
    let incoming_collision = CanonicalAssets::default()
        .admit_batch([make_collision()])
        .unwrap();
    assert!(matches!(assets.retain_admitted(&incoming_collision),
        Err(AssetError::DigestCollision(found)) if found == id));
    let mut same_lease = CanonicalAssets::default();
    assert_eq!(same_lease.insert_lease(pin.clone()).unwrap(), id);
    let same = assets.retain_admitted(&same_lease).unwrap();
    assert_eq!(
        same.get(id, AssetEncoding::PcmF32LeV1)
            .unwrap()
            .bytes()
            .as_ptr(),
        pin.asset().bytes().as_ptr()
    );
    // Private fault control stands in for unequal bytes with an equal digest.
    let mut collision = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"different".to_vec().into_boxed_slice(),
    )
    .unwrap();
    collision.id = id;
    assert!(
        matches!(assets.insert(collision), Err(AssetError::DigestCollision(found)) if found == id)
    );
    assert_eq!(
        assets.get(id, AssetEncoding::PcmF32LeV1).unwrap().bytes(),
        pin.asset().bytes()
    );
}
#[test]
fn collection_requires_unique_strong_and_weak_ownership_at_the_removal_site() {
    let mut assets = CanonicalAssets::default();
    let id = assets
        .insert(
            CanonicalAsset::from_bytes(
                AssetEncoding::SourceBytesV1,
                b"exclusive".to_vec().into_boxed_slice(),
            )
            .unwrap(),
        )
        .unwrap();
    let weak = Arc::downgrade(assets.find(id).unwrap());
    assert!(assets.exclusive_payload_bytes(id).unwrap().is_none());
    let mut selected = false;
    assets.release_exclusive_where(|_| {
        selected = true;
        true
    });
    assert!(!selected);
    assert!(assets.contains(id));
    drop(weak);
    assets.release_exclusive_where(|_| {
        selected = true;
        true
    });
    assert!(selected);
    assert!(!assets.contains(id));
}

#[test]
fn lease_insertion_preserves_existing_ownership_on_collision_or_encoding_mismatch() {
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"original".to_vec().into_boxed_slice(),
    )
    .unwrap()
    .into_lease();
    let mut store = CanonicalAssets::default();
    let id = store.insert_lease(original.clone()).unwrap();
    for encoding_only in [false, true] {
        let forged = CanonicalAsset {
            id,
            encoding: if encoding_only {
                AssetEncoding::PcmF32LeV1
            } else {
                AssetEncoding::SourceBytesV1
            },
            bytes: if encoding_only {
                b"original".to_vec()
            } else {
                b"collision".to_vec()
            }
            .into_boxed_slice(),
            pcm_shape: None,
        };
        let result = store.insert_lease(forged.into_lease());
        if encoding_only {
            assert!(matches!(result, Err(AssetError::EncodingMismatch { .. })));
        } else {
            assert!(matches!(result, Err(AssetError::DigestCollision(found)) if found==id));
        }
        assert!(std::ptr::eq(
            store.get(id, AssetEncoding::SourceBytesV1).unwrap(),
            original.asset()
        ));
        assert_eq!(store.iter().count(), 1);
    }
    assert_eq!(store.insert_lease(original.clone()).unwrap(), id);
}

#[test]
fn lifetime_reconciliation_keeps_collision_evidence_after_reference_removal() {
    let mut initial = CanonicalAssets::default();
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"original".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let id = initial.insert(original).unwrap();
    let current = initial.referenced_snapshot([]).unwrap();
    assert_eq!(current.iter().count(), 0);
    let lifetime = initial.retain_admitted(&current).unwrap();
    let collision = CanonicalAsset {
        id,
        encoding: AssetEncoding::SourceBytesV1,
        bytes: b"collision".to_vec().into_boxed_slice(),
        pcm_shape: None,
    };
    let incoming = CanonicalAssets {
        assets: vec![(id, Arc::new(collision))],
    };
    assert!(
        matches!(lifetime.retain_admitted(&incoming),Err(AssetError::DigestCollision(found)) if found==id)
    );
    assert_eq!(
        lifetime
            .get(id, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        b"original"
    );
}

#[test]
fn simulated_digest_collision_cannot_replace_existing_bytes() {
    let mut store = CanonicalAssets::default();
    let original = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"original".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let id = store.insert(original).unwrap();
    // Private fixture models a colliding digest result, without exposing a
    // production bypass around canonical byte/hash validation.
    let collision = CanonicalAsset {
        id,
        encoding: AssetEncoding::SourceBytesV1,
        bytes: b"collision".to_vec().into_boxed_slice(),
        pcm_shape: None,
    };
    assert!(
        matches!(store.insert(collision), Err(AssetError::DigestCollision(found)) if found == id)
    );
    assert_eq!(
        store.get(id, AssetEncoding::SourceBytesV1).unwrap().bytes(),
        b"original"
    );
    assert_eq!(store.iter().count(), 1);
}
