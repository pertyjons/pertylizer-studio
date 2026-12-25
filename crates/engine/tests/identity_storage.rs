//! Public fresh-construction bytes, separate from the library's private fault/event guard.
use perty_engine::{
    identity::{IdentityConstructionStorageQuote, IdentityTable, LiveNotes},
    quantities::HeldNoteCount,
};
#[test]
fn public_fresh_identity_owners_fit_readonly_quotes_and_report_exact_retention() {
    for ranges in [
        vec![],
        vec![HeldNoteCount::measured(0)],
        vec![
            HeldNoteCount::measured(1),
            HeldNoteCount::measured(0),
            HeldNoteCount::measured(15),
        ],
        vec![HeldNoteCount::measured(65536)],
    ] {
        let mut quote = None;
        let q = allocation_counter::measure(|| {
            quote = Some(IdentityConstructionStorageQuote::for_ranges(&ranges).unwrap());
        });
        assert_eq!(q.count_total, 0);
        let quote = quote.unwrap();
        let mut table = None;
        let info = allocation_counter::measure(|| {
            table = Some(IdentityTable::from_admitted_ranges(&ranges).unwrap());
        });
        let table = table.unwrap();
        assert_eq!(
            info.bytes_max,
            quote.table_construction_backing_bound().get()
        );
        assert_eq!(
            u64::try_from(info.bytes_current).unwrap(),
            table.retained_backing_bytes().unwrap().get()
        );
        assert_eq!(
            table.retained_backing_bytes().unwrap(),
            quote.table_retained_backing_bound()
        );
        assert_eq!(
            table.storage_bytes(),
            usize::try_from(info.bytes_current).unwrap()
        );
        let mut live = None;
        let info = allocation_counter::measure(|| {
            live = Some(LiveNotes::for_ranges(table.id(), &ranges).unwrap());
        });
        let live = live.unwrap();
        assert_eq!(info.bytes_max, quote.registry_backing_bound().get());
        assert_eq!(
            u64::try_from(info.bytes_current).unwrap(),
            live.retained_backing_bytes().unwrap().get()
        );
        assert_eq!(
            live.retained_backing_bytes().unwrap(),
            quote.registry_backing_bound()
        );
        assert_eq!(
            live.storage_bytes(),
            usize::try_from(info.bytes_current).unwrap()
        );
    }
}
#[test]
fn original_semantic_refusals_allocate_no_partial_fresh_storage() {
    let ranges = [HeldNoteCount::measured(65536), HeldNoteCount::measured(1)];
    let id = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
    let info = allocation_counter::measure(|| {
        assert!(IdentityTable::from_admitted_ranges(&ranges).is_err())
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(info.bytes_current, 0);
    let info = allocation_counter::measure(|| assert!(LiveNotes::for_ranges(id, &ranges).is_err()));
    assert_eq!(info.count_total, 0);
    assert_eq!(info.bytes_current, 0);
}
