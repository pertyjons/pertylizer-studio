//! Independent backing owners and refunds.
use super::*;

#[test]
fn independent_backing_owners_outlive_multiple_program_promotions_without_pinning_roles() {
    let s = storage(100_000, 3);
    let mut loans = Vec::with_capacity(8);
    let measured = allocation_counter::measure(|| {
        for _ in 0..8 {
            loans.push(s.reserve_backing(RuntimeBytes::new(32)).unwrap());
        }
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(s.snapshot().backing_loans.get(), 8);
    let backing = s.snapshot().charged;
    assert_eq!(s.snapshot().backing, backing);
    assert!(!s.snapshot().programs_released());
    let mut active = s.build_program(RuntimeBytes::new(0), |_| ()).unwrap();
    active.promote_live().unwrap();
    for _ in 0..4 {
        let mut next = s.build_program(RuntimeBytes::new(0), |_| ()).unwrap();
        next.promote_live().unwrap();
        assert!(s.snapshot().retiring);
        drop(active);
        assert!(!s.snapshot().retiring);
        active = next;
    }
    drop(active);
    assert!(!s.snapshot().pending);
    assert!(!s.snapshot().live);
    assert!(!s.snapshot().retiring);
    assert_eq!(s.snapshot().charged, backing);
    // Releasing an arbitrary subset refunds only those owners, not a generation.
    let one = loans.remove(3);
    let charged = one.charged_bytes().as_u64();
    drop(one);
    assert_eq!(s.snapshot().charged.as_u64(), backing.as_u64() - charged);
    assert_eq!(s.snapshot().backing_loans.get(), 7);
    drop(loans);
    assert!(s.snapshot().is_empty());
}

#[test]
fn backing_shares_the_total_budget_without_becoming_an_allowed_reader_leftover() {
    let backing = RuntimeBackingReservation::required_bytes(RuntimeBytes::new(128)).unwrap();
    let diagnostic = 64 + u64::try_from(size_of::<RuntimeDiagnosticReservation>()).unwrap();
    let confirmation = 96 + u64::try_from(size_of::<RuntimeConfirmationReservation>()).unwrap();
    let program = payload_bytes::<()>(0);
    let s = storage(backing.as_u64() + diagnostic + confirmation + program, 1);
    let owner = s.reserve_backing(RuntimeBytes::new(128)).unwrap();
    assert_eq!(owner.payload_bytes(), RuntimeBytes::new(128));
    assert_eq!(owner.charged_bytes(), backing);
    assert_eq!(
        owner.charged_bytes().as_u64() - owner.payload_bytes().as_u64(),
        u64::try_from(size_of::<RuntimeBackingReservation>()).unwrap()
    );
    let diagnostic = s.reserve_diagnostic(RuntimeBytes::new(64)).unwrap();
    let confirmation = s.reserve_confirmation(RuntimeBytes::new(96)).unwrap();
    let program = s.build_program(RuntimeBytes::new(0), |_| ()).unwrap();
    assert_eq!(s.snapshot().charged, s.limits().bytes);
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    assert_eq!(s.snapshot(), before);
    let clone = s.clone();
    let foreign = storage(s.limits().bytes.as_u64(), 1);
    assert!(s.owns_backing(&owner));
    assert!(clone.owns_backing(&owner));
    assert!(!foreign.owns_backing(&owner));
    drop(program);
    assert!(!s.snapshot().programs_released());
    assert_eq!(s.snapshot().backing, backing);
    assert_eq!(s.snapshot().diagnostic_loans.get(), 1);
    assert_eq!(s.snapshot().confirmation_loans.get(), 1);
    drop(owner);
    assert_eq!(s.snapshot().backing, RuntimeBytes::new(0));
    assert_eq!(s.snapshot().backing_loans.get(), 0);
    assert!(s.snapshot().programs_released());
    assert!(!s.snapshot().is_empty());
    drop(diagnostic);
    drop(confirmation);
    assert!(s.snapshot().is_empty());
}

#[test]
fn backing_exact_limit_zero_payload_and_overflow_refusals_are_atomic() {
    let header = RuntimeBackingReservation::required_bytes(RuntimeBytes::new(0)).unwrap();
    assert!(header.as_u64() > 0);
    let s = storage(header.as_u64() - 1, 1);
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    assert_eq!(s.snapshot(), before);
    let s = storage(header.as_u64(), 1);
    let loan = s.reserve_backing(RuntimeBytes::new(0)).unwrap();
    assert_eq!(loan.charged_bytes(), header);
    assert_eq!(loan.payload_bytes(), RuntimeBytes::new(0));
    assert_eq!(s.snapshot().backing_loans.get(), 1);
    drop(loan);
    assert!(s.snapshot().is_empty());

    let s = storage(u64::MAX, 3);
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    let diagnostic = s.reserve_diagnostic(RuntimeBytes::new(0)).unwrap();
    let before = s.snapshot();
    // The new category would fit by itself; the aggregate would overflow.
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(u64::MAX - header.as_u64())),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    drop(diagnostic);
    let loan = s.reserve_backing(RuntimeBytes::new(0)).unwrap();
    s.shared.state.lock().unwrap().backing_members = RuntimeBackingLoanCount(usize::MAX);
    let before = s.snapshot();
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    // Undo only the injected test corruption before dropping the real loan.
    s.shared.state.lock().unwrap().backing_members = RuntimeBackingLoanCount(1);
    drop(loan);
    assert!(s.snapshot().is_empty());
}

#[test]
fn backing_owner_destroys_real_output_before_refunding_and_last_loan_keeps_ledger_alive() {
    struct Output<'a> {
        storage: RuntimeStorage,
        bytes: Vec<u8>,
        destroyed: &'a AtomicBool,
    }
    impl Drop for Output<'_> {
        fn drop(&mut self) {
            assert_eq!(self.bytes.len(), 128);
            assert_eq!(self.storage.snapshot().backing_loans.get(), 1);
            assert!(!self.storage.snapshot().programs_released());
            self.destroyed.store(true, Ordering::SeqCst);
        }
    }
    struct OwnedOutput<'a> {
        _data: Output<'a>,
        _loan: RuntimeBackingReservation,
    }
    let s = storage(100_000, 1);
    let program = s.build_program(RuntimeBytes::new(0), |_| ()).unwrap();
    let loan = s
        .reserve_backing(RuntimeBytes::new(
            128 + u64::try_from(size_of::<Output<'_>>()).unwrap(),
        ))
        .unwrap();
    let destroyed = AtomicBool::new(false);
    let output = OwnedOutput {
        _data: Output {
            storage: s.clone(),
            bytes: vec![1; 128],
            destroyed: &destroyed,
        },
        _loan: loan,
    };
    drop(program);
    assert!(!s.snapshot().programs_released());
    drop(output);
    assert!(destroyed.load(Ordering::SeqCst));
    assert!(s.snapshot().is_empty());

    let loan = s.reserve_backing(RuntimeBytes::new(16)).unwrap();
    let charged = loan.charged_bytes().as_u64();
    let weak = Arc::downgrade(&s.shared);
    drop(s);
    assert_eq!(weak.strong_count(), 1);
    assert_eq!(weak.upgrade().unwrap().state.lock().unwrap().bytes, charged);
    drop(loan);
    assert!(weak.upgrade().is_none());
}

#[test]
fn backing_drop_cannot_hide_corrupt_credit_or_heal_a_poisoned_ledger() {
    let s = storage(100_000, 1);
    let loan = s.reserve_backing(RuntimeBytes::new(16)).unwrap();
    s.shared.state.lock().unwrap().backing_bytes = 0;
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Inconsistent);
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Inconsistent)
    ));
    drop(loan);
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Inconsistent);
    assert!(!s.snapshot().programs_released());

    let s = storage(100_000, 1);
    let loan = s.reserve_backing(RuntimeBytes::new(16)).unwrap();
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = s.shared.state.lock().unwrap();
        panic!("injected cold backing ledger poison");
    }));
    assert!(unwind.is_err());
    assert!(matches!(
        s.reserve_backing(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Poisoned)
    ));
    drop(loan);
    assert_eq!(s.snapshot().charged, RuntimeBytes::new(0));
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Poisoned);
    assert!(!s.snapshot().is_empty());
}
