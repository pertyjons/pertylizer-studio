//! Retain the admitted address family through ordinary session ownership.
//! Exact references are resolved by the existing exact scheduler/activation
//! paths. They are never rebuilt as keyed releases or continuation evidence.
use super::*;
use crate::schedule::exact::AdmittedExactCompiledStream;

pub(super) enum SessionTimeline {
    Keyed(AdmittedCompiledStream),
    Exact(AdmittedExactCompiledStream),
}
impl SessionTimeline {
    pub(super) fn keyed(&self) -> Option<&AdmittedCompiledStream> {
        match self {
            Self::Keyed(stream) => Some(stream),
            Self::Exact(_) => None,
        }
    }
    pub(super) fn event_count(&self) -> usize {
        match self {
            Self::Keyed(stream) => stream.events().len(),
            Self::Exact(stream) => stream.events().len(),
        }
    }
    pub(super) fn prepare_scheduler(
        &self,
        control: &mut StreamControl,
    ) -> Result<CompiledEventScheduler, crate::schedule::SchedulePrepareError> {
        match self {
            Self::Keyed(stream) => CompiledEventScheduler::prepare(control, stream),
            Self::Exact(stream) => CompiledEventScheduler::prepare_exact(control, stream),
        }
    }
    pub(super) fn plan_activation(
        &self,
        control: &mut StreamControl,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, crate::stream::ActivationBuildError> {
        match self {
            Self::Keyed(stream) => control.plan_activation(stream, request),
            Self::Exact(stream) => control.plan_exact_activation(stream, request),
        }
    }
}
