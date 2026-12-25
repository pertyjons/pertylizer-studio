use super::*;
use crate::authoring::{
    compilation::{
        CompilationCompletion, CompilationCoordinator, RuntimeDiagnostic, RuntimeDiagnosticCode,
        RuntimeDiagnostics, RuntimeUnavailabilityDisposition,
    },
    operations::CompileImpact,
    recording::{RuntimeProgramLimit, RuntimeStorageLimits},
};

fn storage(bytes: u64) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(3).unwrap(),
    })
}
fn coordinator() -> CompilationCoordinator<()> {
    CompilationCoordinator::new(crate::authoring::operations::tests::core().snapshot())
}
fn confirm(coordinator: &mut CompilationCoordinator<()>) -> ConfirmedActivation {
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator.finish_compilation(ticket, Ok(())).unwrap(),
        CompilationCompletion::Prepared
    ));
    let ((), token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    coordinator.confirm_bound_activation(token).unwrap()
}
fn required() -> u64 {
    ConfirmationGrant::storage_bytes().unwrap().as_u64()
        + u64::try_from(size_of::<RuntimeConfirmationReservation>()).unwrap()
}

#[test]
fn exact_quote_and_one_byte_short_deny_before_read_body_construction() {
    let mut quote = None;
    let measured = allocation_counter::measure(|| quote = Some(required()));
    assert_eq!(measured.count_total, 0);
    let required = quote.unwrap();
    let short = storage(required - 1);
    let before = short.snapshot();
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            ConfirmationGrant::reserve(&short),
            Err(ConfirmationStorageError::Storage(
                RuntimeStorageError::Bytes { .. }
            ))
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(short.snapshot(), before);
    let ledger = storage(required);
    let grant = ConfirmationGrant::reserve(&ledger).unwrap();
    assert_eq!(ledger.snapshot().charged, RuntimeBytes::new(required));
    assert_eq!(ledger.snapshot().confirmations, RuntimeBytes::new(required));
    assert_eq!(ledger.snapshot().confirmation_loans.get(), 1);
    assert!(ledger.snapshot().programs_released());
    let mut coordinator = coordinator();
    let notice = confirm(&mut coordinator);
    let mut active = None;
    let measured = allocation_counter::measure(|| {
        active = Some(grant.bind(notice, &ledger).unwrap());
    });
    assert!(measured.bytes_total <= ConfirmationView::backing_bytes().unwrap().as_u64());
    assert!(active.as_ref().unwrap().view().is_charged_to(&ledger));
    drop(active);
    assert!(ledger.snapshot().is_empty());
}

#[test]
fn original_report_works_with_historical_views_and_last_reader_holds_entire_loan() {
    let storage = storage(required());
    let mut coordinator = coordinator();
    let original = confirm(&mut coordinator);
    let active = ConfirmationGrant::reserve(&storage)
        .unwrap()
        .bind(original, &storage)
        .unwrap();
    let first = active.view().clone();
    let second = first.clone();
    assert!(first.same_observation(&second));
    assert!(first.matches(&coordinator.observation()));
    let charged = storage.snapshot();
    let diagnostics = RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
        code: RuntimeDiagnosticCode::PublicationFailed,
        message: "Actual host fault".into(),
    }])
    .unwrap();
    assert_eq!(
        coordinator
            .observe_unavailable(active.into_notice(), diagnostics)
            .unwrap(),
        RuntimeUnavailabilityDisposition::Observed
    );
    assert!(!first.matches(&coordinator.observation()));
    assert_eq!(storage.snapshot(), charged);
    let ledger_observer = storage.clone();
    drop(storage);
    drop(coordinator);
    assert_eq!(ledger_observer.snapshot(), charged);
    drop(first);
    assert_eq!(ledger_observer.snapshot(), charged);
    drop(second);
    assert!(ledger_observer.snapshot().is_empty());
}

#[test]
fn wrong_ledger_returns_the_same_unique_notice_and_refunds_unused_grant() {
    let storage = storage(required());
    let other = self::storage(required());
    let mut coordinator = coordinator();
    let notice = confirm(&mut coordinator);
    let owner = notice.owner_identity().clone();
    let sequence = notice.sequence();
    let (notice, error) = ConfirmationGrant::reserve(&storage)
        .unwrap()
        .bind(notice, &other)
        .unwrap_err();
    assert_eq!(error, ConfirmationStorageError::ForeignStorage);
    assert_eq!(*notice.owner_identity(), owner);
    assert_eq!(notice.sequence(), sequence);
    assert!(notice.matches(&coordinator.observation()));
    assert!(storage.snapshot().is_empty());
    assert!(other.snapshot().is_empty());
    let unbooked = ActiveConfirmation::unbooked(notice);
    assert!(!unbooked.view().is_charged_to(&storage));
    assert!(!unbooked.view().is_charged_to(&other));
}

#[test]
fn same_revision_recompile_foreign_owner_and_new_session_never_substitute_observations() {
    let mut coordinator = coordinator();
    let a1 = ActiveConfirmation::unbooked(confirm(&mut coordinator));
    coordinator
        .request(coordinator.editing.clone(), CompileImpact::Plan)
        .unwrap();
    let a2 = ActiveConfirmation::unbooked(confirm(&mut coordinator));
    assert_eq!(a1.view().revision(), a2.view().revision());
    assert_ne!(a1.view().sequence(), a2.view().sequence());
    assert!(!a1.view().same_observation(a2.view()));
    assert!(!a1.view().matches(&coordinator.observation()));
    assert!(a2.view().matches(&coordinator.observation()));
    let mut foreign = CompilationCoordinator::<()>::new(coordinator.editing.clone());
    let foreign = ActiveConfirmation::unbooked(confirm(&mut foreign));
    assert_ne!(foreign.view().owner_identity(), a2.view().owner_identity());
    assert!(!foreign.view().matches(&coordinator.observation()));
    coordinator.observe_session_ended().unwrap();
    let _session = coordinator.begin_session().unwrap();
    assert_ne!(a2.view().session(), coordinator.observation().session());
    assert!(!a2.view().matches(&coordinator.observation()));
}
