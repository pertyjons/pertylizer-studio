//! Trusted cold backend seam. It grants no authority to reinterpret engine IDs.
use super::{context::RecordingContext, types::*};
use crate::{automation::SongTick, notes::NoteVelocity};
use perty_core::MidiNote;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureState {
    ArmedOrActive,
    Complete,
    Partial,
    Interrupted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendObservation<Q> {
    pub state: CaptureState,
    pub quality: Option<Q>,
    pub sources_quiescent: bool,
    pub saturated: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedRecordedNote {
    pub occurrence: RecordedOccurrence,
    pub start: SongTick,
    pub end: SongTick,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
    pub onset_error: NativeFrameError,
    pub release_error: NativeFrameError,
}
/// Unsnapped song ticks from the immutable arm map. The Application applies
/// the selected quantization once; a backend must not pre-snap either endpoint.
#[derive(Debug)]
#[must_use]
pub struct OwnedNoteProjection {
    pub notes: Vec<ProjectedRecordedNote>,
}

/// Implementations own the actual capture publisher and raw payload. This is a
/// trusted in-process adapter contract, not an externally implementable protocol
/// promise. Source mutation requires exclusive owner calls through
/// arm/consume/reserve/discard or managed runtime paths. Only `reserve` consumes
/// the finite source fence and makes the FINAL cut through publication.
/// Mutation must not happen behind `&self` or through frontend input/status
/// handles. Managed rendering/end/replacement may interrupt registered captures
/// only through the existing actual native transitions (with their witnesses)
/// and must retain their raw owners until explicit disposal. Input must not arm/discard/replace an unregistered take.
/// All storage, including
/// temporary projection views plus their owned conversion, must fit charged
/// reservations. Partial recovery is refused until the backend certifies it.
pub trait CaptureBackend {
    /// Lifecycle defaults retain the existing external-host contract. Managed
    /// hosts override these checks, including outstanding compilation grants.
    /// Immutable host role. Managed implementations must return true: manual
    /// compilation is then closed and tokens must be collected before end/close.
    /// External legacy hosts retain their trusted-observer recovery path.
    fn managed_runtime(&self) -> bool {
        false
    }
    fn preflight_runtime_bind(
        &self,
        _current: &crate::authoring::application::ApplicationRead,
    ) -> Result<(), BackendError> {
        Ok(())
    }
    /// Total transition after successful preflight and owner/session admission.
    /// Preserve current.runtime().is_ended() when reconstructing a closed owner;
    /// binding itself neither starts a session nor opens a native family.
    fn bind_runtime(&mut self, _current: &crate::authoring::application::ApplicationRead) {}
    fn runtime_admission_ready(&self) -> Result<(), BackendError> {
        Ok(())
    }
    fn runtime_end_ready(&self) -> Result<bool, BackendError> {
        Ok(true)
    }
    fn runtime_ending(&self) -> bool {
        false
    }
    /// Opt-in proof for a staged project successor: its current binding must
    /// never have rendered and must remain available for first activation.
    /// A coordinator observation alone cannot prove this backend-side fact.
    /// The backend must keep any independently driven callback fenced until
    /// committed owner handoff. Abort cleanup may progress a staged runtime only
    /// into a discarded output; it must never reach the device. Trusted hosts
    /// must explicitly commit, abort or retain staged guards and their custody.
    fn preflight_project_successor(
        &self,
        _current: &crate::authoring::application::ApplicationRead,
    ) -> Result<(), BackendError> {
        Err(BackendError::State(
            "backend has not qualified project-successor staging",
        ))
    }
    /// Actual ledger retained by this binding's native programs and grants.
    /// This opt-in is a trusted adapter obligation: do not return an unrelated
    /// empty ledger or change it from project preparation through binding and
    /// final resource release. The recording base charge must already include
    /// RuntimeStorage::fixed_bytes().
    fn project_runtime_storage(&self) -> Option<&super::runtime_storage::RuntimeStorage> {
        None
    }
    fn runtime_session_ended(&mut self, _current: &crate::authoring::application::ApplicationRead) {
    }
    fn runtime_release_ready(
        &self,
        _current: &crate::authoring::application::ApplicationRead,
    ) -> Result<bool, BackendError> {
        Ok(true)
    }
    type Context: RecordingContext;
    type Take: Copy + Eq + std::fmt::Debug;
    type Quality: Copy + Eq + std::fmt::Debug;
    type ArmInput;
    type PreparedArm;
    type Input;
    type InputReceipt;
    type Reservation<'a>
    where
        Self: 'a;
    /// Fixed backend storage already retained before any arm is admitted.
    fn base_bytes(&self) -> RecordingBytes;
    fn has_active_capture(&self) -> bool;
    fn retained_count(&self) -> CaptureRowCount;
    /// `current` is captured by the actual serial Application owner, not passed
    /// by a frontend. A mapped backend must check its retained actual program,
    /// runtime session and tempo source against this observation before arm.
    fn prepare_arm(
        &self,
        context: &Self::Context,
        current: &crate::authoring::application::ApplicationRead,
        input: Self::ArmInput,
    ) -> Result<Self::PreparedArm, BackendError>;
    /// Conservative raw/context/native-projection storage entitlement, before arm.
    fn arm_bytes(&self, arm: &Self::PreparedArm) -> RecordingBytes;
    /// Err must not accept a new capture. The owner already reserved its ledger row.
    fn arm(&mut self, arm: Self::PreparedArm) -> Result<Self::Take, BackendError>;
    fn consume(
        &mut self,
        take: Self::Take,
        input: Self::Input,
    ) -> Result<Self::InputReceipt, BackendError>;
    fn observe(&self, take: Self::Take) -> Result<BackendObservation<Self::Quality>, BackendError>;
    /// Return the context's owned projection from its immutable arm map. End
    /// borrowed native views before returning. All owned payload and conversion
    /// capacity must fit the context's declared projection entitlement.
    fn project(
        &mut self,
        take: Self::Take,
        limits: RecordingLimits,
    ) -> Result<<Self::Context as RecordingContext>::Projection, BackendError>;
    /// Consume the declared finite source fence, recheck actual binding/quality,
    /// active-state and equality to expected. Successful return is the FINAL cut;
    /// it may not allocate. Hold its exclusive source loan through canonical publish.
    /// On failure no successful cut occurred; cold refusal preparation is still legal.
    fn reserve(
        &mut self,
        take: Self::Take,
        expected: BackendObservation<Self::Quality>,
    ) -> Result<Self::Reservation<'_>, BackendError>;
    /// Must enforce actual source quiescence/current quality, preserving raw data on Err.
    fn discard(
        &mut self,
        take: Self::Take,
        expected: BackendObservation<Self::Quality>,
    ) -> Result<(), BackendError>;
}

/// A content/runtime admission decision is distinct from failure to construct
/// the mandatory backend or diagnostic storage. Refusal diagnostics must retain
/// their backend's normal diagnostic entitlement; a refusal grants no runtime
/// resources and must leave no physical installation behind.
#[derive(Debug)]
#[must_use]
pub enum RuntimeReservation<G> {
    Reserved(G),
    Refused(crate::authoring::compilation::RuntimeDiagnostics),
}

/// Trusted managed cold/hot host seam. Generic signatures do not certify a
/// renderer: each concrete host must qualify native adoption, storage and PCM.
/// Implementations must return true from CaptureBackend::managed_runtime.
/// Programs/grants must retain their shared runtime-ledger entitlement through
/// actual cold destruction, including coordinator and caller-held ownership.
/// Native storage qualification also requires delivered diagnostics to retain
/// their own same-ledger byte entitlement. Ordinary unbooked diagnostic values
/// and these generic signatures alone do not certify a concrete host.
pub trait CaptureRuntimeBackend<P>: CaptureBackend {
    type CompilationGrant;
    type ActivationGrant;
    /// Resources returned with adoption and retained through confirmation or
    /// its refusal. Native hosts use their pre-reserved fatal diagnostic buffer.
    type ConfirmationGrant;
    type RenderInput<'a>
    where
        Self: 'a;
    type RenderReceipt;
    type RuntimeStatus;
    /// Reserve actual queued-program bytes/slot before any compilation buffers.
    /// A runtime quote refusal returns Refused with charged diagnostics. Err is
    /// reserved for mandatory storage, broken binding or backend failures and
    /// leaves the queued work available for retry.
    fn reserve_compilation(
        &mut self,
        input: crate::authoring::compilation::RuntimeCompilationInput<'_>,
    ) -> Result<RuntimeReservation<Self::CompilationGrant>, BackendError>;
    /// The selected host's private compiler consumes the grant into its P.
    /// Every managed P must be a full plan even for a Controls impact request.
    fn compile_runtime(
        &mut self,
        ticket: &crate::authoring::compilation::CompilationTicket,
        grant: Self::CompilationGrant,
    ) -> Result<P, crate::authoring::compilation::RuntimeDiagnostics>;
    /// Reserve native preparation bytes and check all slots BEFORE taking token.
    /// Refused consumes prepared work into a visible failure without physical
    /// adoption; Err leaves that work available for retry.
    fn reserve_activation(
        &mut self,
        input: crate::authoring::compilation::RuntimePreparedInput<'_, P>,
        current: &crate::authoring::application::ApplicationRead,
    ) -> Result<RuntimeReservation<Self::ActivationGrant>, BackendError>;
    /// Verify the private program seal matches actual owner/session/sequence/
    /// revision, including same-revision recompilations; grant balance alone is
    /// not program authority. Err returns the original request, before physical adoption. Success keeps
    /// its token privately until an actual collected native outcome.
    fn prepare_runtime(
        &mut self,
        request: crate::authoring::compilation::ActivationRequest<P>,
        grant: Self::ActivationGrant,
        current: &crate::authoring::application::ApplicationRead,
    ) -> Result<(), RuntimePreparationRefusal<P>>;
    /// Real-time path: no allocation, owner destruction, collection, canonical
    /// reads, lifecycle transition or proof minting. Input only borrows output.
    fn render_runtime(&mut self, input: Self::RenderInput<'_>) -> Self::RenderReceipt;
    fn collect_runtime(&mut self) -> RuntimeCollection<Self::ConfirmationGrant>;
    /// Total binding to the actual retained native receipt/program. A mismatch
    /// retains the physical installation Unqualified and a readable diagnostic.
    fn runtime_confirmed(
        &mut self,
        notice: crate::authoring::compilation::ConfirmedActivation,
        grant: Self::ConfirmationGrant,
    ) -> RuntimeConfirmation;
    fn runtime_confirmation_failed(
        &mut self,
        error: &crate::authoring::compilation::CoordinatorError,
        grant: Option<Self::ConfirmationGrant>,
    );
    fn request_runtime_end(&mut self) -> Result<(), BackendError>;
    fn runtime_status(&self) -> &Self::RuntimeStatus;
}
#[must_use]
pub struct RuntimePreparationRefusal<P> {
    pub request: crate::authoring::compilation::ActivationRequest<P>,
    pub diagnostics: crate::authoring::compilation::RuntimeDiagnostics,
}
#[must_use]
pub enum RuntimeCollection<G = ()> {
    Pending,
    /// A later fault of the exact work previously confirmed by this owner.
    /// Move its original opaque notice and independently charged diagnostics.
    Unavailable(
        crate::authoring::compilation::ConfirmedActivation,
        crate::authoring::compilation::RuntimeDiagnostics,
    ),
    Applied(crate::authoring::compilation::ActivationToken, G),
    RefusedBeforeAdoption(
        crate::authoring::compilation::ActivationToken,
        crate::authoring::compilation::RuntimeDiagnostics,
    ),
    RefusedAfterAdoption(
        crate::authoring::compilation::ActivationToken,
        crate::authoring::compilation::RuntimeDiagnostics,
    ),
}
/// A refused qualification returns the exact opaque notice so its audible claim
/// can be cleared before the serial collection call becomes observable.
#[must_use]
pub enum RuntimeConfirmation {
    Qualified,
    Unqualified(
        crate::authoring::compilation::ConfirmedActivation,
        crate::authoring::compilation::RuntimeDiagnostics,
    ),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeQualification {
    Qualified,
    Unqualified,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeCollectionStatus {
    Pending,
    Unavailable(crate::authoring::compilation::RuntimeUnavailabilityDisposition),
    Applied(RuntimeQualification),
    Refused,
}

/// A completed activation outcome is never erased by a later end-observation
/// failure. Inspect the two parts independently; backend status remains readable.
#[must_use]
pub struct RuntimeCollectionReply {
    pub activation: RuntimeCollectionStatus,
    pub end: RuntimeEndProgress,
}
#[derive(Debug)]
pub enum RuntimeEndProgress {
    NotRequested,
    Pending,
    Ended,
    Refused(RecordingError),
}

/// Only a retired source can report a terminal failure. A transient poll
/// error keeps the source active until its actual retirement is confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum LoopSourceProgress {
    State(CaptureState),
    Failed(&'static str),
}
impl LoopSourceProgress {
    pub const fn state(self) -> CaptureState {
        match self {
            Self::State(state) => state,
            Self::Failed(_) => CaptureState::Interrupted,
        }
    }
}

/// Trusted host adapter. Validate the actual playback binding before arm.
/// Poll transfers custody of the finite, fenced raw log to the cold side.
/// A terminal observation promises irreversible source quiescence. The raw
/// material must remain available until the adapter is explicitly disposed.
pub trait NativeLoopSource: Send + Sync {
    fn prepare(&mut self, arm: &super::LoopNoteArmContext) -> Result<(), BackendError>;
    /// Release the prepared producer only after registry admission.
    fn activate(&mut self) -> Result<(), BackendError>;
    fn reserved_bytes(&self) -> RecordingBytes;
    fn poll(&mut self) -> Result<LoopSourceProgress, BackendError>;
    fn project(
        &mut self,
        limits: RecordingLimits,
    ) -> Result<super::OwnedLoopNoteProjection, BackendError>;
}
