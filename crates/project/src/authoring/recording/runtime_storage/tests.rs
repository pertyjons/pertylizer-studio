use super::*;
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

mod backing;
mod faults;
mod loans;

fn storage(bytes: u64, programs: u8) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(programs).unwrap(),
    })
}
fn payload_bytes<T>(heap: u64) -> u64 {
    u64::try_from(size_of::<RetainedRuntimeProgram<T>>()).unwrap() + heap
}
fn native_bytes(payload: u64) -> u64 {
    u64::try_from(size_of::<RuntimeMemoryReservation>()).unwrap() + payload
}
#[test]
fn exact_header_quote_and_one_byte_short_refuse_before_builder() {
    let required = payload_bytes::<Vec<u8>>(32);
    let s = storage(required - 1, 3);
    let invoked = Cell::new(false);
    let result = s.build_program(RuntimeBytes::new(32), |_| {
        invoked.set(true);
        Vec::<u8>::new()
    });
    assert!(matches!(result, Err(RuntimeStorageError::Bytes { .. })));
    assert!(!invoked.get());
    assert!(s.snapshot().is_empty());
    let s = storage(required, 3);
    let p = s
        .build_program(RuntimeBytes::new(32), |_| {
            assert!(s.snapshot().pending); // user code is outside the lock
            let mut v = Vec::<u8>::new();
            v.try_reserve_exact(32).unwrap();
            assert_eq!(v.capacity(), 32);
            v.extend_from_slice(&[1; 32]);
            v
        })
        .unwrap();
    assert_eq!(p.payload().len(), 32);
    assert_eq!(p.charged_bytes().0, required);
    assert_eq!(s.snapshot().charged.0, required);
    drop(p);
    assert!(s.snapshot().is_empty());
}
#[test]
fn roles_follow_promotion_and_failed_transition_is_atomic() {
    let s = storage(100_000, 3);
    let mut first = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Pending))
    ));
    first.promote_live().unwrap();
    assert!(matches!(
        first.promote_live(),
        Err(RuntimeStorageError::NotPending)
    ));
    let mut second = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    second.promote_live().unwrap();
    let mut third = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    let before = s.snapshot();
    assert!(matches!(
        third.promote_live(),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Retiring))
    ));
    assert_eq!(s.snapshot(), before);
    drop(first);
    third.promote_live().unwrap();
    assert!(!s.snapshot().pending);
    assert!(s.snapshot().live);
    assert!(s.snapshot().retiring);
    drop(second);
    drop(third);
    assert!(s.snapshot().is_empty());
}
#[test]
fn native_ownership_keeps_slot_and_bytes_after_program_destruction() {
    let s = storage(100_000, 1);
    let p = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    let native = p.reserve_native(RuntimeBytes::new(80)).unwrap();
    drop(p);
    assert!(s.snapshot().pending);
    assert_eq!(s.snapshot().charged.0, native_bytes(80));
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Pending))
    ));
    drop(native);
    assert!(s.snapshot().is_empty());
    let mut p = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    p.promote_live().unwrap();
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Programs)
    ));
}
#[test]
fn native_retirement_member_blocks_next_promotion_until_its_actual_cold_drop() {
    let s = storage(100_000, 3);
    let mut first = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    first.promote_live().unwrap();
    let native = first.reserve_native(RuntimeBytes::new(80)).unwrap();
    let mut second = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    second.promote_live().unwrap();
    drop(first);
    assert!(s.snapshot().retiring);
    let mut third = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    assert!(matches!(
        third.promote_live(),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Retiring))
    ));
    drop(native);
    third.promote_live().unwrap();
    drop(second);
    drop(third);
    assert!(s.snapshot().is_empty());
}
#[test]
fn aggregate_native_and_program_growth_refusals_preserve_all_existing_credit() {
    let initial = payload_bytes::<()>(40);
    let extra = native_bytes(50);
    let s = storage(initial + extra + 20, 3);
    let mut grant = s.reserve_program::<()>(RuntimeBytes::new(40)).unwrap();
    grant.reserve_more_heap(RuntimeBytes::new(10)).unwrap();
    let p = grant.retain(());
    let mut native = p.reserve_native(RuntimeBytes::new(50)).unwrap();
    let before = s.snapshot();
    let own = native.charged_bytes();
    assert!(matches!(
        native.reserve_more(RuntimeBytes::new(11)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    assert_eq!(native.charged_bytes(), own);
    assert_eq!(s.snapshot(), before);
    native.reserve_more(RuntimeBytes::new(10)).unwrap();
    assert_eq!(s.snapshot().charged.0, s.limits().bytes.0);
    assert!(matches!(
        p.reserve_native(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Bytes { .. })
    ));
    drop(p);
    assert_eq!(s.snapshot().charged, native.charged_bytes());
    drop(native);
    assert!(s.snapshot().is_empty());
}
struct Probe<'a> {
    storage: RuntimeStorage,
    destroyed: &'a AtomicBool,
    heap: Vec<u8>,
}
impl Drop for Probe<'_> {
    fn drop(&mut self) {
        assert!(self.storage.snapshot().pending);
        assert!(self.storage.snapshot().charged.0 >= payload_bytes::<Self>(32));
        assert_eq!(self.heap.len(), 32);
        self.destroyed.store(true, Ordering::SeqCst);
    }
}
#[test]
fn payload_destructor_runs_while_its_full_entitlement_is_still_held() {
    let s = storage(payload_bytes::<Probe<'_>>(32), 3);
    let destroyed = AtomicBool::new(false);
    let p = s
        .build_program(RuntimeBytes::new(32), |_| Probe {
            storage: s.clone(),
            destroyed: &destroyed,
            heap: vec![1; 32],
        })
        .unwrap();
    drop(p);
    assert!(destroyed.load(Ordering::SeqCst));
    assert!(s.snapshot().is_empty());
}
#[test]
fn cloned_handles_share_limit_and_cold_worker_drop_returns_the_same_credit() {
    let s = storage(100_000, 3);
    let other = s.clone();
    let p = s
        .reserve_program::<Vec<u8>>(RuntimeBytes::new(16))
        .unwrap()
        .retain(vec![1; 16]);
    assert!(matches!(
        other.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Pending))
    ));
    std::thread::spawn(move || drop(p)).join().unwrap();
    assert!(other.snapshot().is_empty());
    assert_eq!(s.limits(), other.limits());
}
#[test]
fn concurrent_native_grants_cannot_both_spend_the_last_bytes() {
    let native = native_bytes(40);
    let s = storage(payload_bytes::<()>(0) + native, 3);
    let p = Arc::new(
        s.reserve_program::<()>(RuntimeBytes::new(0))
            .unwrap()
            .retain(()),
    );
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let p = Arc::clone(&p);
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let grant = p.reserve_native(RuntimeBytes::new(40));
            barrier.wait();
            grant
        }));
    }
    barrier.wait();
    barrier.wait();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(s.snapshot().charged.0, payload_bytes::<()>(0) + native);
    drop(results);
    drop(p);
    assert!(s.snapshot().is_empty());
}
#[test]
fn program_limit_domain_and_fixed_header_accounting_are_explicit() {
    assert!(RuntimeProgramLimit::try_new(0).is_err());
    assert!(RuntimeProgramLimit::try_new(4).is_err());
    for n in 1..=3 {
        assert_eq!(RuntimeProgramLimit::try_new(n).unwrap().get(), n);
    }
    assert_eq!(
        RuntimeStorage::fixed_bytes().unwrap().0,
        u64::try_from(
            size_of::<Shared>() + 2 * size_of::<Arc<Shared>>() + size_of::<RuntimeStorage>()
        )
        .unwrap()
    );
}

#[test]
fn failed_compiler_result_payload_keeps_credit_until_error_storage_is_destroyed() {
    let required = payload_bytes::<Result<(), Vec<u8>>>(24);
    let s = storage(required, 3);
    let p = s
        .build_program(RuntimeBytes::new(24), |_| Err::<(), _>(vec![7_u8; 24]))
        .unwrap();
    assert!(p.payload().is_err());
    assert_eq!(s.snapshot().charged.0, required);
    drop(p);
    assert!(s.snapshot().is_empty());
}

#[test]
fn identical_limit_labels_do_not_merge_independent_ledger_capabilities() {
    let s = storage(100_000, 3);
    let clone = s.clone();
    let foreign = storage(100_000, 3);
    assert_eq!(s.limits(), foreign.limits());
    let grant = s.reserve_program::<()>(RuntimeBytes::new(0)).unwrap();
    assert!(s.owns_reservation(&grant));
    assert!(clone.owns_reservation(&grant));
    assert!(!foreign.owns_reservation(&grant));
    let p = grant.retain(());
    assert!(clone.owns_program(&p));
    assert!(!foreign.owns_program(&p));
    assert!(foreign.snapshot().is_empty());
    drop(p);
    assert!(s.snapshot().is_empty());
}
#[test]
fn activation_preflight_is_readonly_and_uses_the_same_role_guard_as_promotion() {
    let s = storage(100_000, 3);
    let mut first = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    let before = s.snapshot();
    first.check_activation_slot().unwrap();
    assert_eq!(s.snapshot(), before);
    first.promote_live().unwrap();
    assert!(matches!(
        first.check_activation_slot(),
        Err(RuntimeStorageError::NotPending)
    ));
    let mut second = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    second.promote_live().unwrap();
    let third = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    let before = s.snapshot();
    assert!(matches!(
        third.check_activation_slot(),
        Err(RuntimeStorageError::RoleBusy(RuntimeProgramStage::Retiring))
    ));
    assert_eq!(s.snapshot(), before);
    drop(first);
    third.check_activation_slot().unwrap();
}

#[test]
fn ledger_identity_tracks_shared_custody_instead_of_equal_limits_or_balances() {
    let first = storage(100_000, 3);
    let clone = first.clone();
    let independent = storage(100_000, 3);
    assert!(first.shares_ledger(&clone));
    assert!(clone.shares_ledger(&first));
    assert!(!first.shares_ledger(&independent));
    assert_eq!(first.snapshot(), independent.snapshot());
}
