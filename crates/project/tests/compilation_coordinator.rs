//! Tracker/service conformance only. Actual renderer/host acknowledgement and
//! audio preservation require the separate native integration witness.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
use perty_project::{
    authoring::{
        application::ApplicationService,
        compilation::*,
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    document::TrackMetadata,
    values::ProjectColor,
};
fn limits() -> ApplicationLimits {
    ApplicationLimits {
        operations: OperationCount::new(16),
        document_bytes: DocumentByteCount::new(1_000_000),
        history_units: HistoryUnitCount::new(32),
        history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
        retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
        preparation_bytes: PreparationByteCount::new(4_000_000),
        copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
        copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
    }
}
fn core() -> ApplicationCore {
    let (candidate, assets) = canonical_fixture::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    ApplicationCore::new(owner, limits()).unwrap()
}
fn edit() -> AtomicEdit {
    AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Automation {
        metadata: TrackMetadata {
            name: "Runtime edit".into(),
            description: String::new(),
            color: ProjectColor::new([0; 4]),
        },
        enabled: true,
        target: None,
    }))
}
fn advance(core: &mut ApplicationCore) -> ProjectSnapshot {
    let expected = core.snapshot().revision().expected();
    let result = core.execute(expected, edit()).unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    core.snapshot()
}
fn diagnostic(code: RuntimeDiagnosticCode) -> RuntimeDiagnostics {
    RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
        code,
        message: "Actual bounded host/compiler refusal".into(),
    }])
    .unwrap()
}
fn install_initial(coordinator: &mut CompilationCoordinator<&'static str>) {
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("initial"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    assert_eq!(coordinator.observation().audible(), None);
    let (plan, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    assert_eq!(plan, "initial");
    assert_eq!(coordinator.observation().audible(), None);
    coordinator.confirm_activation(token).unwrap();
}
#[test]
fn preparation_and_host_queue_never_claim_audible_activation() {
    let core = core();
    let initial = core.snapshot();
    let mut coordinator = CompilationCoordinator::new(initial.clone());
    assert_eq!(coordinator.observation().queued(), Some(initial.revision()));
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().document(), initial.document());
    assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        coordinator.observation().compiling(),
        Some(initial.revision())
    );
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("prepared"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    let ready = coordinator.observation();
    assert_eq!(ready.prepared(), Some(initial.revision()));
    assert_eq!(ready.audible(), None);
    let (_, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    assert_eq!(
        coordinator.observation().installing(),
        Some(initial.revision())
    );
    assert_eq!(coordinator.observation().audible(), None);
    coordinator.confirm_activation(token).unwrap();
    assert_eq!(
        coordinator.observation().audible(),
        Some(initial.revision())
    );
}
#[test]
fn superseded_compilation_is_not_installed_and_failure_preserves_prior_audible_revision() {
    let mut core = core();
    let initial = core.snapshot();
    let mut coordinator = CompilationCoordinator::new(initial.clone());
    install_initial(&mut coordinator);
    let first = advance(&mut core);
    coordinator
        .request(first.clone(), CompileImpact::Plan)
        .unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let second = advance(&mut core);
    coordinator
        .request(second.clone(), CompileImpact::Controls)
        .unwrap();
    let third = advance(&mut core);
    coordinator
        .request(third.clone(), CompileImpact::Controls)
        .unwrap();
    let observation = coordinator.observation();
    assert_eq!(observation.compiling(), Some(first.revision()));
    assert_eq!(observation.queued(), Some(third.revision()));
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("obsolete"))
            .unwrap(),
        CompilationCompletion::Superseded(Ok("obsolete"))
    ));
    assert!(coordinator.take_activation().unwrap().is_none());
    let latest = coordinator.begin_compilation().unwrap().unwrap();
    assert_eq!(latest.snapshot().revision(), third.revision());
    assert_eq!(latest.compile_impact(), CompileImpact::Plan);
    assert!(matches!(
        coordinator
            .finish_compilation(
                latest,
                Err(diagnostic(RuntimeDiagnosticCode::CompilationFailed))
            )
            .unwrap(),
        CompilationCompletion::Failed
    ));
    let rejected = coordinator.observation();
    assert_eq!(rejected.editing(), third.revision());
    assert_eq!(rejected.audible(), Some(initial.revision()));
    assert_eq!(
        rejected.last_failure().unwrap().revision(),
        third.revision()
    );
    assert_eq!(core.snapshot().document(), third.document());
    assert_eq!(initial.document().data().tracks.len(), 1);
}
#[test]
fn queued_and_prepared_work_coalesce_without_hiding_a_real_pending_host_transfer() {
    let mut core = core();
    let initial = core.snapshot();
    let mut coordinator = CompilationCoordinator::new(initial.clone());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("initial"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    let (_, old_token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    let first = advance(&mut core);
    coordinator
        .request(first.clone(), CompileImpact::Controls)
        .unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator.finish_compilation(ticket, Ok("new")).unwrap(),
        CompilationCompletion::Prepared
    ));
    assert_eq!(
        coordinator.take_activation().unwrap_err(),
        CoordinatorError::ActivationInFlight
    );
    let before = coordinator.observation();
    assert_eq!(before.installing(), Some(initial.revision()));
    assert_eq!(before.prepared(), Some(first.revision()));
    assert_eq!(before.audible(), None);
    coordinator.confirm_activation(old_token).unwrap();
    assert_eq!(
        coordinator.observation().audible(),
        Some(initial.revision())
    );
    let (_, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    coordinator
        .refuse_activation(token, diagnostic(RuntimeDiagnosticCode::AdmissionRefused))
        .unwrap();
    let refused = coordinator.observation();
    assert_eq!(refused.audible(), Some(initial.revision()));
    assert_eq!(refused.last_failure().unwrap().revision(), first.revision());
    coordinator
        .request(first.clone(), CompileImpact::Controls)
        .unwrap();
    let retry = coordinator.begin_compilation().unwrap().unwrap();
    assert_eq!(retry.snapshot().revision(), first.revision());
}
#[test]
fn a_new_edit_discards_prepared_stale_work_and_editor_only_edits_do_not_compile() {
    let mut core = core();
    let initial = core.snapshot();
    let mut coordinator = CompilationCoordinator::new(initial.clone());
    install_initial(&mut coordinator);
    let first = advance(&mut core);
    coordinator
        .request(first.clone(), CompileImpact::None)
        .unwrap();
    assert_eq!(coordinator.observation().editing(), first.revision());
    assert_eq!(
        coordinator.observation().audible(),
        Some(initial.revision())
    );
    assert!(coordinator.begin_compilation().unwrap().is_none());
    coordinator
        .request(first.clone(), CompileImpact::Controls)
        .unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("stale ready"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    let second = advance(&mut core);
    coordinator
        .request(second.clone(), CompileImpact::Controls)
        .unwrap();
    assert_eq!(coordinator.observation().prepared(), None);
    assert!(coordinator.take_activation().unwrap().is_none());
    assert_eq!(
        coordinator
            .begin_compilation()
            .unwrap()
            .unwrap()
            .snapshot()
            .revision(),
        second.revision()
    );
}
#[test]
fn foreign_lifetimes_stale_snapshots_and_ended_session_tickets_never_cross_authority() {
    let mut core = core();
    let initial = core.snapshot();
    let mut coordinator = CompilationCoordinator::<&str>::new(initial.clone());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let other = self::core();
    assert_eq!(
        coordinator.request(other.snapshot(), CompileImpact::Plan),
        Err(CoordinatorError::ForeignLifetime)
    );
    let next = advance(&mut core);
    coordinator
        .request(next.clone(), CompileImpact::Plan)
        .unwrap();
    assert_eq!(
        coordinator.request(initial, CompileImpact::Plan),
        Err(CoordinatorError::StaleSnapshot)
    );
    let session = coordinator.observation().session();
    coordinator.observe_session_ended().unwrap();
    assert_eq!(coordinator.observation().audible(), None);
    assert!(coordinator.observation().is_ended());
    let restarted = coordinator.begin_session().unwrap();
    assert_ne!(session, restarted);
    assert!(matches!(
        coordinator.finish_compilation(ticket, Ok("old session")),
        Err(CoordinatorError::ForeignTicket)
    ));
    assert_eq!(coordinator.observation().queued(), Some(next.revision()));
    assert_eq!(coordinator.observation().audible(), None);
}
#[test]
fn application_commit_and_runtime_failure_are_separate_truthful_read_results() {
    let core = core();
    let initial = core.snapshot();
    let mut service = ApplicationService::new(core);
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        service.finish_compilation(ticket, Ok("first")).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (_, token) = service.take_activation().unwrap().unwrap().into_parts();
    service.confirm_activation(token).unwrap();
    let committed = service
        .execute(initial.revision().expected(), edit())
        .unwrap();
    assert_eq!(committed.operation().effect(), OperationEffect::Complete);
    assert!(committed.scheduling_failure().is_none());
    let revision = committed.operation().result_revision();
    assert_eq!(committed.runtime().editing(), revision);
    assert_eq!(committed.runtime().audible(), Some(initial.revision()));
    let ticket = service.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        service
            .finish_compilation(
                ticket,
                Err(diagnostic(RuntimeDiagnosticCode::CompilationFailed))
            )
            .unwrap(),
        CompilationCompletion::Failed
    ));
    let read = service.read();
    assert_eq!(read.snapshot().revision(), revision);
    assert_eq!(read.runtime().editing(), revision);
    assert_eq!(read.runtime().audible(), Some(initial.revision()));
    assert_eq!(read.runtime().last_failure().unwrap().revision(), revision);
    assert_eq!(service.history().len(), 1);
    let conflict = service
        .execute(initial.revision().expected(), edit())
        .unwrap();
    assert_eq!(conflict.operation().effect(), OperationEffect::None);
    assert_eq!(conflict.runtime().editing(), revision);
    assert_eq!(service.history().len(), 1);
}
#[test]
fn refusal_payload_is_checked_before_a_work_capability_is_consumed() {
    assert!(matches!(
        RuntimeDiagnostics::new(vec![]),
        Err(CoordinatorError::EmptyDiagnostic)
    ));
    assert!(matches!(
        RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
            code: RuntimeDiagnosticCode::CompilationFailed,
            message: "  ".into()
        }]),
        Err(CoordinatorError::EmptyDiagnostic)
    ));
    let core = core();
    let mut coordinator = CompilationCoordinator::<&str>::new(core.snapshot());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator
            .finish_compilation(
                ticket,
                Err(diagnostic(RuntimeDiagnosticCode::CompilationFailed))
            )
            .unwrap(),
        CompilationCompletion::Failed
    ));
}

#[test]
fn reserved_failure_credit_follows_last_observation_while_program_role_can_retry() {
    use perty_project::authoring::recording::{
        RuntimeBytes, RuntimeProgramLimit, RuntimeStorage, RuntimeStorageLimits,
    };
    let ledger = RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(1_000_000),
        programs: RuntimeProgramLimit::try_new(1).unwrap(),
    });
    let mut core = core();
    let initial = core.snapshot().revision();
    let mut coordinator = CompilationCoordinator::new(core.snapshot());
    install_initial(&mut coordinator);
    let edited = advance(&mut core);
    coordinator
        .request(edited.clone(), CompileImpact::Plan)
        .unwrap();
    let program = ledger
        .reserve_program::<()>(RuntimeBytes::new(100))
        .unwrap();
    let buffer = RuntimeDiagnosticBuffer::reserve(
        &ledger,
        RuntimeDiagnosticTextLimit::try_new(128).unwrap(),
    )
    .unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let diagnostics = buffer.finish(
        RuntimeDiagnosticCode::CompilationFailed,
        &"actual host compilation refusal",
    );
    let retained_bytes = diagnostics.charged_bytes().unwrap();
    drop(program);
    let mut completion = None;
    let info = allocation_counter::measure(|| {
        completion = Some(
            coordinator
                .finish_compilation(ticket, Err(diagnostics))
                .unwrap(),
        );
    });
    assert!(matches!(completion, Some(CompilationCompletion::Failed)));
    assert_eq!(info.count_total, 1); // Actual shared RuntimeFailure allocation.
    assert!(info.bytes_total <= retained_bytes.as_u64());
    assert!(ledger.snapshot().programs_released());
    let held = coordinator.observation();
    assert_eq!(held.audible(), Some(initial));
    assert_eq!(held.editing(), edited.revision());
    assert_eq!(held.prepared(), None);
    assert_eq!(held.last_failure().unwrap().revision(), edited.revision());
    let another_reader = held.clone();
    // Retaining telemetry holds bytes but no Pending role, so another compile
    // can reserve before its ticket is consumed, even at program limit one.
    let retry = ledger
        .reserve_program::<()>(RuntimeBytes::new(100))
        .unwrap();
    coordinator.request(edited, CompileImpact::Plan).unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator.finish_compilation(ticket, Ok("retry")).unwrap(),
        CompilationCompletion::Prepared
    ));
    drop(retry);
    coordinator.observe_session_ended().unwrap();
    let restarted = coordinator.begin_session().unwrap();
    assert_ne!(restarted, held.session());
    assert!(coordinator.observation().last_failure().is_none());
    drop(coordinator);
    assert_eq!(ledger.snapshot().charged, retained_bytes);
    drop(held);
    assert_eq!(ledger.snapshot().charged, retained_bytes);
    assert_eq!(
        another_reader.last_failure().unwrap().diagnostics()[0].message,
        "actual host compilation refusal"
    );
    drop(another_reader);
    assert!(ledger.snapshot().is_empty());
}

#[test]
fn editing_while_runtime_is_ended_is_retained_for_the_next_session() {
    let mut service = ApplicationService::<&str>::new(core());
    service.observe_session_ended().unwrap();
    let before = service.read();
    let changed = service
        .execute(before.snapshot().revision().expected(), edit())
        .unwrap();
    assert_eq!(changed.operation().effect(), OperationEffect::Complete);
    assert!(changed.scheduling_failure().is_none());
    assert!(changed.runtime().is_ended());
    assert_eq!(
        changed.runtime().editing(),
        changed.operation().result_revision()
    );
    assert_eq!(changed.runtime().audible(), None);
    let restarted = service.begin_session().unwrap();
    assert_eq!(restarted, service.read().runtime().session());
    let next = service.begin_compilation().unwrap().unwrap();
    assert_eq!(
        next.snapshot().revision(),
        changed.operation().result_revision()
    );
}

#[test]
fn confirmed_sequence_distinguishes_recompiled_same_revision_and_survives_refusal() {
    let snapshot = core().snapshot();
    let mut coordinator = CompilationCoordinator::new(snapshot.clone());
    assert!(coordinator.observation().audible_sequence().is_none());
    install_initial(&mut coordinator);
    let original = coordinator.observation();
    let original_sequence = original.audible_sequence().unwrap();
    coordinator
        .request(snapshot.clone(), CompileImpact::Plan)
        .unwrap();
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(original_sequence)
    );
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(original_sequence)
    );
    let next_sequence = ticket.sequence();
    assert_ne!(next_sequence, original_sequence);
    assert_eq!(ticket.snapshot().revision(), snapshot.revision());
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("recompiled"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(original_sequence)
    );
    let (_, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    assert_eq!(token.sequence(), next_sequence);
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(original_sequence)
    );
    coordinator.confirm_activation(token).unwrap();
    assert_eq!(
        coordinator.observation().audible(),
        Some(snapshot.revision())
    );
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(next_sequence)
    );
    assert_eq!(original.audible_sequence(), Some(original_sequence));
    coordinator.request(snapshot, CompileImpact::Plan).unwrap();
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        coordinator
            .finish_compilation(ticket, Ok("refused"))
            .unwrap(),
        CompilationCompletion::Prepared
    ));
    let (_, token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    coordinator
        .refuse_activation(token, diagnostic(RuntimeDiagnosticCode::AdmissionRefused))
        .unwrap();
    assert_eq!(
        coordinator.observation().audible_sequence(),
        Some(next_sequence)
    );
    let previous_session = coordinator.observation().session();
    coordinator.observe_session_ended().unwrap();
    assert!(coordinator.observation().audible().is_none());
    assert!(coordinator.observation().audible_sequence().is_none());
    assert_ne!(coordinator.begin_session().unwrap(), previous_session);
    assert!(coordinator.observation().audible_sequence().is_none());
}

#[test]
fn opaque_owner_identity_does_not_follow_equal_public_session_or_revision_labels() {
    let snapshot = core().snapshot();
    let mut first = CompilationCoordinator::<&str>::new(snapshot.clone());
    let mut second = CompilationCoordinator::<&str>::new(snapshot);
    let before = first.observation();
    let foreign = second.observation();
    assert_eq!(before.session(), foreign.session());
    assert_eq!(before.editing(), foreign.editing());
    assert_ne!(before.owner_identity(), foreign.owner_identity());
    let identity = before.owner_identity().clone();
    install_initial(&mut first);
    install_initial(&mut second);
    let confirmed = first.observation();
    let other_confirmed = second.observation();
    assert_eq!(confirmed.session(), other_confirmed.session());
    assert_eq!(confirmed.audible(), other_confirmed.audible());
    assert_eq!(
        confirmed.audible_sequence(),
        other_confirmed.audible_sequence()
    );
    assert!(confirmed.audible_sequence().is_some());
    assert_ne!(confirmed.owner_identity(), other_confirmed.owner_identity());
    first.observe_session_ended().unwrap();
    let next_session = first.begin_session().unwrap();
    let restarted = first.observation();
    assert_eq!(restarted.session(), next_session);
    assert_ne!(restarted.session(), before.session());
    assert_eq!(restarted.owner_identity(), &identity);
    assert_ne!(restarted.owner_identity(), foreign.owner_identity());
}

fn fixed_label_core() -> ApplicationCore {
    let (candidate, assets) = canonical_fixture::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open_with(candidate, assets, |bytes| {
            bytes.fill(53);
            Ok(())
        })
        .unwrap();
    ApplicationCore::new(owner, limits()).unwrap()
}

#[test]
fn actual_project_lifetime_predicate_crosses_edits_but_not_equal_foreign_labels() {
    let mut service = ApplicationService::<()>::new(fixed_label_core());
    let original = service.read().snapshot().clone();
    let foreign = fixed_label_core().snapshot();
    assert_eq!(original.revision(), foreign.revision());
    assert!(service.read().same_project_lifetime(&original));
    assert!(!service.read().same_project_lifetime(&foreign));
    let result = service
        .execute(original.revision().expected(), edit())
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    let current = service.read();
    assert_ne!(current.snapshot().revision(), original.revision());
    assert!(!std::ptr::eq(
        current.snapshot().document(),
        original.document()
    ));
    assert!(current.same_project_lifetime(&original));
    assert!(!current.same_project_lifetime(&foreign));
}

#[test]
fn post_adoption_refusal_supersedes_controls_but_preserves_newer_plan_work() {
    for newer_impact in [CompileImpact::Controls, CompileImpact::Plan] {
        let mut core = core();
        let mut c = CompilationCoordinator::new(core.snapshot());
        install_initial(&mut c);
        c.request(advance(&mut core), CompileImpact::Controls)
            .unwrap();
        let ticket = c.begin_compilation().unwrap().unwrap();
        assert!(matches!(
            c.finish_compilation(ticket, Ok("failed adopted")).unwrap(),
            CompilationCompletion::Prepared
        ));
        let (_, token) = c.take_activation().unwrap().unwrap().into_parts();
        let newer = advance(&mut core);
        c.request(newer.clone(), newer_impact).unwrap();
        c.reject_adopted_activation(token, diagnostic(RuntimeDiagnosticCode::AdmissionRefused))
            .unwrap();
        assert!(c.observation().audible().is_none());
        assert!(c.observation().audible_sequence().is_none());
        assert!(c.observation().installing().is_none());
        if newer_impact == CompileImpact::Controls {
            assert!(c.observation().queued().is_none());
        }
        c.resume_scheduling().unwrap();
        let ticket = c.begin_compilation().unwrap().unwrap();
        assert_eq!(ticket.snapshot().revision(), newer.revision());
        assert_eq!(ticket.compile_impact(), CompileImpact::Plan);
        assert!(matches!(
            c.finish_compilation(ticket, Ok("full replacement"))
                .unwrap(),
            CompilationCompletion::Prepared
        ));
        let (_, token) = c.take_activation().unwrap().unwrap().into_parts();
        c.confirm_activation(token).unwrap();
        assert_eq!(c.observation().audible(), Some(newer.revision()));
    }
}
