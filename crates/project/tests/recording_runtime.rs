//! Managed-owner control protocol adversary. This is not native renderer,
//! runtime-byte-accounting or PCM qualification.
#[allow(dead_code)]
#[path = "support/recording_fixture.rs"]
mod fixture;
use perty_project::authoring::{
    application::ApplicationRead, compilation::*, recording::*, revision::ProjectSnapshot,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Controls {
    deny_compile: Cell<bool>,
    deny_activation: Cell<bool>,
    refuse_prepare: Cell<bool>,
    refuse_adopted: Cell<bool>,
    reuse_previous_sequence: Cell<bool>,
    previous_sequence: Cell<Option<CompilationSequence>>,
    foreign_installed_owner: RefCell<Option<RuntimeOwnerIdentity>>,
    deny_bind: Cell<bool>,
    fail_end_read: Cell<bool>,
    deny_qualification: Cell<bool>,
    refuse_collected_before: Cell<bool>,
    foreign_token: RefCell<Option<ActivationToken>>,
    grants: Cell<CaptureRowCount>,
    compilations: Cell<usize>,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            deny_compile: Cell::new(false),
            deny_activation: Cell::new(false),
            refuse_prepare: Cell::new(false),
            refuse_adopted: Cell::new(false),
            reuse_previous_sequence: Cell::new(false),
            previous_sequence: Cell::new(None),
            foreign_installed_owner: RefCell::new(None),
            deny_bind: Cell::new(false),
            fail_end_read: Cell::new(false),
            deny_qualification: Cell::new(false),
            refuse_collected_before: Cell::new(false),
            foreign_token: RefCell::new(None),
            grants: Cell::new(CaptureRowCount::new(0)),
            compilations: Cell::new(0),
        }
    }
}
struct Grant(Rc<Controls>);
impl Drop for Grant {
    fn drop(&mut self) {
        self.0
            .grants
            .set(CaptureRowCount::new(self.0.grants.get().get() - 1));
    }
}
struct Program {
    owner: RuntimeOwnerIdentity,
    session: RuntimeSessionId,
    sequence: CompilationSequence,
    snapshot: ProjectSnapshot,
    _grant: Grant,
}
#[derive(Default)]
struct Status {
    owner: Option<RuntimeOwnerIdentity>,
    ending: bool,
    ended: bool,
    qualified: bool,
    confirmation_failed: bool,
    diagnostic: Option<&'static str>,
    notice: Option<ConfirmedActivation>,
    quoted_revision: Option<perty_project::authoring::revision::ProjectRevision>,
    compiled_revision: Option<perty_project::authoring::revision::ProjectRevision>,
}
struct Backend {
    notes: fixture::Backend,
    controls: Rc<Controls>,
    status: Status,
    live: Option<Program>,
    pending: Option<(Program, ActivationToken)>,
    retry_token: Option<ActivationToken>,
    rendered: bool,
    ever_opened: bool,
}
impl Backend {
    fn empty(&self) -> bool {
        self.live.is_none()
            && self.pending.is_none()
            && self.retry_token.is_none()
            && self.controls.grants.get().get() == 0
    }
}
impl CaptureBackend for Backend {
    type Context = ArmContext;
    type Take = usize;
    type Quality = u64;
    type ArmInput = Vec<ProjectedRecordedNote>;
    type PreparedArm = Vec<ProjectedRecordedNote>;
    type Input = fixture::Input;
    type InputReceipt = ();
    type Reservation<'a> = <fixture::Backend as CaptureBackend>::Reservation<'a>;
    fn managed_runtime(&self) -> bool {
        true
    }
    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(4096)
    }
    fn has_active_capture(&self) -> bool {
        self.notes.has_active_capture()
    }
    fn retained_count(&self) -> CaptureRowCount {
        self.notes.retained_count()
    }
    fn prepare_arm(
        &self,
        c: &ArmContext,
        r: &ApplicationRead,
        i: Self::ArmInput,
    ) -> Result<Self::PreparedArm, BackendError> {
        self.notes.prepare_arm(c, r, i)
    }
    fn arm_bytes(&self, a: &Self::PreparedArm) -> RecordingBytes {
        self.notes.arm_bytes(a)
    }
    fn arm(&mut self, a: Self::PreparedArm) -> Result<usize, BackendError> {
        self.notes.arm(a)
    }
    fn consume(&mut self, t: usize, i: Self::Input) -> Result<(), BackendError> {
        self.notes.consume(t, i)
    }
    fn observe(&self, t: usize) -> Result<BackendObservation<u64>, BackendError> {
        self.notes.observe(t)
    }
    fn project(
        &mut self,
        t: usize,
        l: RecordingLimits,
    ) -> Result<OwnedNoteProjection, BackendError> {
        self.notes.project(t, l)
    }
    fn reserve(
        &mut self,
        t: usize,
        e: BackendObservation<u64>,
    ) -> Result<Self::Reservation<'_>, BackendError> {
        self.notes.reserve(t, e)
    }
    fn discard(&mut self, t: usize, e: BackendObservation<u64>) -> Result<(), BackendError> {
        self.notes.discard(t, e)
    }
    fn preflight_runtime_bind(&self, current: &ApplicationRead) -> Result<(), BackendError> {
        if self.controls.deny_bind.get()
            || !self.empty()
            || (self.ever_opened && !self.status.ended)
        {
            return Err(BackendError::Message("not retired for binding".into()));
        }
        let _ = current;
        Ok(())
    }
    fn bind_runtime(&mut self, current: &ApplicationRead) {
        self.status = Status {
            owner: Some(current.runtime().owner_identity().clone()),
            ended: current.runtime().is_ended(),
            ..Status::default()
        };
        self.ever_opened = false;
    }
    fn runtime_admission_ready(&self) -> Result<(), BackendError> {
        if self.status.ending || self.status.ended {
            Err(BackendError::Message("ending or ended".into()))
        } else {
            Ok(())
        }
    }
    fn runtime_end_ready(&self) -> Result<bool, BackendError> {
        if self.controls.fail_end_read.get() {
            return Err(BackendError::Message("end observation unavailable".into()));
        }
        Ok(self.empty())
    }
    fn runtime_ending(&self) -> bool {
        self.status.ending
    }
    fn runtime_session_ended(&mut self, current: &ApplicationRead) {
        assert!(current.runtime().is_ended());
        self.status.ending = false;
        self.status.ended = true;
        self.status.qualified = false;
    }
    fn runtime_release_ready(&self, current: &ApplicationRead) -> Result<bool, BackendError> {
        Ok(self.empty() && (!self.ever_opened || current.runtime().is_ended()))
    }
}
fn diagnostic() -> RuntimeDiagnostics {
    RuntimeDiagnostics::new(vec![RuntimeDiagnostic {
        code: RuntimeDiagnosticCode::AdmissionRefused,
        message: "injected managed host refusal".into(),
    }])
    .unwrap()
}
impl CaptureRuntimeBackend<Program> for Backend {
    type CompilationGrant = Grant;
    type ActivationGrant = ();
    type ConfirmationGrant = ();
    type RenderInput<'a> = &'a mut [bool];
    type RenderReceipt = ();
    type RuntimeStatus = Status;
    fn reserve_compilation(
        &mut self,
        input: RuntimeCompilationInput<'_>,
    ) -> Result<RuntimeReservation<Grant>, BackendError> {
        self.status.quoted_revision = Some(input.snapshot().revision());
        if self.controls.deny_compile.get() {
            return Err(BackendError::Message("grant unavailable".into()));
        }
        self.controls
            .grants
            .set(CaptureRowCount::new(self.controls.grants.get().get() + 1));
        Ok(RuntimeReservation::Reserved(Grant(Rc::clone(
            &self.controls,
        ))))
    }
    fn compile_runtime(
        &mut self,
        t: &CompilationTicket,
        g: Grant,
    ) -> Result<Program, RuntimeDiagnostics> {
        assert!(self.controls.grants.get().get() > 0);
        self.controls
            .compilations
            .set(self.controls.compilations.get() + 1);
        self.status.compiled_revision = Some(t.snapshot().revision());
        let sequence = if self.controls.reuse_previous_sequence.get() {
            self.controls
                .previous_sequence
                .get()
                .unwrap_or(t.sequence())
        } else {
            t.sequence()
        };
        self.controls.previous_sequence.set(Some(t.sequence()));
        Ok(Program {
            owner: t.owner_identity(),
            session: t.session(),
            sequence,
            snapshot: t.snapshot().clone(),
            _grant: g,
        })
    }
    fn reserve_activation(
        &mut self,
        p: RuntimePreparedInput<'_, Program>,
        current: &ApplicationRead,
    ) -> Result<RuntimeReservation<()>, BackendError> {
        if !current.same_project_lifetime(&p.program().snapshot)
            || p.revision() != p.program().snapshot.revision()
            || p.sequence() != p.program().sequence
            || p.program().session != current.runtime().session()
            || &p.program().owner != current.runtime().owner_identity()
        {
            return Err(BackendError::Message(
                "private compiler seal does not match prepared work".into(),
            ));
        }
        if self.controls.deny_activation.get() {
            Err(BackendError::Message("slot busy".into()))
        } else {
            Ok(RuntimeReservation::Reserved(()))
        }
    }
    fn prepare_runtime(
        &mut self,
        r: ActivationRequest<Program>,
        (): (),
        current: &ApplicationRead,
    ) -> Result<(), RuntimePreparationRefusal<Program>> {
        let p = r.program();
        let matches = current.same_project_lifetime(&p.snapshot)
            && &p.owner == current.runtime().owner_identity()
            && p.session == current.runtime().session()
            && p.session == r.token().session()
            && p.sequence == r.token().sequence()
            && p.snapshot.revision() == r.token().revision()
            && current.runtime().installing() == Some(r.token().revision());
        if !matches || self.controls.refuse_prepare.get() {
            return Err(RuntimePreparationRefusal {
                request: r,
                diagnostics: diagnostic(),
            });
        }
        assert!(self.pending.is_none());
        self.pending = Some(r.into_parts());
        self.rendered = false;
        Ok(())
    }
    fn render_runtime(&mut self, out: &mut [bool]) {
        out.fill(true);
        self.rendered = true;
    }
    fn collect_runtime(&mut self) -> RuntimeCollection {
        if let Some(t) = self.retry_token.take() {
            return RuntimeCollection::Applied(t, ());
        }
        if self.controls.refuse_collected_before.get()
            && let Some((p, t)) = self.pending.take()
        {
            drop(p);
            return RuntimeCollection::RefusedBeforeAdoption(t, diagnostic());
        }
        if self.rendered
            && let Some((p, t)) = self.pending.take()
        {
            let mut p = p;
            if let Some(owner) = self.controls.foreign_installed_owner.borrow().as_ref() {
                p.owner = owner.clone();
            }
            self.live = Some(p);
            self.ever_opened = true;
            if let Some(foreign) = self.controls.foreign_token.borrow_mut().take() {
                self.retry_token = Some(t);
                return RuntimeCollection::Applied(foreign, ());
            }
            if self.controls.refuse_adopted.get() {
                self.status.qualified = false;
                return RuntimeCollection::RefusedAfterAdoption(t, diagnostic());
            }
            return RuntimeCollection::Applied(t, ());
        }
        if self.status.ending && self.pending.is_none() {
            self.live = None;
        }
        RuntimeCollection::Pending
    }
    fn runtime_confirmed(&mut self, n: ConfirmedActivation, (): ()) -> RuntimeConfirmation {
        self.status.qualified = self.live.as_ref().is_some_and(|p| {
            &p.owner == n.owner_identity()
                && Some(&p.owner) == self.status.owner.as_ref()
                && p.session == n.session()
                && p.sequence == n.sequence()
                && p.snapshot.revision() == n.revision()
        }) && !self.controls.deny_qualification.get();
        self.status.diagnostic = if self.status.qualified {
            None
        } else {
            Some("retained native receipt/program does not qualify")
        };
        if self.status.qualified {
            self.status.notice = Some(n);
            RuntimeConfirmation::Qualified
        } else {
            self.status.notice = None;
            RuntimeConfirmation::Unqualified(n, diagnostic())
        }
    }
    fn runtime_confirmation_failed(&mut self, _: &CoordinatorError, _: Option<()>) {
        self.status.confirmation_failed = true;
        self.status.diagnostic = Some("coordinator rejected collected activation token");
        self.status.qualified = false;
    }
    fn request_runtime_end(&mut self) -> Result<(), BackendError> {
        self.status.ending = true;
        Ok(())
    }
    fn runtime_status(&self) -> &Status {
        &self.status
    }
}
fn backend(controls: &Rc<Controls>) -> Backend {
    Backend {
        notes: fixture::Backend::default(),
        controls: Rc::clone(controls),
        status: Status::default(),
        live: None,
        pending: None,
        retry_token: None,
        rendered: false,
        ever_opened: false,
    }
}
fn owner() -> (RecordingOwner<Program, Backend>, Rc<Controls>) {
    let controls = Rc::new(Controls::default());
    let backend = backend(&controls);
    (
        RecordingOwner::new(fixture::service(8), backend, fixture::limits()).unwrap(),
        controls,
    )
}
#[test]
fn grants_and_slot_preflight_refuse_before_consuming_work_and_collection_confirms() {
    let (mut o, c) = owner();
    c.deny_compile.set(true);
    assert!(o.compile_runtime().is_err());
    assert_eq!(c.compilations.get(), 0);
    assert!(o.read().runtime().queued().is_some());
    c.deny_compile.set(false);
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    c.deny_activation.set(true);
    assert!(o.prepare_runtime_activation().is_err());
    assert!(o.read().runtime().prepared().is_some());
    assert!(o.read().runtime().installing().is_none());
    c.deny_activation.set(false);
    assert!(o.prepare_runtime_activation().unwrap());
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    );
    assert!(o.read().runtime().audible_sequence().is_none());
    o.render_runtime(&mut [false; 4]);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    );
    assert!(
        o.runtime_backend_status()
            .notice
            .as_ref()
            .unwrap()
            .matches(o.read().runtime())
    );
    assert!(
        !o.runtime_backend_status()
            .notice
            .as_ref()
            .unwrap()
            .matches(owner().0.read().runtime())
    );
    assert!(o.can_close().is_err());
    assert!(o.observe_session_ended().is_err());
    o.request_runtime_end().unwrap();
    assert!(o.compile_runtime().is_err());
    assert!(o.prepare_runtime_activation().is_err());
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    ));
    assert!(o.read().runtime().is_ended());
    assert_eq!(c.grants.get().get(), 0);
    o.can_close().unwrap();
    assert!(matches!(o.close(), RecordingClose::Closed { .. }));
}
#[test]
fn ending_drops_untransferred_prepared_program_without_stranding_its_grant() {
    let (mut o, c) = owner();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert_eq!(c.grants.get().get(), 1);
    o.request_runtime_end().unwrap();
    assert_eq!(c.grants.get().get(), 0);
    assert!(o.read().runtime().prepared().is_none());
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    );
    assert!(o.read().runtime().is_ended());
    let session = o.read().runtime().session();
    assert_ne!(o.begin_session().unwrap(), session);
    assert!(!o.runtime_backend_status().ended);
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
}
#[test]
fn ending_keeps_installing_token_until_collection_and_close_keeps_both_owners() {
    let (mut o, c) = owner();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(o.prepare_runtime_activation().unwrap());
    o.request_runtime_end().unwrap();
    assert!(o.observe_session_ended().is_err());
    let RecordingClose::Retained(mut o) = o.close() else {
        panic!("lost pending owners")
    };
    assert!(o.read().runtime().installing().is_some());
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    assert!(!o.read().runtime().is_ended());
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    );
    assert!(o.read().runtime().is_ended());
    assert_eq!(c.grants.get().get(), 0);
}
#[test]
fn post_adoption_refusal_clears_audible_but_retains_host_program() {
    let (mut o, c) = owner();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(o.prepare_runtime_activation().unwrap());
    c.refuse_adopted.set(true);
    o.render_runtime(&mut [false; 4]);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Refused
    );
    assert!(o.read().runtime().audible().is_none());
    assert!(o.read().runtime().last_failure().is_some());
    assert!(!o.runtime_backend_status().qualified);
    assert_eq!(c.grants.get().get(), 1);
    assert!(o.can_close().is_err());
    o.request_runtime_end().unwrap();
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    );
    assert_eq!(c.grants.get().get(), 0);
}

#[test]
fn runtime_end_preserves_recording_row_and_new_session_waits_for_explicit_disposal() {
    let (mut o, _) = owner();
    let arm = fixture::context(
        o.read().snapshot().clone(),
        perty_project::authoring::operations::NoteCommitMode::Overdub,
    );
    let draft = arm.first_draft();
    let attempt = o.arm(arm, vec![fixture::note(120, 240)]).unwrap();
    o.input(attempt.capture(), fixture::Input::Seal).unwrap();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(o.prepare_runtime_activation().unwrap());
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    o.request_runtime_end().unwrap();
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Pending
    );
    assert!(o.read().runtime().is_ended());
    assert!(o.begin_session().is_err());
    assert_eq!(o.enumerate().unwrap().len(), 1);
    let reply = o.commit(&attempt, draft).unwrap();
    let binding = reply.binding.clone();
    let quality = reply.quality.version;
    assert_eq!(
        reply.historical.effect(),
        perty_project::authoring::operations::OperationEffect::Complete
    );
    o.acknowledge_result(&binding).unwrap();
    o.acknowledge_quality(attempt.capture(), quality).unwrap();
    assert_eq!(
        o.dispose(&attempt.capture().disposal_identity()).unwrap(),
        RetainedStatus::Resolved
    );
    assert!(o.begin_session().is_ok());
}

#[test]
fn queued_snapshot_is_quoted_and_compiled_even_when_editor_only_editing_is_newer() {
    use perty_project::authoring::operations::{
        AtomicEdit, EditorEdit, OperationEffect, ProjectOperation,
    };
    let (mut o, _) = owner();
    let original = o.read().snapshot().clone();
    let result = o
        .edit(
            original.revision().expected(),
            AtomicEdit::single(ProjectOperation::Editor(EditorEdit::SetRowGrid(
                perty_project::editor::EditorRowGrid {
                    rows: perty_project::editor::EditorRowCount::try_from(32).unwrap(),
                    ticks_per_row: perty_project::editor::EditorTicksPerRow::try_from(120).unwrap(),
                },
            ))),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    assert_ne!(o.read().snapshot().revision(), original.revision());
    assert_eq!(o.read().runtime().queued(), Some(original.revision()));
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert_eq!(
        o.runtime_backend_status().quoted_revision,
        Some(original.revision())
    );
    assert_eq!(
        o.runtime_backend_status().compiled_revision,
        Some(original.revision())
    );
}
#[test]
fn preparation_refusal_returns_original_token_and_destroys_only_uninstalled_program() {
    let (mut o, c) = owner();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    c.refuse_prepare.set(true);
    assert!(!o.prepare_runtime_activation().unwrap());
    assert_eq!(c.grants.get().get(), 0);
    assert!(o.read().runtime().installing().is_none());
    assert!(o.read().runtime().last_failure().is_some());
    assert!(o.read().runtime().audible().is_none());
}

#[test]
fn managed_activation_cannot_escape_its_backend_or_disappear_through_close() {
    let (mut o, _) = owner();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(matches!(
        o.take_activation(),
        Err(RecordingError::Intent(_))
    ));
    assert!(o.read().runtime().prepared().is_some());
    assert!(o.read().runtime().installing().is_none());
    assert!(o.observe_session_ended().is_err());
    let RecordingClose::Retained(mut o) = o.close() else {
        panic!("lost prepared managed program")
    };
    o.request_runtime_end().unwrap();
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    o.can_close().unwrap();
}

fn compile_and_prepare(o: &mut RecordingOwner<Program, Backend>) {
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(o.prepare_runtime_activation().unwrap());
}
fn plan_edit(o: &mut RecordingOwner<Program, Backend>) {
    use perty_project::{authoring::operations::*, document::TrackMetadata, values::ProjectColor};
    let result = o
        .edit(
            o.read().snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Automation {
                metadata: TrackMetadata {
                    name: "Managed replacement".into(),
                    description: String::new(),
                    color: ProjectColor::new([0; 4]),
                },
                enabled: true,
                target: None,
            })),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
}
#[test]
fn closed_pair_reconstructs_ended_binding_then_begins_a_fresh_session() {
    let (mut o, _) = owner();
    compile_and_prepare(&mut o);
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    o.request_runtime_end().unwrap();
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    let session = o.read().runtime().session();
    let RecordingClose::Closed {
        application,
        backend,
    } = o.close()
    else {
        panic!("retired pair retained")
    };
    let mut o = RecordingOwner::new(application, backend, fixture::limits()).unwrap();
    assert!(o.runtime_backend_status().ended);
    assert_ne!(o.begin_session().unwrap(), session);
    compile_and_prepare(&mut o);
}
#[test]
fn qualification_checks_retained_program_and_retains_unqualified_installation() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    c.deny_qualification.set(true);
    o.render_runtime(&mut [false; 4]);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Unqualified)
    );
    assert!(o.read().runtime().audible_sequence().is_none());
    assert!(!o.runtime_backend_status().qualified);
    assert!(o.runtime_backend_status().notice.is_none());
    assert!(o.read().runtime().last_failure().is_some());
    assert_eq!(c.grants.get().get(), 1);
    assert!(o.can_close().is_err());
}
#[test]
fn foreign_collected_token_reports_failure_without_destroying_installed_program() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    let mut foreign = CompilationCoordinator::new(o.read().snapshot().clone());
    let ticket = foreign.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        foreign.finish_compilation(ticket, Ok(())).unwrap(),
        CompilationCompletion::Prepared
    ));
    let (_, token) = foreign.take_activation().unwrap().unwrap().into_parts();
    *c.foreign_token.borrow_mut() = Some(token);
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime(),
        Err(RecordingError::Runtime(CoordinatorError::ForeignTicket))
    ));
    assert!(o.runtime_backend_status().confirmation_failed);
    assert!(!o.runtime_backend_status().qualified);
    assert!(o.runtime_backend_status().diagnostic.is_some());
    assert_eq!(c.grants.get().get(), 1);
    assert!(o.read().runtime().installing().is_some());
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    );
}
#[test]
fn collected_pre_adoption_refusal_preserves_old_audible_program_and_notice() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    let audible = o.read().runtime().audible_sequence();
    plan_edit(&mut o);
    compile_and_prepare(&mut o);
    c.refuse_collected_before.set(true);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Refused
    );
    assert_eq!(o.read().runtime().audible_sequence(), audible);
    assert!(
        o.runtime_backend_status()
            .notice
            .as_ref()
            .unwrap()
            .matches(o.read().runtime())
    );
    assert!(o.runtime_backend_status().qualified);
    assert_eq!(c.grants.get().get(), 1);
}
#[test]
fn end_failure_does_not_erase_applied_outcome_and_ended_request_does_not_relatch() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    o.request_runtime_end().unwrap();
    c.fail_end_read.set(true);
    o.render_runtime(&mut [false; 4]);
    let reply = o.collect_runtime().unwrap();
    assert_eq!(
        reply.activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
    );
    assert!(matches!(
        reply.end,
        RuntimeEndProgress::Refused(RecordingError::Backend(_))
    ));
    c.fail_end_read.set(false);
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert!(matches!(
        o.request_runtime_end(),
        Err(RecordingError::Runtime(CoordinatorError::SessionEnded))
    ));
    assert!(!o.runtime_backend_status().ending);
}
#[test]
fn ending_with_backend_owned_token_polls_pending_until_collected_refusal() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    o.request_runtime_end().unwrap();
    let reply = o.collect_runtime().unwrap();
    assert_eq!(reply.activation, RuntimeCollectionStatus::Pending);
    assert!(matches!(reply.end, RuntimeEndProgress::Pending));
    c.refuse_collected_before.set(true);
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
}
#[test]
fn edits_during_ending_survive_canonical_but_do_not_keep_runtime_admission_alive() {
    let (mut o, _) = owner();
    compile_and_prepare(&mut o);
    o.request_runtime_end().unwrap();
    plan_edit(&mut o);
    let edited = o.read().snapshot().revision();
    assert!(o.read().runtime().queued().is_some());
    assert!(o.compile_runtime().is_err());
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    assert_eq!(o.read().snapshot().revision(), edited);
    assert!(o.read().runtime().queued().is_none());
    assert!(o.begin_session().is_ok());
    assert_eq!(o.read().runtime().queued(), Some(edited));
}
#[test]
fn newer_prepared_plan_survives_older_adoption_refusal() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    plan_edit(&mut o);
    let revision = o.read().snapshot().revision();
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    c.refuse_adopted.set(true);
    o.render_runtime(&mut [false; 4]);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Refused
    );
    assert_eq!(o.read().runtime().prepared(), Some(revision));
    c.refuse_adopted.set(false);
    assert!(o.prepare_runtime_activation().unwrap());
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    assert_eq!(o.read().runtime().audible(), Some(revision));
}
#[test]
fn refused_session_preflight_or_coordinator_admission_leaves_binding_unchanged() {
    let (mut o, c) = owner();
    let session = o.read().runtime().session();
    let owner = o.runtime_backend_status().owner.clone();
    assert!(matches!(
        o.begin_session(),
        Err(RecordingError::Runtime(
            CoordinatorError::SessionStillActive
        ))
    ));
    assert_eq!(o.runtime_backend_status().owner, owner);
    assert_eq!(o.read().runtime().session(), session);
    o.request_runtime_end().unwrap();
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    c.deny_bind.set(true);
    assert!(matches!(o.begin_session(), Err(RecordingError::Backend(_))));
    assert!(o.runtime_backend_status().ended);
    assert_eq!(o.read().runtime().session(), session);
    assert_eq!(o.runtime_backend_status().owner, owner);
}
#[test]
fn managed_host_cannot_start_an_unreserved_manual_compilation() {
    let (mut o, c) = owner();
    assert!(matches!(
        o.begin_compilation(),
        Err(RecordingError::Intent(_))
    ));
    assert_eq!(c.compilations.get(), 0);
    assert_eq!(c.grants.get().get(), 0);
    assert!(o.read().runtime().queued().is_some());
}

#[test]
fn managed_host_rejects_manual_finish_without_consuming_queued_work() {
    let (mut o, c) = owner();
    let mut foreign = CompilationCoordinator::<()>::new(o.read().snapshot().clone());
    let ticket = foreign.begin_compilation().unwrap().unwrap();
    assert!(matches!(
        o.finish_compilation(ticket, Err(diagnostic())),
        Err(RecordingError::Intent(_))
    ));
    assert_eq!(c.grants.get().get(), 0);
    assert_eq!(c.compilations.get(), 0);
    assert!(o.read().runtime().queued().is_some());
    assert!(o.read().runtime().last_failure().is_none());
}

#[test]
fn private_program_sequence_mismatch_refuses_before_taking_activation() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    let audible = o.read().runtime().audible_sequence();
    // Recompile the same revision with distinct Work, retaining an old private
    // sequence to make revision-only matching insufficient.
    let snapshot = o.read().snapshot().clone();
    o.request_runtime_plan().unwrap();
    assert_eq!(o.read().snapshot().revision(), snapshot.revision());
    c.reuse_previous_sequence.set(true);
    assert!(matches!(
        o.compile_runtime().unwrap(),
        Some(CompilationCompletion::Prepared)
    ));
    assert!(matches!(
        o.prepare_runtime_activation(),
        Err(RecordingError::Backend(_))
    ));
    assert_eq!(o.read().runtime().audible_sequence(), audible);
    assert!(o.read().runtime().installing().is_none());
    assert_eq!(
        o.runtime_backend_status()
            .notice
            .as_ref()
            .unwrap()
            .revision(),
        snapshot.revision()
    );
    assert_eq!(c.grants.get().get(), 2);
}
#[test]
fn qualification_rejects_a_foreign_installed_owner_with_all_other_seal_fields_unchanged() {
    let (mut o, c) = owner();
    compile_and_prepare(&mut o);
    let foreign = CompilationCoordinator::<()>::new(o.read().snapshot().clone());
    *c.foreign_installed_owner.borrow_mut() = Some(foreign.observation().owner_identity().clone());
    o.render_runtime(&mut [false; 4]);
    assert_eq!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(RuntimeQualification::Unqualified)
    );
    assert!(!o.runtime_backend_status().qualified);
    assert!(o.runtime_backend_status().diagnostic.is_some());
    assert!(o.runtime_backend_status().notice.is_none());
    assert!(o.read().runtime().audible().is_none());
    assert!(o.read().runtime().last_failure().is_some());
    assert_eq!(c.grants.get().get(), 1);
}
#[test]
fn managed_construction_rejects_foreign_compiling_prepared_installing_or_audible_claims() {
    #[derive(Clone, Copy)]
    enum Stage {
        Compiling,
        Prepared,
        Installing,
        Audible,
    }
    for stage in [
        Stage::Compiling,
        Stage::Prepared,
        Stage::Installing,
        Stage::Audible,
    ] {
        let mut application = fixture::service::<()>(8);
        let ticket = application.begin_compilation().unwrap().unwrap();
        match stage {
            Stage::Compiling => drop(ticket),
            _ => {
                assert!(matches!(
                    application.finish_compilation(ticket, Ok(())).unwrap(),
                    CompilationCompletion::Prepared
                ));
                if matches!(stage, Stage::Installing | Stage::Audible) {
                    let (_, token) = application.take_activation().unwrap().unwrap().into_parts();
                    if matches!(stage, Stage::Audible) {
                        application.confirm_activation(token).unwrap();
                    }
                }
            }
        }
        let controls = Rc::new(Controls::default());
        let before = application.read().runtime().editing();
        let result = RecordingOwner::new(application, backend(&controls), fixture::limits());
        let Err(error) = result else {
            panic!("bound an unrelated runtime claim")
        };
        assert!(matches!(error.reason, RecordingError::Intent(_)));
        assert!(error.backend.status.owner.is_none());
        assert_eq!(error.application.read().runtime().editing(), before);
    }
}

#[test]
fn managed_manual_confirmation_and_refusal_are_closed_without_consuming_prepared_work() {
    enum Bypass {
        Confirm,
        Refuse,
        RejectAdopted,
    }
    for bypass in [Bypass::Confirm, Bypass::Refuse, Bypass::RejectAdopted] {
        let (mut o, _) = owner();
        compile_and_prepare(&mut o);
        o.render_runtime(&mut [false; 4]);
        assert!(matches!(
            o.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(_)
        ));
        let revision = o.read().snapshot().revision();
        o.request_runtime_plan().unwrap();
        assert!(matches!(
            o.compile_runtime().unwrap(),
            Some(CompilationCompletion::Prepared)
        ));
        assert!(matches!(
            o.take_activation(),
            Err(RecordingError::Intent(_))
        ));
        let mut foreign = CompilationCoordinator::new(o.read().snapshot().clone());
        let ticket = foreign.begin_compilation().unwrap().unwrap();
        assert!(matches!(
            foreign.finish_compilation(ticket, Ok(())).unwrap(),
            CompilationCompletion::Prepared
        ));
        let ((), token) = foreign.take_activation().unwrap().unwrap().into_parts();
        let refusal = match bypass {
            Bypass::Confirm => o.confirm_activation(token),
            Bypass::Refuse => o.refuse_activation(token, diagnostic()),
            Bypass::RejectAdopted => o.reject_adopted_activation(token, diagnostic()),
        };
        assert!(matches!(refusal, Err(RecordingError::Intent(_))));
        assert!(o.read().runtime().prepared().is_some());
        assert!(o.read().runtime().installing().is_none());
        assert!(
            o.runtime_backend_status()
                .notice
                .as_ref()
                .unwrap()
                .matches(o.read().runtime())
        );
        assert!(o.prepare_runtime_activation().unwrap());
        o.render_runtime(&mut [false; 4]);
        assert_eq!(
            o.collect_runtime().unwrap().activation,
            RuntimeCollectionStatus::Applied(RuntimeQualification::Qualified)
        );
        assert!(
            o.runtime_backend_status()
                .notice
                .as_ref()
                .unwrap()
                .matches(o.read().runtime())
        );
        assert_eq!(o.read().snapshot().revision(), revision);
        assert!(o.history().is_empty());
    }
}
#[test]
fn managed_close_requires_actual_backend_retirement_before_rebuild() {
    let (mut o, _) = owner();
    compile_and_prepare(&mut o);
    o.render_runtime(&mut [false; 4]);
    assert!(matches!(
        o.collect_runtime().unwrap().activation,
        RuntimeCollectionStatus::Applied(_)
    ));
    let RecordingClose::Retained(mut o) = o.close() else {
        panic!("returned incompatible runtime claims")
    };
    o.request_runtime_end().unwrap();
    assert!(matches!(
        o.collect_runtime().unwrap().end,
        RuntimeEndProgress::Ended
    ));
    let RecordingClose::Closed {
        application,
        backend,
    } = o.close()
    else {
        panic!("retired pair retained")
    };
    let mut o = RecordingOwner::new(application, backend, fixture::limits()).unwrap();
    assert!(o.begin_session().is_ok());
}
