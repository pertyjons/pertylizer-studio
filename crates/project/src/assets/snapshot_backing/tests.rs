use super::*;
use crate::snapshot_storage::{HeapBacking, arc_body};
fn asset(value: u32) -> CanonicalAsset {
    CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        value.to_le_bytes().to_vec().into_boxed_slice(),
    )
    .unwrap()
}
fn same(current: &CanonicalAssets, original: &storage_original::OriginalAssets) {
    let rows = |assets: Vec<&CanonicalAsset>| {
        assets
            .into_iter()
            .map(|asset| (asset.id(), asset.encoding(), asset.bytes().to_vec()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(current.iter().collect()),
        rows(original.iter().collect())
    );
    let ids = current.iter().map(CanonicalAsset::id).collect::<Vec<_>>();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
}
#[test]
fn sorted_store_preserves_complete_parent_store_behavior() {
    let mut current = CanonicalAssets::default();
    let mut original = storage_original::OriginalAssets::default();
    for value in (0..127).rev().chain(0..127) {
        assert_eq!(
            current.insert(asset(value)).unwrap(),
            original.insert(asset(value)).unwrap()
        );
        same(&current, &original);
    }
    let lease = asset(500).into_lease();
    let id = lease.asset().id();
    assert_eq!(
        current.insert_lease(lease.clone()).unwrap(),
        original.insert_lease(lease.clone()).unwrap()
    );
    let retained = current.lease(id, AssetEncoding::SourceBytesV1).unwrap();
    assert!(Arc::ptr_eq(&retained.0, &lease.0));
    for encoding in [AssetEncoding::SourceBytesV1, AssetEncoding::PcmF32LeV1] {
        assert_eq!(
            current
                .get(id, encoding)
                .map(CanonicalAsset::bytes)
                .map_err(|e| e.to_string()),
            original
                .get(id, encoding)
                .map(CanonicalAsset::bytes)
                .map_err(|e| e.to_string())
        );
        assert_eq!(
            current
                .lease(id, encoding)
                .map(|a| a.asset().id())
                .map_err(|e| e.to_string()),
            original
                .lease(id, encoding)
                .map(|a| a.asset().id())
                .map_err(|e| e.to_string())
        );
    }
    let missing = asset(900).id();
    assert_eq!(
        current
            .get(missing, AssetEncoding::SourceBytesV1)
            .unwrap_err()
            .to_string(),
        original
            .get(missing, AssetEncoding::SourceBytesV1)
            .unwrap_err()
            .to_string()
    );
    let current = current.admit_batch([asset(601), asset(602)]).unwrap();
    let original = original.admit_batch([asset(601), asset(602)]).unwrap();
    same(&current, &original);
    for references in [vec![], vec![(id, AssetEncoding::SourceBytesV1); 3]] {
        let selected = current.referenced_snapshot(references.clone()).unwrap();
        let old_selected = original.referenced_snapshot(references).unwrap();
        same(&selected, &old_selected);
        same(
            &selected.retain_admitted(&current).unwrap(),
            &old_selected.retain_admitted(&original).unwrap(),
        );
        same(
            &current.retain_admitted(&selected).unwrap(),
            &original.retain_admitted(&old_selected).unwrap(),
        );
    }
    for references in [
        vec![
            (missing, AssetEncoding::SourceBytesV1),
            (id, AssetEncoding::PcmF32LeV1),
        ],
        vec![
            (id, AssetEncoding::PcmF32LeV1),
            (missing, AssetEncoding::SourceBytesV1),
        ],
    ] {
        assert_eq!(
            current
                .referenced_snapshot(references.clone())
                .unwrap_err()
                .to_string(),
            original
                .referenced_snapshot(references)
                .unwrap_err()
                .to_string()
        );
    }
    for encoding_only in [false, true] {
        let forged = || CanonicalAsset {
            id,
            encoding: if encoding_only {
                AssetEncoding::PcmF32LeV1
            } else {
                AssetEncoding::SourceBytesV1
            },
            bytes: if encoding_only {
                lease.asset().bytes().to_vec().into_boxed_slice()
            } else {
                b"unequal digest evidence".to_vec().into_boxed_slice()
            },
            pcm_shape: None,
        };
        let mut current = current.clone();
        let mut original = original.clone();
        let expected = original.insert(forged()).unwrap_err().to_string();
        assert_eq!(current.insert(forged()).unwrap_err().to_string(), expected);
        assert_eq!(
            current
                .insert_lease(forged().into_lease())
                .unwrap_err()
                .to_string(),
            original
                .insert_lease(forged().into_lease())
                .unwrap_err()
                .to_string()
        );
        assert_eq!(
            current
                .admit_batch([asset(999), forged()])
                .unwrap_err()
                .to_string(),
            original
                .admit_batch([asset(999), forged()])
                .unwrap_err()
                .to_string()
        );
        let mut incoming = CanonicalAssets::default();
        let mut old_incoming = storage_original::OriginalAssets::default();
        let _new_id = incoming.insert(forged()).unwrap();
        let _old_id = old_incoming.insert(forged()).unwrap();
        assert_eq!(
            current.retain_admitted(&incoming).unwrap_err().to_string(),
            original
                .retain_admitted(&old_incoming)
                .unwrap_err()
                .to_string()
        );
        same(&current, &original);
    }
}
#[test]
fn supported_asset_arc_layout_matches_the_isolated_request() {
    let asset = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        b"verified payload".to_vec().into_boxed_slice(),
    )
    .unwrap();
    let mut pin = None;
    let actual = allocation_counter::measure(|| {
        pin = Some(Arc::new(asset));
    });
    assert_eq!(actual.count_total, 1);
    assert_eq!(
        u64::try_from(actual.bytes_current).unwrap(),
        arc_body::<CanonicalAsset>().unwrap().as_u64()
    );
    drop(pin);
}
#[test]
fn asset_store_quote_matches_retained_requests_and_includes_unused_capacity() {
    let mut store = None;
    let actual = allocation_counter::measure(|| {
        let mut assets = CanonicalAssets::default();
        for value in [
            b"first".as_slice(),
            b"second".as_slice(),
            b"third".as_slice(),
        ] {
            let _inserted_id = assets
                .insert(
                    CanonicalAsset::from_bytes(
                        AssetEncoding::SourceBytesV1,
                        value.to_vec().into_boxed_slice(),
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        assets.assets.reserve(53);
        store = Some(assets);
    });
    let store = store.unwrap();
    assert!(store.assets.capacity() > store.assets.len());
    let mut bytes = None;
    let price = allocation_counter::measure(|| {
        bytes = Some(store.heap_backing().unwrap());
    });
    assert_eq!(price.count_total, 0);
    assert_eq!(
        bytes.unwrap().as_u64(),
        u64::try_from(actual.bytes_current).unwrap()
    );
}
