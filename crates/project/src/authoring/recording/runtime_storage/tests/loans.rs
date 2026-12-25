//! Diagnostic and confirmation loans.
use super::*;

#[test]
fn last_confirmation_reader_alone_keeps_the_ledger_allocation_alive() {
    use crate::authoring::compilation::{CompilationCoordinator, ConfirmationGrant};
    let s = storage(1_000_000, 3);
    let weak = Arc::downgrade(&s.shared);
    let mut coordinator =
        CompilationCoordinator::new(crate::authoring::operations::tests::core().snapshot());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let _completion = coordinator.finish_compilation(ticket, Ok(())).unwrap();
    let ((), token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    let notice = coordinator.confirm_bound_activation(token).unwrap();
    let active = ConfirmationGrant::reserve(&s)
        .unwrap()
        .bind(notice, &s)
        .unwrap();
    let view = active.view().clone();
    let charged = s.snapshot().charged.as_u64();
    drop(active);
    drop(coordinator);
    drop(s);
    // No observing RuntimeStorage handle remains. Only the read body's loan
    // owns Shared; this weak probe grants no authority and extends no lifetime.
    assert_eq!(weak.strong_count(), 1);
    assert_eq!(weak.upgrade().unwrap().state.lock().unwrap().bytes, charged);
    drop(view);
    assert_eq!(weak.strong_count(), 0);
    assert!(weak.upgrade().is_none());
}

#[test]
fn confirmation_and_diagnostic_loans_share_budget_and_refund_independently() {
    let s = storage(4096, 3);
    let diagnostic = s.reserve_diagnostic(RuntimeBytes::new(64)).unwrap();
    let confirmation = s.reserve_confirmation(RuntimeBytes::new(128)).unwrap();
    let other = storage(4096, 3);
    assert!(s.owns_confirmation(&confirmation));
    assert!(!other.owns_confirmation(&confirmation));
    assert!(s.snapshot().programs_released());
    assert_eq!(
        s.snapshot().charged.as_u64(),
        diagnostic.charged_bytes().as_u64() + confirmation.charged_bytes().as_u64()
    );
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_confirmation(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    let remaining = s.limits().bytes.as_u64() - before.charged.as_u64();
    assert!(matches!(
        s.reserve_confirmation(RuntimeBytes::new(remaining)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    assert_eq!(s.snapshot(), before);
    drop(diagnostic);
    assert_eq!(s.snapshot().charged, confirmation.charged_bytes());
    assert_eq!(s.snapshot().diagnostic_loans.get(), 0);
    assert_eq!(s.snapshot().confirmation_loans.get(), 1);
    assert!(s.snapshot().programs_released());
    drop(confirmation);
    assert!(s.snapshot().is_empty());
}

#[test]
fn diagnostic_bytes_share_the_total_limit_without_holding_program_roles() {
    let diagnostic = 64 + u64::try_from(size_of::<RuntimeDiagnosticReservation>()).unwrap();
    let program = payload_bytes::<()>(0);
    let s = storage(diagnostic + program, 1);
    let loan = s.reserve_diagnostic(RuntimeBytes::new(64)).unwrap();
    assert_eq!(loan.charged_bytes(), RuntimeBytes::new(diagnostic));
    assert_eq!(s.snapshot().diagnostics, RuntimeBytes::new(diagnostic));
    assert_eq!(s.snapshot().diagnostic_loans.get(), 1);
    assert!(s.snapshot().programs_released());
    assert!(!s.snapshot().is_empty());
    let p = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    assert!(!s.snapshot().programs_released());
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_diagnostic(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    assert_eq!(s.snapshot(), before);
    drop(p);
    assert!(s.snapshot().programs_released());
    let next = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    drop(loan);
    assert_eq!(s.snapshot().diagnostic_loans.get(), 0);
    assert_eq!(s.snapshot().diagnostics, RuntimeBytes::new(0));
    assert_eq!(s.snapshot().charged, next.charged_bytes());
    drop(next);
    assert!(s.snapshot().is_empty());
}

#[test]
fn diagnostic_overflow_refuses_without_ledger_mutation() {
    let s = storage(u64::MAX, 3);
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_diagnostic(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    let loan = s.reserve_diagnostic(RuntimeBytes::new(1)).unwrap();
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    drop(loan);
    assert!(s.snapshot().is_empty());
}
