use super::*;
use crate::identity::NoteId;
use std::sync::Arc;

#[test]
fn repeated_consumption_is_idempotent_and_trackers_do_not_share_history() {
    let usage = CopyUse::Reference(EntityIdentity::of(NoteId::try_from(1).unwrap()));
    let audit = CopyUsageAudit::default();
    audit.record(usage);
    audit.record(usage);
    let expected = BTreeSet::from([usage]);
    assert!(audit.finish(&expected).is_ok());
    assert!(matches!(
        CopyUsageAudit::default().finish(&expected),
        Err(CopyModelError::UnusedReferenceBinding(_))
    ));
}
#[test]
fn unused_instrument_choices_are_distinct_from_external_pairs() {
    let id = InstrumentId::try_from(1).unwrap();
    let audit = CopyUsageAudit::default();
    assert!(
        matches!(audit.finish(&BTreeSet::from([CopyUse::DefaultTuning(id)])),Err(CopyModelError::UnusedDefaultTuningPolicy(found))if found==id)
    );
    assert!(
        matches!(audit.finish(&BTreeSet::from([CopyUse::SidechainOmission(id)])),Err(CopyModelError::UnusedSidechainOmission(found))if found==id)
    );
}
#[test]
fn injected_poison_cannot_finish_even_with_no_expected_choices() {
    let audit = Arc::new(CopyUsageAudit::default());
    let injected = Arc::clone(&audit);
    let result = std::thread::spawn(move || {
        let _guard = injected.used.lock().unwrap();
        panic!("injected consumption-audit poison");
    })
    .join();
    assert!(result.is_err());
    assert!(matches!(
        audit.finish(&BTreeSet::new()),
        Err(CopyModelError::BindingAuditUnavailable)
    ));
    audit.record(CopyUse::DefaultTuning(InstrumentId::try_from(1).unwrap()));
    assert!(matches!(
        audit.finish(&BTreeSet::new()),
        Err(CopyModelError::BindingAuditUnavailable)
    ));
}
