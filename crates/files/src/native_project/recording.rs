//! One cold recording owner per mounted document. The application never leaves
//! its file registration and the capture source never owns revision authority.
use super::*;
use perty_project::authoring::{
    operations::{HistoryControlError, HistoryDirection, HistoryTrimReport, HistoryUnitCount},
    recording::*,
};

type Application = ApplicationService<Infallible>;
type Owner = RecordingOwner<Infallible, LoopBackend>;

#[derive(Default)]
pub(super) struct LoopBackend {
    source: Option<Box<dyn NativeLoopSource>>,
    state: Option<LoopSourceProgress>,
}

// Each backend has exactly one arm. The outer capability supplies its unique
// identity. Nothing can publish to a terminal take, so quality is immutable.
impl CaptureBackend for LoopBackend {
    type Context = LoopNoteArmContext;
    type Take = ();
    type Quality = LoopSourceProgress;
    type ArmInput = Box<dyn NativeLoopSource>;
    type PreparedArm = Self::ArmInput;
    type Input = ();
    type InputReceipt = LoopSourceProgress;
    type Reservation<'a> = &'a mut Self;

    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(0)
    }
    fn has_active_capture(&self) -> bool {
        self.state == Some(LoopSourceProgress::State(CaptureState::ArmedOrActive))
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(usize::from(self.source.is_some()))
    }
    fn prepare_arm(
        &self,
        arm: &LoopNoteArmContext,
        _: &perty_project::authoring::application::ApplicationRead,
        mut input: Self::ArmInput,
    ) -> Result<Self::PreparedArm, BackendError> {
        if self.source.is_some() {
            return Err(BackendError::State("A loop take is already retained"));
        }
        input.prepare(arm)?;
        Ok(input)
    }
    fn arm_bytes(&self, source: &Self::PreparedArm) -> RecordingBytes {
        source.reserved_bytes()
    }
    fn arm(&mut self, mut source: Self::PreparedArm) -> Result<(), BackendError> {
        source.activate()?;
        self.source = Some(source);
        self.state = Some(LoopSourceProgress::State(CaptureState::ArmedOrActive));
        Ok(())
    }
    fn consume(&mut self, (): (), (): ()) -> Result<LoopSourceProgress, BackendError> {
        if self.has_active_capture() {
            self.state = Some(
                self.source
                    .as_mut()
                    .ok_or(BackendError::State("Missing source"))?
                    .poll()?,
            );
        }
        self.state.ok_or(BackendError::State("Missing take"))
    }
    fn observe(&self, (): ()) -> Result<BackendObservation<LoopSourceProgress>, BackendError> {
        let state = self.state.ok_or(BackendError::State("Missing take"))?;
        let sources_quiescent = !self.has_active_capture();
        Ok(BackendObservation {
            state: state.state(),
            quality: sources_quiescent.then_some(state),
            sources_quiescent,
            saturated: false,
        })
    }
    fn project(
        &mut self,
        (): (),
        limits: RecordingLimits,
    ) -> Result<OwnedLoopNoteProjection, BackendError> {
        if self.state != Some(LoopSourceProgress::State(CaptureState::Complete)) {
            return Err(BackendError::State("Incomplete loop take"));
        }
        self.source
            .as_mut()
            .ok_or(BackendError::State("Missing source"))?
            .project(limits)
    }
    fn reserve(
        &mut self,
        (): (),
        expected: BackendObservation<LoopSourceProgress>,
    ) -> Result<&mut Self, BackendError> {
        if self.has_active_capture() || self.observe(())? != expected {
            return Err(BackendError::State("Loop source is not fenced"));
        }
        Ok(self)
    }
    fn discard(
        &mut self,
        (): (),
        expected: BackendObservation<LoopSourceProgress>,
    ) -> Result<(), BackendError> {
        self.reserve((), expected)?;
        self.source = None;
        self.state = None;
        Ok(())
    }
}

pub(super) enum Mounted {
    Editing(Box<Application>),
    Recording(Box<Owner>),
}
impl From<Application> for Mounted {
    fn from(app: Application) -> Self {
        Self::Editing(Box::new(app))
    }
}
impl std::ops::Deref for Mounted {
    type Target = Application;
    fn deref(&self) -> &Application {
        match self {
            Self::Editing(app) => app,
            Self::Recording(owner) => owner.application(),
        }
    }
}
impl Mounted {
    pub(super) fn check_close(&self) -> Result<(), NativeServiceError> {
        if let Self::Recording(owner) = self {
            owner.can_close()?;
        }
        Ok(())
    }
    pub(super) fn reserve_edit(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<ApplicationReservation<'_, Infallible>, OperationAdmissionError> {
        match self {
            Self::Editing(app) => {
                let prepared = app.prepare(expected, edit)?;
                Ok(app.reserve(prepared))
            }
            Self::Recording(owner) => owner.reserve_edit(expected, edit),
        }
    }
    pub(super) fn reserve_history(
        &mut self,
        expected: ExpectedRevision,
        direction: HistoryDirection,
    ) -> Result<ApplicationReservation<'_, Infallible>, OperationAdmissionError> {
        match self {
            Self::Editing(app) => {
                let prepared = app.prepare_history(expected, direction)?;
                Ok(app.reserve(prepared))
            }
            Self::Recording(owner) => owner.reserve_history(expected, direction),
        }
    }
    pub(super) fn trim_history(
        &mut self,
        count: HistoryUnitCount,
    ) -> Result<HistoryTrimReport, HistoryControlError> {
        match self {
            Self::Editing(app) => app.trim_history(count),
            Self::Recording(owner) => owner.trim_history(count),
        }
    }
}

/// The operation result stays in the recording registry for exact replay.
#[must_use]
pub struct LoopPublication<'a> {
    pub binding: ResultBinding,
    pub result: &'a OperationResult,
    pub quality: QualityVersion,
    pub original_tempo_differs: bool,
    pub scheduling_failure: Option<&'a perty_project::authoring::compilation::CoordinatorError>,
    pub quality_observation_failure:
        Option<&'a perty_project::authoring::operations::OperationDiagnostic>,
}

impl NativeProjectFiles {
    pub fn arm_loop(
        &mut self,
        id: &NativeDocumentId,
        context: LoopNoteArmContext,
        source: Box<dyn NativeLoopSource>,
        limits: RecordingLimits,
    ) -> Result<AttemptCapability, NativeServiceError> {
        let index = self.index(id)?;
        // An unwinding adapter or refused cleanup may leave an empty owner.
        // Retire it before choosing the budget for a new take. A live row
        // prevents this transition, including when its last poll failed.
        if matches!(self.application_mut(id)?, Mounted::Recording(_)) {
            self.retire_loop_owner(index)?;
        }
        let slot = &mut self.documents[index];
        let mut document = slot.take().ok_or(NativeServiceError::ClosedDocument)?;
        let (mounted, result) = match document.application {
            Mounted::Editing(app) => {
                match RecordingOwner::new(*app, LoopBackend::default(), limits) {
                    Err(error) => (error.application.into(), Err(error.reason)),
                    Ok(owner) => (Mounted::Recording(Box::new(owner)), Ok(())),
                }
            }
            mounted @ Mounted::Recording(_) => (mounted, Err(RecordingError::Unresolved)),
        };
        document.application = mounted;
        *slot = Some(document);
        result?;
        // Run adapter code only while the application is safely mounted.
        match self.loop_owner(id)?.arm(context, source) {
            Ok(attempt) => Ok(attempt),
            Err(error) => Err(arm_failure(error, self.retire_loop_owner(index))),
        }
    }

    fn retire_loop_owner(&mut self, index: usize) -> Result<(), RecordingError> {
        let slot = &mut self.documents[index];
        let mut document = slot.take().ok_or(RecordingError::Expired)?;
        let (mounted, closed) = match document.application {
            Mounted::Recording(owner) => unmount(*owner),
            editing => (editing, Err(RecordingError::Expired)),
        };
        document.application = mounted;
        *slot = Some(document);
        closed
    }

    fn loop_owner(&mut self, id: &NativeDocumentId) -> Result<&mut Owner, NativeServiceError> {
        match self.application_mut(id)? {
            Mounted::Editing(_) => Err(RecordingError::Expired.into()),
            Mounted::Recording(owner) => Ok(owner),
        }
    }
    pub fn poll_loop(
        &mut self,
        id: &NativeDocumentId,
        capture: &CaptureCapability,
    ) -> Result<LoopSourceProgress, NativeServiceError> {
        Ok(self.loop_owner(id)?.input(capture, ())?)
    }
    pub fn project_loop(
        &mut self,
        id: &NativeDocumentId,
        capture: &CaptureCapability,
    ) -> Result<OwnedLoopNoteProjection, NativeServiceError> {
        Ok(self.loop_owner(id)?.project_for_preview(capture)?)
    }
    pub fn commit_loop(
        &mut self,
        id: &NativeDocumentId,
        attempt: &AttemptCapability,
        draft: LoopCommitDraft,
    ) -> Result<LoopPublication<'_>, NativeServiceError> {
        let owner = self.loop_owner(id)?;
        let row = current(owner)?.ok_or(RecordingError::Expired)?;
        if row.attempt != *attempt {
            return Err(RecordingError::Expired.into());
        }
        if row.state != CaptureState::Complete {
            return Err(RecordingError::Unresolved.into());
        }
        let reply = owner.commit(attempt, draft)?;
        Ok(LoopPublication {
            binding: reply.binding,
            result: reply.historical,
            quality: reply.quality.version,
            original_tempo_differs: reply.original_tempo_differs,
            scheduling_failure: reply.scheduling_failure,
            quality_observation_failure: reply.quality_observation_failure,
        })
    }
    /// Acknowledgement is independent from successor installation and disposal.
    pub fn acknowledge_loop_result(
        &mut self,
        id: &NativeDocumentId,
        binding: &ResultBinding,
    ) -> Result<(), NativeServiceError> {
        if self.loop_owner(id)?.acknowledge_result(binding)? != AcknowledgementStatus::Acknowledged
        {
            return Err(RecordingError::Acknowledgement.into());
        }
        Ok(())
    }

    pub fn acknowledge_loop_quality(
        &mut self,
        id: &NativeDocumentId,
        receipt: &RetainedLoop,
    ) -> Result<(), NativeServiceError> {
        let owner = self.loop_owner(id)?;
        verify_receipt(owner, receipt)?;
        if owner.acknowledge_quality(receipt.attempt.capture(), receipt.quality)?
            != AcknowledgementStatus::Acknowledged
        {
            return Err(RecordingError::Acknowledgement.into());
        }
        Ok(())
    }

    pub fn retry_loop(
        &mut self,
        id: &NativeDocumentId,
        previous: &ResultBinding,
        draft: LoopCommitDraft,
    ) -> Result<AttemptCapability, NativeServiceError> {
        let owner = self.loop_owner(id)?;
        Ok(owner.install_successor(previous, previous.attempt().successor()?, draft)?)
    }

    pub fn retained_loop(
        &mut self,
        id: &NativeDocumentId,
    ) -> Result<Option<RetainedLoop>, NativeServiceError> {
        let Mounted::Recording(owner) = self.application_mut(id)? else {
            return Ok(None);
        };
        Ok(current(owner)?)
    }

    /// Explicit discard or acknowledged commit. Failed checks leave custody intact.
    pub fn dispose_loop(
        &mut self,
        id: &NativeDocumentId,
        receipt: &RetainedLoop,
    ) -> Result<(), NativeServiceError> {
        let owner = self.loop_owner(id)?;
        let capture = receipt.attempt.capture();
        verify_receipt(owner, receipt)?;
        owner.dispose(&capture.disposal_identity())?;
        let index = self.index(id)?;
        Ok(self.retire_loop_owner(index)?)
    }
}

fn current(owner: &mut Owner) -> Result<Option<RetainedLoop>, RecordingError> {
    let Some(listing) = owner.enumerate()?.pop() else {
        return Ok(None);
    };
    if listing.quality_observation_failure.is_some() {
        return Err(RecordingError::ObservationUnavailable);
    }
    Ok(Some(RetainedLoop {
        attempt: listing.attempt,
        quality: listing.quality.version,
        state: listing.quality.observation.state,
        diagnostic: match listing.quality.observation.quality {
            Some(LoopSourceProgress::Failed(message)) => Some(message),
            _ => None,
        },
        result: listing.result_binding,
        admission_refused: listing.admission_refused,
    }))
}

fn verify_receipt(owner: &mut Owner, receipt: &RetainedLoop) -> Result<(), RecordingError> {
    if current(owner)?.as_ref() != Some(receipt) {
        return Err(RecordingError::Expired);
    }
    if receipt.state == CaptureState::ArmedOrActive {
        return Err(RecordingError::Unresolved);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct RetainedLoop {
    pub admission_refused: bool,
    pub diagnostic: Option<&'static str>,
    pub attempt: AttemptCapability,
    pub state: CaptureState,
    pub quality: QualityVersion,
    pub result: Option<ResultBinding>,
}
fn unmount(owner: Owner) -> (Mounted, Result<(), RecordingError>) {
    match owner.close() {
        RecordingClose::Closed { application, .. } => (application.into(), Ok(())),
        RecordingClose::Retained(owner) => {
            let reason = owner
                .can_close()
                .err()
                .unwrap_or(RecordingError::Unresolved);
            (Mounted::Recording(Box::new(owner)), Err(reason))
        }
    }
}

fn arm_failure(arm: RecordingError, closed: Result<(), RecordingError>) -> NativeServiceError {
    match closed {
        Ok(()) => arm.into(),
        Err(close) => NativeServiceError::LoopArmRollback {
            arm: Box::new(arm),
            close: Box::new(close),
        },
    }
}

#[cfg(test)]
mod tests;
