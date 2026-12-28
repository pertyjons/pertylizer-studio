//! Exact reset's fresh native owner and bounded crossfade backing.
use super::*;
use crate::{
    host::session::{SessionRuntime, transfer::SessionPreparationStorageQuote},
    schedule::{exact::AdmittedExactCompiledStream, storage as arrays},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RunningExactResetStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl RunningExactResetStorageQuote {
    pub(super) fn for_input(
        plan: &CompiledPlan,
        stream: &AdmittedExactCompiledStream,
        request: RunningReplacementRequest,
    ) -> Result<Self, PlanReplacementError> {
        let (_, control) =
            SessionControl::metadata_layout(request.transfer).map_err(HostError::from)?;
        let (_, runtime) =
            SessionRuntime::metadata_layout(request.transfer.session).map_err(HostError::from)?;
        for (required, available) in [
            (control, request.transfer.control_bytes),
            (runtime, request.transfer.session.command_bytes),
        ] {
            if required > available {
                return Err(HostError::from(SessionError::ByteBudget {
                    required,
                    available,
                })
                .into());
            }
        }
        let (_, scratch, _) = scratch_layout(request, control)?;
        let session = SessionPreparationStorageQuote::for_exact(
            plan,
            stream,
            &request.profile,
            request.transfer,
        )?;
        let custody = crate::recording::pcm::custody_backing_bound()
            .map_err(|_| PlanReplacementError::RunningLayout)?;
        let header = arrays::bytes::<PreparedPlanReplacement>(1)
            .map_err(|_| PlanReplacementError::RunningLayout)?;
        let extra = arrays::add(
            header,
            arrays::add(scratch, custody).map_err(|_| PlanReplacementError::RunningLayout)?,
        )
        .map_err(|_| PlanReplacementError::RunningLayout)?;
        Ok(Self {
            construction: arrays::add(session.construction_backing_bound(), extra)
                .map_err(|_| PlanReplacementError::RunningLayout)?,
            retained: arrays::add(session.retained_backing_bound(), extra)
                .map_err(|_| PlanReplacementError::RunningLayout)?,
        })
    }
    /// Includes one checked exact-stream copy, fresh session/activation backing,
    /// reset scratch/wrappers and a conservative full inherited custody view.
    /// The host separately charges every plan/PCM view and its own owner headers.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
