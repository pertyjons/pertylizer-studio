use super::*;
#[test]
fn combined_set_backings_match_actual_allocations_and_reject_layout_overflow() {
    let quote = TimingSiteStorageQuote {
        global: BindingEntries::new(3),
        local_peak: BindingEntries::new(2),
    };
    let mut sets = None;
    let measured = allocation_counter::measure(|| {
        sets = Some((
            NativeSet::<NativeTimingSite>::prepare(quote.global_entries(), "global test").unwrap(),
            NativeSet::<NativeTimingSite>::prepare(quote.local_peak_entries(), "local test")
                .unwrap(),
        ));
    });
    assert!(sets.is_some());
    assert_eq!(
        measured.bytes_total,
        quote.backing_bytes().unwrap().as_u64()
    );
    assert_eq!(measured.count_total, 2);
    let impossible = TimingSiteStorageQuote {
        global: BindingEntries::new(usize::MAX),
        local_peak: BindingEntries::new(0),
    };
    assert!(matches!(
        impossible.backing_bytes(),
        Err(Fault::BindingLayout)
    ));
    let empty = TimingSiteStorageQuote {
        global: BindingEntries::new(0),
        local_peak: BindingEntries::new(0),
    };
    assert_eq!(empty.backing_bytes().unwrap().as_u64(), 0);
}
