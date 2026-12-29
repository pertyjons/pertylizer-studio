use super::*;
use crate::snapshot_storage::{HeapBacking, arc_body};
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
