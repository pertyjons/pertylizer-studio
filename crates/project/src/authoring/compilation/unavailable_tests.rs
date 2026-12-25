use super::*;
use crate::authoring::recording::{
    RuntimeBytes, RuntimeProgramLimit, RuntimeStorage, RuntimeStorageLimits,
};

fn coordinator() -> CompilationCoordinator<()> {
    CompilationCoordinator::new(crate::authoring::operations::tests::core().snapshot())
}
fn confirmed(coordinator: &mut CompilationCoordinator<()>) -> ConfirmedActivation {
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let completion = coordinator.finish_compilation(ticket, Ok(())).unwrap();
    assert!(matches!(completion, CompilationCompletion::Prepared));
    let ((), token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    coordinator.confirm_bound_activation(token).unwrap()
}
fn diagnostic(storage: &RuntimeStorage) -> RuntimeDiagnostics {
    RuntimeDiagnosticBuffer::reserve(storage, RuntimeDiagnosticTextLimit::try_new(128).unwrap())
        .unwrap()
        .finish(
            RuntimeDiagnosticCode::PublicationFailed,
            &"Actual previously confirmed native owner failed",
        )
}
fn storage() -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(1_000_000),
        programs: RuntimeProgramLimit::try_new(3).unwrap(),
    })
}

#[test]
fn current_unavailability_clears_audible_and_its_charged_failure_outlives_the_coordinator() {
    let mut coordinator = coordinator();
    let notice = confirmed(&mut coordinator);
    let work = notice.work;
    let storage = storage();
    assert_eq!(
        coordinator
            .observe_unavailable(notice, diagnostic(&storage))
            .unwrap(),
        RuntimeUnavailabilityDisposition::Observed
    );
    let read = coordinator.observation();
    assert!(read.audible().is_none());
    assert!(read.scheduling_deferred());
    assert_eq!(coordinator.required_impact, CompileImpact::Plan);
    let failure = read.last_failure().unwrap();
    assert_eq!(failure.revision(), work.revision);
    assert_eq!(failure.session(), read.session());
    assert_eq!(
        u64::try_from(storage.snapshot().diagnostic_loans.get()).unwrap(),
        1
    );
    drop(coordinator);
    assert!(!storage.snapshot().is_empty());
    drop(read);
    assert!(storage.snapshot().is_empty());
}

#[test]
fn old_work_failure_preserves_newer_queued_prepared_and_installing_full_programs() {
    for stage in 0..3 {
        let mut coordinator = coordinator();
        let notice = confirmed(&mut coordinator);
        let old_sequence = notice.sequence();
        coordinator
            .request(coordinator.editing.clone(), CompileImpact::Plan)
            .unwrap();
        if stage >= 1 {
            let ticket = coordinator.begin_compilation().unwrap().unwrap();
            let completion = coordinator.finish_compilation(ticket, Ok(())).unwrap();
            assert!(matches!(completion, CompilationCompletion::Prepared));
        }
        let installing = if stage == 2 {
            Some(coordinator.take_activation().unwrap().unwrap())
        } else {
            None
        };
        let wanted = coordinator.wanted;
        let queued = coordinator.queued.as_ref().map(|(work, _)| *work);
        let prepared = coordinator.prepared.as_ref().map(|prepared| prepared.work);
        let pending = coordinator.installing;
        assert_ne!(wanted.unwrap().sequence, old_sequence);
        assert_eq!(
            coordinator
                .observe_unavailable(notice, diagnostic(&storage()))
                .unwrap(),
            RuntimeUnavailabilityDisposition::Observed
        );
        assert_eq!(coordinator.wanted, wanted);
        assert_eq!(coordinator.queued.as_ref().map(|(work, _)| *work), queued);
        assert_eq!(
            coordinator.prepared.as_ref().map(|prepared| prepared.work),
            prepared
        );
        assert_eq!(coordinator.installing, pending);
        if let Some(request) = installing {
            let ((), token) = request.into_parts();
            coordinator.confirm_activation(token).unwrap();
            assert!(coordinator.observation().audible().is_some());
        }
    }
}

#[test]
fn foreign_owner_or_session_refuses_and_same_revision_older_sequence_cannot_clear_new_sound() {
    let mut coordinator = coordinator();
    let old = confirmed(&mut coordinator);
    coordinator
        .request(coordinator.editing.clone(), CompileImpact::Plan)
        .unwrap();
    let current = confirmed(&mut coordinator);
    assert_eq!(old.revision(), current.revision());
    assert_ne!(old.sequence(), current.sequence());
    let storage = storage();
    assert_eq!(
        coordinator
            .observe_unavailable(old, diagnostic(&storage))
            .unwrap(),
        RuntimeUnavailabilityDisposition::IgnoredStale
    );
    assert!(current.matches(&coordinator.observation()));
    assert!(coordinator.last_failure.is_none());
    let mut other = CompilationCoordinator::<()>::new(coordinator.editing.clone());
    let foreign = confirmed(&mut other);
    assert!(matches!(
        coordinator.observe_unavailable(foreign, diagnostic(&storage)),
        Err(CoordinatorError::ForeignTicket)
    ));
    assert!(current.matches(&coordinator.observation()));
    coordinator.observe_session_ended().unwrap();
    assert_eq!(
        coordinator
            .observe_unavailable(current, diagnostic(&storage))
            .unwrap(),
        RuntimeUnavailabilityDisposition::IgnoredStale
    );
    assert!(coordinator.last_failure.is_none());
    assert!(storage.snapshot().is_empty());
}

#[test]
fn a_real_old_session_notice_cannot_change_the_new_session() {
    let mut coordinator = coordinator();
    let notice = confirmed(&mut coordinator);
    coordinator.observe_session_ended().unwrap();
    let session = coordinator.begin_session().unwrap();
    assert_ne!(session, notice.session());
    let queued = coordinator.queued.as_ref().map(|(work, _)| *work);
    assert!(matches!(
        coordinator.observe_unavailable(notice, diagnostic(&storage())),
        Err(CoordinatorError::ForeignTicket)
    ));
    assert_eq!(coordinator.queued.as_ref().map(|(work, _)| *work), queued);
    assert!(coordinator.last_failure.is_none());
}
