use super::*;
#[test]
fn public_custody_body_quote_matches_the_actual_supported_shared_allocation() {
    let limits = super::super::tests::limits(1_000_000, 1024);
    let mut body = None;
    let allocation = crate::tests::render_allocation::measure_allocations(|| {
        body = Some(PcmCustody::new(limits).unwrap());
    });
    assert_eq!(allocation.count_total, 1);
    assert_eq!(
        allocation.bytes_total,
        super::super::custody_backing_bound().unwrap().get()
    );
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(super::super::custody_backing_bound().unwrap().get() > 0);
        }),
        0
    );
    drop(body);
}
