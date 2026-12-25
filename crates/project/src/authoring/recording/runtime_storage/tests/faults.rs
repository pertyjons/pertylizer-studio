//! Poisoned, corrupt and exhausted ledgers.
use super::*;

#[test]
fn poison_is_reported_and_never_reinitializes_existing_program_or_native_credit() {
    let s = storage(100_000, 3);
    let p = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    let native = p.reserve_native(RuntimeBytes::new(40)).unwrap();
    let before = s.snapshot();
    let shared = Arc::clone(&s.shared);
    assert!(
        std::panic::catch_unwind(move || {
            let _guard = shared.state.lock().unwrap();
            panic!("inject private ledger poison");
        })
        .is_err()
    );
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Poisoned);
    assert_eq!(s.snapshot().charged, before.charged);
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Poisoned)
    ));
    drop(p);
    assert_eq!(s.snapshot().charged, native.charged_bytes());
    drop(native);
    assert_eq!(s.snapshot().charged.0, 0);
    assert!(!s.snapshot().is_empty());
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Poisoned);
}
#[test]
fn overflow_and_exhausted_generation_refuse_without_partial_admission() {
    let s = storage(u64::MAX, 3);
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert!(s.snapshot().is_empty());
    s.shared.state.lock().unwrap().slots[0].generation = u64::MAX;
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert!(s.snapshot().is_empty());
}
#[test]
fn corrupt_credit_fails_closed_instead_of_panicking_or_forgiving_missing_bytes() {
    let s = storage(100_000, 3);
    let p = s
        .reserve_program::<()>(RuntimeBytes::new(0))
        .unwrap()
        .retain(());
    s.shared.state.lock().unwrap().bytes = 0;
    drop(p);
    assert_eq!(s.snapshot().health, RuntimeStorageHealth::Inconsistent);
    assert!(!s.snapshot().is_empty());
    assert!(matches!(
        s.reserve_program::<()>(RuntimeBytes::new(0)),
        Err(RuntimeStorageError::Inconsistent)
    ));
}
#[test]
fn builder_unwind_releases_only_after_its_partial_payload_destructors() {
    let s = storage(100_000, 3);
    let destroyed = AtomicBool::new(false);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _p = s.build_program::<Probe<'_>, _>(RuntimeBytes::new(32), |_| {
            let _partial = Probe {
                storage: s.clone(),
                destroyed: &destroyed,
                heap: vec![1; 32],
            };
            panic!("inject cold compiler unwind");
        });
    }));
    assert!(result.is_err());
    assert!(destroyed.load(Ordering::SeqCst));
    assert!(s.snapshot().is_empty());
}

#[test]
fn growth_and_native_header_overflow_preserve_the_existing_reservation() {
    let s = storage(u64::MAX, 3);
    let mut grant = s.reserve_program::<()>(RuntimeBytes::new(0)).unwrap();
    let before = s.snapshot();
    let owned = grant.charged_bytes();
    assert!(matches!(
        grant.reserve_more_heap(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(grant.charged_bytes(), owned);
    assert_eq!(s.snapshot(), before);
    let p = grant.retain(());
    assert!(matches!(
        p.reserve_native(RuntimeBytes::new(u64::MAX)),
        Err(RuntimeStorageError::Overflow)
    ));
    assert_eq!(s.snapshot(), before);
    drop(p);
    assert!(s.snapshot().is_empty());
}

#[test]
fn project_overlap_refuses_actual_poisoned_or_inconsistent_ledgers_on_either_side() {
    use crate::authoring::recording::owner::project::check_project_ledgers;
    use crate::authoring::recording::{ProjectOverlapBytes, RecordingBytes, RecordingError};
    for poisoned in [false, true] {
        for bad_incumbent in [false, true] {
            let healthy = storage(100_000, 3);
            let bad = storage(100_000, 3);
            if poisoned {
                let shared = Arc::clone(&bad.shared);
                assert!(
                    std::thread::spawn(move || {
                        let _guard = shared.state.lock().unwrap();
                        panic!("injected project overlap ledger poison");
                    })
                    .join()
                    .is_err()
                );
            } else {
                bad.shared.state.lock().unwrap().inconsistent = true;
            }
            let (old, new) = if bad_incumbent {
                (&bad, &healthy)
            } else {
                (&healthy, &bad)
            };
            assert!(matches!(
                check_project_ledgers(
                    old,
                    new,
                    RecordingBytes::new(100_000),
                    RecordingBytes::new(200_000),
                    ProjectOverlapBytes::new(500_000)
                ),
                Err(RecordingError::Intent(
                    "project runtime ledger is not healthy"
                ))
            ));
        }
    }
}
