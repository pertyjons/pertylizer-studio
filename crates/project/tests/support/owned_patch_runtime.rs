//! Actual managed compiler, serial owning session and exact running reset.
//! Exact software PCM source integration; full native-host qualification remains open.
use super::super::program_storage::NativeCompilerGrant;
pub(crate) use super::*;
#[path = "owned_patch_runtime_family.rs"]
mod family;
use family::{NativeCollected, NativeConfirmedActivation, NativeFamilyOwners, NativeRunningGrant};
#[path = "owned_patch_runtime_capture.rs"]
mod capture;
pub(crate) use capture::*;
pub(crate) use perty_project::authoring::{
    application::ApplicationRead,
    compilation::{
        ActivationRequest, ActivationToken, ActiveConfirmation, CompilationTicket,
        ConfirmationGrant, ConfirmedActivation, CoordinatorError, RuntimeCompilationInput,
        RuntimeDiagnosticBuffer, RuntimeDiagnosticCode, RuntimeDiagnosticTextLimit,
        RuntimeDiagnostics, RuntimeOwnerIdentity, RuntimePreparedInput, RuntimeSessionId,
    },
    recording::*,
};

pub(crate) struct CompilationGrant {
    diagnostics: RuntimeDiagnosticBuffer,
    compiler: NativeCompilerGrant,
}
pub(crate) struct NativeConfirmationGrant {
    diagnostics: RuntimeDiagnosticBuffer,
    observation: ConfirmationGrant,
}
impl NativeConfirmationGrant {
    fn reserve(
        storage: &RuntimeStorage,
        text: RuntimeDiagnosticTextLimit,
    ) -> std::result::Result<Self, BackendError> {
        Ok(Self {
            diagnostics: RuntimeDiagnosticBuffer::reserve(storage, text)?,
            observation: ConfirmationGrant::reserve(storage)?,
        })
    }
    fn finish(
        self,
        code: RuntimeDiagnosticCode,
        error: &impl std::fmt::Display,
    ) -> RuntimeDiagnostics {
        self.diagnostics.finish(code, error)
    }
}
pub(crate) struct ActivationGrant {
    diagnostics: NativeConfirmationGrant,
    native: NativeActivationKind,
}
enum NativeActivationKind {
    Initial(NativeActivationGrant),
    Running(NativeRunningGrant),
}
#[derive(Default)]
pub(crate) struct NativeStatus {
    pub(crate) binding: Option<(RuntimeOwnerIdentity, RuntimeSessionId)>,
    pub(crate) confirmed: Option<NativeConfirmedActivation>,
    pub(crate) qualified: bool,
    pub(crate) ending: bool,
    pub(crate) ended: bool,
    pub(crate) fault: Option<&'static str>,
    pub(crate) render_fault: Option<ScheduledRenderError>,
    pub(crate) fault_reported: bool,
    pub(crate) close_confirmed: bool,
    pub(crate) close_refused: bool,
    pub(crate) confirmation_failed: bool,
    pub(crate) last_replacement:
        Option<perty_engine::host::session::transfer::replacement::PlanReplacementReceipt>,
    pub(crate) waiting_prefix: Option<perty_engine::time::FrameCount>,
    pub(crate) rendered_since_bind: bool,
}
impl NativeStatus {
    fn fail(&mut self, message: &'static str) {
        self.qualified = false;
        if self.fault.is_none() {
            self.fault = Some(message);
            self.fault_reported = false;
        }
    }
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeFailureControl {
    #[default]
    Disabled,
    Qualification,
    CollectionAfterQualification,
    Close,
    PrematurePromotion,
    ProjectLedgerMissing,
    ProjectObserver,
    ProjectLedgerSwapOnBind,
    ProjectSuccessorProofRefused,
    ProjectRowFenceOnly,
    ProjectRetainedOnlyAfterBind,
    ProjectActiveOnlyAfterBind,
    ProjectLedgerSwapOnCompile,
    ProjectLedgerSwapOnRecompile,
    ProjectAdmissionRefused,
}
pub(crate) struct NativeBackend {
    storage: RuntimeStorage,
    selected: Vec<PlacementSourceRequest>,
    pub(crate) host: HostProfile,
    pub(crate) limits: NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
    transfers: SessionTransferLimits,
    text: RuntimeDiagnosticTextLimit,
    source_stop: perty_project::automation::SongTick,
    base: RecordingBytes,
    pub(crate) status: NativeStatus,
    pending: Option<ActivationToken>,
    activation_diagnostics: Option<NativeConfirmationGrant>,
    active_diagnostics: Option<RuntimeDiagnosticBuffer>,
    session: Option<NativeFamilyOwners>,
    sources: [Option<NativePcmSlot>; 2],
    last_take: NativeTakeSequence,
    capture_limits: perty_engine::profile::RecordingLimits,
    // Private negative controls inject cold refusals or binding-contract
    // violations. They cannot mint source authority.
    pub(crate) failure_control: NativeFailureControl,
}
#[derive(Clone, Copy)]
pub(crate) struct NativeBackendConfiguration {
    pub(crate) host: HostProfile,
    pub(crate) limits: NativeLimits,
    pub(crate) policy: MixPolicy,
    pub(crate) ownership: VoiceOwnership,
    pub(crate) transfers: SessionTransferLimits,
    pub(crate) text: RuntimeDiagnosticTextLimit,
    pub(crate) source_stop: perty_project::automation::SongTick,
    pub(crate) request_capacity: SourcePassCount,
    pub(crate) capture_limits: perty_engine::profile::RecordingLimits,
}
impl NativeBackend {
    pub(crate) fn new(
        storage: RuntimeStorage,
        configuration: NativeBackendConfiguration,
    ) -> std::result::Result<Self, BackendError> {
        let NativeBackendConfiguration {
            host,
            limits,
            policy,
            ownership,
            transfers,
            text,
            source_stop,
            request_capacity,
            capture_limits,
        } = configuration;
        let mut selected = Vec::new();
        selected
            .try_reserve_exact(request_capacity.get())
            .map_err(|_| BackendError::State("native request-buffer allocation refused"))?;
        if selected.capacity() > request_capacity.get() {
            return Err(BackendError::State(
                "native request buffer exceeds its fixed backing quote",
            ));
        }
        let request_layout = Layout::array::<PlacementSourceRequest>(selected.capacity())
            .map_err(|_| RuntimeStorageError::Overflow)?;
        let mut base = add(
            bytes::<Self>()?,
            RuntimeBytes::new(
                u64::try_from(request_layout.size()).map_err(|_| RuntimeStorageError::Overflow)?,
            ),
        )?;
        base = add(base, RuntimeStorage::fixed_bytes()?)?;
        base = add(
            base,
            RuntimeBytes::new(
                perty_engine::recording::pcm::custody_backing_bound()
                    .map_err(|_| BackendError::State("native PCM custody body quote refused"))?
                    .get(),
            ),
        )?;
        // Binding, collected confirmation and outstanding activation token each
        // hold independently charged owner-identity views. Inline headers are Self.
        for _ in 0..3 {
            base = add(base, RuntimeOwnerIdentity::backing_bytes()?)?;
        }
        Ok(Self {
            storage,
            selected,
            host,
            limits,
            policy,
            ownership,
            transfers,
            text,
            source_stop,
            base: RecordingBytes::new(base.as_u64()),
            status: NativeStatus::default(),
            pending: None,
            activation_diagnostics: None,
            active_diagnostics: None,
            session: None,
            sources: [None, None],
            last_take: NativeTakeSequence::ZERO,
            capture_limits,
            failure_control: NativeFailureControl::Disabled,
        })
    }
    fn bound(&self, current: &ApplicationRead) -> bool {
        self.status
            .binding
            .as_ref()
            .is_some_and(|(owner, session)| {
                owner == current.runtime().owner_identity()
                    && *session == current.runtime().session()
            })
    }
    fn released(&self) -> bool {
        self.session
            .as_ref()
            .is_none_or(NativeFamilyOwners::runtime_released)
            && self.pending.is_none()
            && self.activation_diagnostics.is_none()
            && self.active_diagnostics.is_none()
            && self.status.confirmed.is_none()
            && (self.status.fault.is_none() || self.status.fault_reported)
            && !self.status.confirmation_failed
            && self.storage.snapshot().programs_released()
    }
    fn source_confirmation(
        &self,
        current: &ApplicationRead,
    ) -> std::result::Result<&perty_project::authoring::compilation::ConfirmationView, BackendError>
    {
        let confirmed = self.status.confirmed.as_ref().ok_or(BackendError::State(
            "native source has no confirmed activation",
        ))?;
        if !self.bound(current)
            || !self.status.qualified
            || self.status.ending
            || self.status.ended
            || self.status.fault.is_some()
            || self.status.confirmation_failed
            || self.pending.is_some()
            || self.activation_diagnostics.is_some()
            || current.runtime().installing().is_some()
            || !confirmed.view().matches(current.runtime())
            || !confirmed.view().is_charged_to(&self.storage)
            || !self
                .session
                .as_ref()
                .is_some_and(|family| family.source_matches(confirmed))
        {
            return Err(BackendError::State(
                "native source does not match the qualified original plan and epoch",
            ));
        }
        Ok(confirmed.view())
    }
    fn fault_diagnostics(&self, buffer: RuntimeDiagnosticBuffer) -> RuntimeDiagnostics {
        if let Some(error) = self
            .session
            .as_ref()
            .and_then(NativeFamilyOwners::begin_error)
        {
            return buffer.finish(RuntimeDiagnosticCode::PublicationFailed, error);
        }
        if let Some(error) = self.status.render_fault {
            buffer.finish(RuntimeDiagnosticCode::PublicationFailed, &error)
        } else {
            buffer.finish(
                RuntimeDiagnosticCode::PublicationFailed,
                &self
                    .status
                    .fault
                    .unwrap_or("native runtime became unavailable"),
            )
        }
    }
    fn quote_error(error: ProgramStorageError) -> BackendError {
        match error {
            ProgramStorageError::Reservation(error) => error.into(),
            _ => BackendError::State("native compiler backing quote refused before compilation"),
        }
    }
    fn quote_refusal<G>(
        error: BackendError,
        diagnostics: RuntimeDiagnosticBuffer,
    ) -> std::result::Result<RuntimeReservation<G>, BackendError> {
        match error {
            BackendError::Storage(
                RuntimeStorageError::Bytes { .. }
                | RuntimeStorageError::Programs
                | RuntimeStorageError::RoleBusy(_),
            ) => Ok(RuntimeReservation::Refused(
                diagnostics.finish(RuntimeDiagnosticCode::AdmissionRefused, &error),
            )),
            other => Err(other),
        }
    }
    fn refresh_requests(
        &mut self,
        snapshot: &ProjectSnapshot,
    ) -> std::result::Result<(), BackendError> {
        self.selected.clear();
        if snapshot
            .document()
            .data()
            .transport
            .loop_region
            .is_some_and(|region| region.enabled)
        {
            return Err(BackendError::State(
                "native host transport-loop integration is incomplete",
            ));
        }
        for placement in &snapshot.document().data().placements {
            let perty_project::timeline::Placement::Pattern(placement) = placement else {
                return Err(BackendError::State(
                    "native host does not qualify authored automation placements",
                ));
            };
            let mut ordinal = 0u64;
            loop {
                let pass = perty_project::occurrence::PlacementPass::new(ordinal);
                match snapshot
                    .document()
                    .placement_clock_binding(placement.id, pass)
                {
                    Ok(binding) if binding.local_end().get() > 0 => {}
                    Err(
                        perty_project::note_placement_clock::PlacementNoteClockError::Unoccupied {
                            ..
                        },
                    ) => break,
                    _ => {
                        return Err(BackendError::State(
                            "queued native placement has an invalid occupied pass",
                        ));
                    }
                }
                if self.selected.len() == self.selected.capacity() {
                    return Err(BackendError::State(
                        "queued native passes exceed the fixed request capacity",
                    ));
                }
                // The canonical clock determines every occupied Clip/Repeat
                // pass. This paid base buffer never grows or pins a snapshot.
                self.selected.push(PlacementSourceRequest::new(
                    placement.id,
                    pass,
                    perty_project::occurrence::TransportPass::new(0),
                    self.source_stop,
                ));
                ordinal = ordinal.checked_add(1).ok_or(BackendError::State(
                    "queued native placement pass counter exhausted",
                ))?;
            }
        }
        Ok(())
    }
}
impl CaptureBackend for NativeBackend {
    type Context = RecordingIntent<NativePcmEvidence>;
    type Take = NativeTakeId;
    type Quality = NativePcmQuality;
    type ArmInput = NativeArmInput;
    type PreparedArm = NativePcmArm;
    type Input = NativeCaptureInput;
    type InputReceipt = ();
    type Reservation<'a> = NativeSourceReservation<'a>;
    fn managed_runtime(&self) -> bool {
        self.failure_control != NativeFailureControl::ProjectObserver
    }
    fn project_runtime_storage(&self) -> Option<&RuntimeStorage> {
        (self.failure_control != NativeFailureControl::ProjectLedgerMissing)
            .then_some(&self.storage)
    }
    fn base_bytes(&self) -> RecordingBytes {
        self.base
    }
    fn has_active_capture(&self) -> bool {
        match self.failure_control {
            NativeFailureControl::ProjectRowFenceOnly => false,
            NativeFailureControl::ProjectActiveOnlyAfterBind => {
                self.status.binding.is_some() && !self.status.ending && !self.status.ended
            }
            _ => self.pcm_active(),
        }
    }
    fn retained_count(&self) -> CaptureRowCount {
        let count = match self.failure_control {
            NativeFailureControl::ProjectRowFenceOnly => 0,
            NativeFailureControl::ProjectRetainedOnlyAfterBind => usize::from(
                self.status.binding.is_some() && !self.status.ending && !self.status.ended,
            ),
            _ => self.sources.iter().flatten().count(),
        };
        CaptureRowCount::new(count)
    }
    fn prepare_arm(
        &self,
        context: &Self::Context,
        current: &ApplicationRead,
        input: Self::ArmInput,
    ) -> std::result::Result<Self::PreparedArm, BackendError> {
        self.prepare_pcm_arm(context, current, input)
    }
    fn arm_bytes(&self, arm: &Self::PreparedArm) -> RecordingBytes {
        arm.charge()
    }
    fn arm(&mut self, arm: Self::PreparedArm) -> std::result::Result<Self::Take, BackendError> {
        self.install_pcm_arm(arm)
    }
    fn consume(
        &mut self,
        take: Self::Take,
        input: Self::Input,
    ) -> std::result::Result<(), BackendError> {
        self.consume_pcm(take, input)
    }
    fn observe(
        &self,
        take: Self::Take,
    ) -> std::result::Result<BackendObservation<Self::Quality>, BackendError> {
        self.observe_pcm(take)
    }
    fn project(
        &mut self,
        take: Self::Take,
        limits: RecordingLimits,
    ) -> std::result::Result<RecordingProjection<NativePcmEvidence>, BackendError> {
        self.project_pcm(take, limits)
    }
    fn reserve(
        &mut self,
        take: Self::Take,
        expected: BackendObservation<Self::Quality>,
    ) -> std::result::Result<Self::Reservation<'_>, BackendError> {
        self.reserve_pcm(take, expected)
    }
    fn discard(
        &mut self,
        take: Self::Take,
        expected: BackendObservation<Self::Quality>,
    ) -> std::result::Result<(), BackendError> {
        self.discard_pcm(take, expected)
    }
    fn preflight_runtime_bind(
        &self,
        current: &ApplicationRead,
    ) -> std::result::Result<(), BackendError> {
        if !self.released()
            || self.sources.iter().any(Option::is_some)
            || self
                .session
                .as_ref()
                .is_some_and(NativeFamilyOwners::has_retained_pcm)
            || (self.status.binding.is_some() && !self.status.ended)
        {
            return Err(BackendError::State(
                "native runtime must retire before binding another owner/session",
            ));
        }
        if current.runtime().is_ended() && current.runtime().audible().is_some() {
            return Err(BackendError::State(
                "ended coordinator still claims an audible revision",
            ));
        }
        Ok(())
    }
    fn bind_runtime(&mut self, current: &ApplicationRead) {
        if self.failure_control == NativeFailureControl::ProjectLedgerSwapOnBind {
            self.storage = RuntimeStorage::new(self.storage.limits());
        }
        self.session = None;
        self.status = NativeStatus {
            binding: Some((
                current.runtime().owner_identity().clone(),
                current.runtime().session(),
            )),
            ended: current.runtime().is_ended(),
            ..NativeStatus::default()
        };
    }
    fn runtime_admission_ready(&self) -> std::result::Result<(), BackendError> {
        if self.status.ending || self.status.ended || self.status.fault.is_some() {
            Err(BackendError::State(
                "native runtime is ending, ended or unqualified after a fault",
            ))
        } else {
            Ok(())
        }
    }
    fn runtime_end_ready(&self) -> std::result::Result<bool, BackendError> {
        Ok(self.status.ending && self.status.close_confirmed && self.released())
    }
    fn runtime_ending(&self) -> bool {
        self.status.ending
    }
    fn preflight_project_successor(
        &self,
        current: &ApplicationRead,
    ) -> std::result::Result<(), BackendError> {
        if self.failure_control == NativeFailureControl::ProjectSuccessorProofRefused {
            return Err(BackendError::State(
                "native successor qualification deliberately refused",
            ));
        }
        if self.status.rendered_since_bind
            || self.status.ending
            || self.status.ended
            || !self.bound(current)
        {
            return Err(BackendError::State(
                "native successor has rendered or lost its fresh binding",
            ));
        }
        Ok(())
    }
    fn runtime_session_ended(&mut self, _: &ApplicationRead) {
        self.status.ended = true;
        self.status.ending = false;
        self.status.qualified = false;
    }
    fn runtime_release_ready(
        &self,
        current: &ApplicationRead,
    ) -> std::result::Result<bool, BackendError> {
        Ok(self.released() && self.bound(current) && current.runtime().is_ended())
    }
}
impl CaptureRuntimeBackend<ManagedNativeProgram> for NativeBackend {
    type CompilationGrant = CompilationGrant;
    type ActivationGrant = ActivationGrant;
    type ConfirmationGrant = NativeConfirmationGrant;
    type RenderInput<'a> = AudioBlockMut<'a>;
    type RenderReceipt = std::result::Result<(), NativeRenderError>;
    type RuntimeStatus = NativeStatus;
    fn reserve_compilation(
        &mut self,
        input: RuntimeCompilationInput<'_>,
    ) -> std::result::Result<RuntimeReservation<CompilationGrant>, BackendError> {
        let valid = self
            .status
            .binding
            .as_ref()
            .is_some_and(|(owner, session)| {
                input.is_owned_by(owner) && input.session() == *session
            });
        if !valid {
            return Err(BackendError::State(
                "queued compilation belongs to another native owner/session",
            ));
        }
        self.refresh_requests(input.snapshot())?;
        let diagnostics = RuntimeDiagnosticBuffer::reserve(&self.storage, self.text)?;
        let compiler = (|| {
            let mut compiler = NativeCompilerGrant::reserve_runtime(
                &self.storage,
                input,
                &self.selected,
                self.host,
                self.limits,
                self.policy,
                self.ownership,
            )
            .map_err(Self::quote_error)?;
            compiler.reserve_wrapper(bytes::<CompilationGrant>()?)?;
            Ok(compiler)
        })();
        match compiler {
            Ok(compiler) => Ok(RuntimeReservation::Reserved(CompilationGrant {
                diagnostics,
                compiler,
            })),
            Err(error) => Self::quote_refusal(error, diagnostics),
        }
    }

    fn compile_runtime(
        &mut self,
        ticket: &CompilationTicket,
        grant: CompilationGrant,
    ) -> std::result::Result<ManagedNativeProgram, RuntimeDiagnostics> {
        if self.failure_control == NativeFailureControl::ProjectLedgerSwapOnCompile
            || (self.failure_control == NativeFailureControl::ProjectLedgerSwapOnRecompile
                && self.status.confirmed.is_some())
        {
            self.storage = RuntimeStorage::new(self.storage.limits());
        }
        grant.compiler.compile_checked(ticket, grant.diagnostics)
    }
    fn reserve_activation(
        &mut self,
        input: RuntimePreparedInput<'_, ManagedNativeProgram>,
        current: &ApplicationRead,
    ) -> std::result::Result<RuntimeReservation<ActivationGrant>, BackendError> {
        if !self.bound(current)
            || !ManagedNativeProgram::matches_prepared(&input, current.runtime())
        {
            return Err(BackendError::State(
                "prepared native seal does not match owner/session/sequence/revision",
            ));
        }
        if self.pending.is_some() || self.activation_diagnostics.is_some() {
            return Err(BackendError::State(
                "native activation still owns an installation or diagnostic grant",
            ));
        }
        if self.session.is_some() && !self.status.qualified {
            return Err(BackendError::State(
                "running native replacement requires the qualified current owner",
            ));
        }
        let diagnostics = NativeConfirmationGrant::reserve(&self.storage, self.text)?;
        let native = (|| {
            let native = if let Some(family) = self.session.as_ref() {
                let maximum = u32::try_from(self.limits.notes.events.get()).map_err(|_| {
                    BackendError::State("native timeline ceiling exceeds Core event count")
                })?;
                let maximum = EventCount::limit(maximum)
                    .map_err(|_| BackendError::State("native timeline ceiling must be positive"))?;
                NativeRunningGrant::reserve(family, input.program(), perty_engine::host::session::transfer::replacement::RunningReplacementRequest {
                profile: self.host, transfer: self.transfers, song_end: None,
                maximum_timeline_events: maximum,
                mode: perty_engine::host::session::transfer::replacement::RunningEditMode::Reset,
            }).map(NativeActivationKind::Running)
            } else {
                NativeActivationGrant::reserve(input.program(), self.host, self.transfers)
                    .map(NativeActivationKind::Initial)
            };
            let mut native = native.map_err(|error| match error {
                NativePreparationError::Storage(error) => BackendError::Storage(error),
                _ => BackendError::State(
                    "native session preparation quote refused before activation",
                ),
            })?;
            let wrapper = add(bytes::<ActivationGrant>()?, bytes::<NativeFamilyOwners>()?)?;
            match &mut native {
                NativeActivationKind::Initial(grant) => grant.reservation.reserve_more(wrapper)?,
                NativeActivationKind::Running(grant) => grant.reservation.reserve_more(wrapper)?,
            }
            Ok(native)
        })();
        match native {
            Ok(native) => Ok(RuntimeReservation::Reserved(ActivationGrant {
                diagnostics,
                native,
            })),
            Err(error) => Self::quote_refusal(error, diagnostics.diagnostics),
        }
    }

    fn prepare_runtime(
        &mut self,
        request: ActivationRequest<ManagedNativeProgram>,
        grant: ActivationGrant,
        current: &ApplicationRead,
    ) -> std::result::Result<(), RuntimePreparationRefusal<ManagedNativeProgram>> {
        if self.failure_control == NativeFailureControl::ProjectAdmissionRefused {
            return Err(RuntimePreparationRefusal {
                request,
                diagnostics: grant.diagnostics.finish(
                    RuntimeDiagnosticCode::AdmissionRefused,
                    &"Native initial admission deliberately refused",
                ),
            });
        }
        if !self.bound(current)
            || !request
                .program()
                .matches_runtime(request.token(), current.runtime())
            || self.pending.is_some()
        {
            let diagnostics = grant.diagnostics.finish(
                RuntimeDiagnosticCode::AdmissionRefused,
                &"Native activation no longer matches its owner/session/sequence/revision",
            );
            return Err(RuntimePreparationRefusal {
                request,
                diagnostics,
            });
        }
        let native = match grant.native {
            NativeActivationKind::Running(native) => {
                let Some(family) = self.session.as_mut() else {
                    return Err(RuntimePreparationRefusal {
                        request,
                        diagnostics: grant.diagnostics.finish(
                            RuntimeDiagnosticCode::AdmissionRefused,
                            &"Running activation lost its native family",
                        ),
                    });
                };
                return match family.prepare_running(request.program(), &native) {
                    Ok(packet) => {
                        let (program, token) = request.into_parts();
                        family.retain_running(packet, program, native.reservation);
                        self.status.waiting_prefix = family.waiting_prefix();
                        self.pending = Some(token);
                        self.activation_diagnostics = Some(grant.diagnostics);
                        Ok(())
                    }
                    Err(error) => Err(RuntimePreparationRefusal {
                        request,
                        diagnostics: grant
                            .diagnostics
                            .finish(RuntimeDiagnosticCode::AdmissionRefused, &error),
                    }),
                };
            }
            NativeActivationKind::Initial(native) => native,
        };
        if self.session.is_some() {
            return Err(RuntimePreparationRefusal {
                request,
                diagnostics: grant.diagnostics.finish(
                    RuntimeDiagnosticCode::AdmissionRefused,
                    &"Initial activation still has a native family",
                ),
            });
        }
        match NativeSession::prepare_pair(request.program(), &native) {
            Ok((control, audio)) => {
                let (program, token) = request.into_parts();
                self.session = Some(NativeFamilyOwners::initial(
                    NativeSession {
                        control,
                        audio,
                        program,
                        uncollected: None,
                        start_receipt: None,
                        reservation: native.reservation,
                    },
                    self.failure_control,
                ));
                self.activation_diagnostics = Some(grant.diagnostics);
                self.pending = Some(token);
                Ok(())
            }
            Err(error) => Err(RuntimePreparationRefusal {
                request,
                diagnostics: grant
                    .diagnostics
                    .finish(RuntimeDiagnosticCode::AdmissionRefused, &error),
            }),
        }
    }
    fn render_runtime(&mut self, mut output: AudioBlockMut<'_>) -> Self::RenderReceipt {
        self.status.rendered_since_bind = true;
        if self.status.fault.is_some() {
            output.silence();
            return Err(self
                .status
                .render_fault
                .map_or(NativeRenderError::Faulted, NativeRenderError::Render));
        }
        if !self.status.ending
            && !self.status.ended
            && let Some(session) = self.session.as_mut()
        {
            let result = session.render(output);
            self.status.waiting_prefix = session.waiting_prefix();
            if session.physical_transition() {
                self.status.qualified = false;
            }
            if result.is_err() {
                self.status.qualified = false;
                if self.status.fault.is_none() {
                    self.status.fault =
                        Some("native renderer faulted; terminal teardown is required");
                    self.status.render_fault = result.as_ref().err().and_then(|error| {
                        if let NativeRenderError::Render(error) = error {
                            Some(*error)
                        } else {
                            None
                        }
                    });
                    self.status.fault_reported = false;
                }
            }
            return result;
        }
        output.silence();
        Err(NativeRenderError::Inactive)
    }
    fn collect_runtime(&mut self) -> RuntimeCollection<NativeConfirmationGrant> {
        let refuse_collection = self.failure_control
            == NativeFailureControl::CollectionAfterQualification
            && (self.status.confirmed.is_some() || self.status.fault.is_some());
        let mut collection_ready = true;
        if let Some(family) = self.session.as_mut()
            && (refuse_collection || family.collect_started().is_err())
        {
            self.status
                .fail("native command/replacement collection refused; owners retained");
            collection_ready = false;
        }
        if self.detach_terminal_pcm().is_err() {
            self.status
                .fail("native terminal source has no matching registered custody slot");
            collection_ready = false;
        }
        self.status.waiting_prefix = self
            .session
            .as_ref()
            .and_then(NativeFamilyOwners::waiting_prefix);
        let collected = if collection_ready && self.pending.is_some() {
            self.session
                .as_mut()
                .and_then(NativeFamilyOwners::take_collected)
        } else {
            None
        };
        // A dead outgoing family must be observed before an unrelated
        // pre-adoption refusal can leave its old audible label visible again.
        if collected.as_ref().is_some_and(|collected| matches!(collected,
            NativeCollected::Replacement(receipt) if matches!(receipt.outcome,
                perty_engine::host::session::transfer::replacement::PlanReplacementOutcome::Refused(_)
                    | perty_engine::host::session::transfer::replacement::PlanReplacementOutcome::Cancelled)))
            && self.status.fault.is_some() && !self.status.fault_reported
        {
            if let (Some(family), Some(collected)) = (self.session.as_mut(), collected) { family.restore_collected(collected); }
            return match (self.status.confirmed.take(), self.active_diagnostics.take()) {
                (Some(notice), Some(diagnostics)) => {
                    self.status.fault_reported = true;
                    RuntimeCollection::Unavailable(notice.into_notice(), self.fault_diagnostics(diagnostics))
                },
                (notice, diagnostics) => {
                    self.status.confirmed = notice;
                    self.active_diagnostics = diagnostics;
                    RuntimeCollection::Pending
                },
            };
        }
        if let Some(collected) = collected {
            let (token, diagnostics) =
                match (self.pending.take(), self.activation_diagnostics.take()) {
                    (Some(token), Some(diagnostics)) => (token, diagnostics),
                    (token, diagnostics) => {
                        self.pending = token;
                        self.activation_diagnostics = diagnostics;
                        if let Some(family) = self.session.as_mut() {
                            family.restore_collected(collected);
                        }
                        self.status
                            .fail("native activation lost its reserved diagnostic owner");
                        return RuntimeCollection::Pending;
                    }
                };
            use perty_engine::host::session::transfer::replacement::PlanReplacementOutcome;
            match collected {
                NativeCollected::Initial(outcome) => {
                    if !matches!(outcome, SessionOutcome::Applied { .. }) {
                        self.session = None;
                        self.status.qualified = false;
                        if self.status.fault.is_some() {
                            self.status.fault_reported = true;
                            return RuntimeCollection::RefusedBeforeAdoption(
                                token,
                                self.fault_diagnostics(diagnostics.diagnostics),
                            );
                        }
                        return RuntimeCollection::RefusedBeforeAdoption(
                            token,
                            diagnostics.finish(
                                RuntimeDiagnosticCode::PublicationFailed,
                                &"Native Play was cancelled before adoption",
                            ),
                        );
                    }
                    let result = self
                        .session
                        .as_mut()
                        .ok_or(RuntimeStorageError::Inconsistent)
                        .and_then(NativeFamilyOwners::promote_initial);
                    if let Err(error) = result {
                        self.status.fail(
                            "physically applied native program could not promote its storage role",
                        );
                        self.status.fault_reported = true;
                        return RuntimeCollection::RefusedAfterAdoption(
                            token,
                            diagnostics.finish(RuntimeDiagnosticCode::ResourceLimit, &error),
                        );
                    }
                }
                NativeCollected::Replacement(receipt) => {
                    self.status.last_replacement = Some(receipt);
                    match receipt.outcome {
                        PlanReplacementOutcome::Refused(_) | PlanReplacementOutcome::Cancelled => {
                            return RuntimeCollection::RefusedBeforeAdoption(
                                token,
                                diagnostics.finish(
                                    RuntimeDiagnosticCode::PublicationFailed,
                                    &format_args!(
                                        "Native replacement refused: {:?}",
                                        receipt.outcome
                                    ),
                                ),
                            );
                        }
                        PlanReplacementOutcome::Interrupted(_) => {
                            self.status.qualified = false;
                            self.status.confirmed = None;
                            self.active_diagnostics = None;
                            if !self.status.ending {
                                self.status
                                    .fail("physically adopted native replacement was interrupted");
                            }
                            self.status.fault_reported = self.status.fault.is_some();
                            return RuntimeCollection::RefusedAfterAdoption(
                                token,
                                if self.status.fault.is_some() {
                                    self.fault_diagnostics(diagnostics.diagnostics)
                                } else {
                                    diagnostics.finish(
                                        RuntimeDiagnosticCode::AdmissionRefused,
                                        &"Native replacement interrupted by requested end",
                                    )
                                },
                            );
                        }
                        PlanReplacementOutcome::Installed(_) => {}
                    }
                }
                NativeCollected::RoleFailure(error, receipt) => {
                    self.status.last_replacement = Some(receipt);
                    self.status.fail(
                        "physically adopted native replacement could not settle its storage roles",
                    );
                    self.status.fault_reported = true;
                    self.status.confirmed = None;
                    self.active_diagnostics = None;
                    return RuntimeCollection::RefusedAfterAdoption(
                        token,
                        diagnostics.finish(RuntimeDiagnosticCode::ResourceLimit, &error),
                    );
                }
            }
            if self.status.fault.is_some() {
                self.status.fault_reported = true;
                self.status.confirmed = None;
                self.active_diagnostics = None;
                return RuntimeCollection::RefusedAfterAdoption(
                    token,
                    self.fault_diagnostics(diagnostics.diagnostics),
                );
            }
            if self.status.ending {
                self.status.confirmed = None;
                self.active_diagnostics = None;
                return RuntimeCollection::RefusedAfterAdoption(
                    token,
                    diagnostics.finish(
                        RuntimeDiagnosticCode::AdmissionRefused,
                        &"Applied native activation retired before qualification",
                    ),
                );
            }
            return RuntimeCollection::Applied(token, diagnostics);
        }
        if self.status.fault.is_some() && !self.status.fault_reported {
            match (self.status.confirmed.take(), self.active_diagnostics.take()) {
                (Some(notice), Some(diagnostics)) => {
                    self.status.fault_reported = true;
                    return RuntimeCollection::Unavailable(
                        notice.into_notice(),
                        self.fault_diagnostics(diagnostics),
                    );
                }
                (notice, diagnostics) => {
                    self.status.confirmed = notice;
                    self.active_diagnostics = diagnostics;
                    return RuntimeCollection::Pending;
                }
            }
        }
        if self.status.ending
            && self.status.close_confirmed
            && collection_ready
            && !self.status.confirmation_failed
            && self.pending.is_none()
            && self.activation_diagnostics.is_none()
        {
            if let Some(family) = self.session.as_mut()
                && family.release_runtime().is_err()
            {
                self.status
                    .fail("native runtime release still retains actual owners");
                return RuntimeCollection::Pending;
            }
            self.active_diagnostics = None;
            self.status.confirmed = None;
            self.status.qualified = false;
        }
        RuntimeCollection::Pending
    }
    fn runtime_confirmed(
        &mut self,
        notice: ConfirmedActivation,
        grant: NativeConfirmationGrant,
    ) -> RuntimeConfirmation {
        let NativeConfirmationGrant {
            diagnostics,
            observation,
        } = grant;
        let matched = self
            .status
            .binding
            .as_ref()
            .is_some_and(|(owner, session)| {
                owner == notice.owner_identity() && *session == notice.session()
            })
            && self
                .session
                .as_ref()
                .is_some_and(|family| family.qualifies(&notice));
        let qualified = matched
            && !self.status.ending
            && !self.status.ended
            && self.status.fault.is_none()
            && self.failure_control != NativeFailureControl::Qualification;
        self.status.qualified = qualified;
        if qualified {
            match observation.bind(notice, &self.storage) {
                Ok(active) => {
                    let certified = match self.session.as_ref() {
                        Some(family) => family.retain_confirmation(active),
                        None => Err(active),
                    };
                    match certified {
                        Ok(confirmed) => {
                            self.status.confirmed = Some(confirmed);
                            self.active_diagnostics = Some(diagnostics);
                            RuntimeConfirmation::Qualified
                        }
                        Err(active) => {
                            self.status
                                .fail("native pair changed during cold confirmation");
                            self.status.confirmed = None;
                            self.active_diagnostics = None;
                            self.status.fault_reported = true;
                            RuntimeConfirmation::Unqualified(
                                active.into_notice(),
                                self.fault_diagnostics(diagnostics),
                            )
                        }
                    }
                }
                Err((notice, error)) => {
                    self.status
                        .fail("native confirmation read grant belongs to another ledger");
                    self.status.confirmed = None;
                    self.active_diagnostics = None;
                    self.status.fault_reported = true;
                    RuntimeConfirmation::Unqualified(
                        notice,
                        diagnostics.finish(RuntimeDiagnosticCode::ResourceLimit, &error),
                    )
                }
            }
        } else {
            if !matched {
                self.status
                    .fail("collected native plan does not match coordinator confirmation");
            }
            if self.failure_control == NativeFailureControl::Qualification {
                self.status
                    .fail("native qualification refused by the negative-control probe");
            }
            self.status.confirmed = None;
            self.active_diagnostics = None;
            self.status.fault_reported = self.status.fault.is_some();
            RuntimeConfirmation::Unqualified(notice, self.fault_diagnostics(diagnostics))
        }
    }
    fn runtime_confirmation_failed(
        &mut self,
        _: &CoordinatorError,
        diagnostics: Option<NativeConfirmationGrant>,
    ) {
        let has_grant = diagnostics.is_some();
        let had_fault = self.status.fault.is_some();
        if let Some(diagnostics) = diagnostics {
            self.activation_diagnostics = Some(diagnostics);
        }
        self.status.qualified = false;
        self.status
            .fail("coordinator refused the collected native activation token");
        self.status.confirmation_failed = true;
        // None follows an already emitted refusal/unavailability. Do not erase
        // that report's completion after its notice and buffer were consumed.
        // The caller receives the coordinator error; unresolved native ownership
        // is retained separately by confirmation_failed, never by a lost report.
        if !has_grant && !had_fault {
            self.status.fault_reported = true;
        }
    }
    fn request_runtime_end(&mut self) -> std::result::Result<(), BackendError> {
        self.status.ending = true;
        self.status.qualified = false;
        if self.status.close_refused {
            return Err(BackendError::State(
                "native serial close previously refused; owners retained",
            ));
        }
        if let Some(family) = self.session.as_mut()
            && (self.failure_control == NativeFailureControl::Close || family.close().is_err())
        {
            self.status.close_refused = true;
            self.status
                .fail("native serial session close refused; owners retained");
            return Err(BackendError::State(
                "native serial session close refused; owners retained",
            ));
        }
        self.status.close_confirmed = true;
        self.status.waiting_prefix = self
            .session
            .as_ref()
            .and_then(NativeFamilyOwners::waiting_prefix);
        Ok(())
    }
    fn runtime_status(&self) -> &NativeStatus {
        &self.status
    }
}
#[derive(Debug, thiserror::Error)]
pub(crate) enum NativeRenderError {
    #[error("native running transition refused; its packet and Core error are retained")]
    Transition,
    #[error("native runtime is faulted; its retained owners require terminal teardown")]
    Faulted,
    #[error("native runtime has no active render session")]
    Inactive,
    #[error(transparent)]
    Render(#[from] ScheduledRenderError),
}

#[cfg(test)]
#[path = "owned_patch_runtime_tests.rs"]
pub(crate) mod tests;
