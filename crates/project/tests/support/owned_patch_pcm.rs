//! Real owning native-session consumer. Runtime/coordinator and original PCM
//! evidence integration build on this owner; this is not yet that qualification.
use super::*;
use perty_engine::{
    host::{
        HostError,
        session::{
            SessionCommand, SessionError, SessionOutcome, SessionReceipt,
            transfer::{
                CompletedSessionCommand, SessionAudio, SessionControl,
                SessionPreparationStorageError, SessionPreparationStorageQuote,
                SessionTransferError, SessionTransferLimits,
            },
        },
    },
    plan::PlanId,
    render::AudioBlockMut,
    schedule::{ScheduleStorageError, ScheduledRenderError},
    time::SampleTime,
};
use perty_project::authoring::recording::{
    RuntimeBytes, RuntimeMemoryReservation, RuntimeStorageError,
};
use std::alloc::Layout;

#[derive(Debug, thiserror::Error)]
enum NativePreparationError {
    #[error("{0}")]
    State(&'static str),
    #[error(transparent)]
    Replacement(#[from] perty_engine::host::session::transfer::replacement::PlanReplacementError),
    #[error("native input is a failed compilation")]
    Compilation,
    #[error("native grant belongs to another compiled program")]
    ForeignGrant,
    #[error(transparent)]
    Quote(#[from] SessionPreparationStorageError),
    #[error(transparent)]
    Storage(#[from] RuntimeStorageError),
    #[error(transparent)]
    Stream(#[from] ScheduleStorageError),
    #[error(transparent)]
    Host(#[from] HostError),
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error(transparent)]
    Enqueue(#[from] SessionTransferError),
}
#[derive(Clone, Copy)]
struct NativeSessionQuote {
    construction: RuntimeBytes,
    retained: RuntimeBytes,
}
impl NativeSessionQuote {
    fn for_program(
        program: &ManagedNativeProgram,
        profile: HostProfile,
        limits: SessionTransferLimits,
    ) -> std::result::Result<Self, NativePreparationError> {
        let native = program
            .outcome()
            .as_ref()
            .map_err(|_| NativePreparationError::Compilation)?;
        let quote = SessionPreparationStorageQuote::for_exact(
            native.plan(),
            native.notes().stream(),
            &profile,
            limits,
        )?;
        let headers = add(bytes::<NativeSession>()?, bytes::<NativeActivationGrant>()?)?;
        // Control and renderer retain distinct charged views. Stamping also
        // retains a temporary plan Arc; sharing never supplies byte credit.
        let mut construction = add(
            headers,
            RuntimeBytes::new(quote.construction_backing_bound().get()),
        )?;
        for _ in 0..3 {
            construction = add(construction, program.plan_view_backing_bound())?;
        }
        let mut retained = add(
            headers,
            RuntimeBytes::new(quote.retained_backing_bound().get()),
        )?;
        for _ in 0..2 {
            retained = add(retained, program.plan_view_backing_bound())?;
        }
        Ok(Self {
            construction,
            retained,
        })
    }
}
fn bytes<T>() -> std::result::Result<RuntimeBytes, RuntimeStorageError> {
    u64::try_from(Layout::new::<T>().size())
        .map(RuntimeBytes::new)
        .map_err(|_| RuntimeStorageError::Overflow)
}
fn add(a: RuntimeBytes, b: RuntimeBytes) -> std::result::Result<RuntimeBytes, RuntimeStorageError> {
    a.as_u64()
        .checked_add(b.as_u64())
        .map(RuntimeBytes::new)
        .ok_or(RuntimeStorageError::Overflow)
}
struct NativeActivationGrant {
    plan: PlanId,
    profile: HostProfile,
    limits: SessionTransferLimits,
    reservation: RuntimeMemoryReservation,
}
impl NativeActivationGrant {
    fn reserve(
        program: &ManagedNativeProgram,
        profile: HostProfile,
        limits: SessionTransferLimits,
    ) -> std::result::Result<Self, NativePreparationError> {
        program.check_activation_slot()?;
        let native = program
            .outcome()
            .as_ref()
            .map_err(|_| NativePreparationError::Compilation)?;
        let quote = NativeSessionQuote::for_program(program, profile, limits)?;
        let reservation = program.reserve_native(quote.construction)?;
        Ok(Self {
            plan: native.plan().id(),
            profile,
            limits,
            reservation,
        })
    }
}
// Every native/payload owner is cold-destroyed before the supplemental lease.
// The compiler owner's own grant independently follows its actual payload.
struct NativeSession {
    control: SessionControl,
    audio: SessionAudio,
    uncollected: Option<CompletedSessionCommand>,
    start_receipt: Option<SessionReceipt>,
    program: ManagedNativeProgram,
    reservation: RuntimeMemoryReservation,
}
impl NativeSession {
    fn prepare_pair(
        program: &ManagedNativeProgram,
        grant: &NativeActivationGrant,
    ) -> std::result::Result<(SessionControl, SessionAudio), NativePreparationError> {
        let native = program
            .outcome()
            .as_ref()
            .map_err(|_| NativePreparationError::Compilation)?;
        if native.plan().id() != grant.plan {
            return Err(NativePreparationError::ForeignGrant);
        }
        let stream = native.notes().stream().try_copy()?;
        let (mut control, mut audio) = SessionControl::prepare_exact(
            std::sync::Arc::clone(native.shared_plan()),
            stream,
            grant.profile,
            grant.limits,
        )?;
        let play = control.prepare_play(SampleTime::ZERO)?;
        if let Err((packet, error)) = audio.enqueue(play) {
            // This entire unpublished pair is cold-destroyed here. No capture,
            // caller-held control or physical installation can retain its credit.
            drop(packet);
            return Err(error.into());
        }
        Ok((control, audio))
    }
    fn render(
        &mut self,
        output: AudioBlockMut<'_>,
    ) -> std::result::Result<(), ScheduledRenderError> {
        self.audio.render(output)
    }
    fn collect_started(&mut self) -> std::result::Result<bool, NativePreparationError> {
        loop {
            let packet = self
                .uncollected
                .take()
                .or_else(|| self.audio.take_completed());
            let Some(packet) = packet else {
                break;
            };
            match self.control.collect(packet) {
                Ok(receipt) => {
                    if receipt.boundary.command == SessionCommand::Play {
                        self.start_receipt = Some(receipt);
                    }
                }
                Err((packet, error)) => {
                    self.uncollected = Some(packet);
                    return Err(error.into());
                }
            }
        }
        Ok(self
            .start_receipt
            .as_ref()
            .is_some_and(|receipt| matches!(receipt.outcome, SessionOutcome::Applied { .. })))
    }
}

#[cfg(test)]
#[path = "owned_patch_pcm_tests.rs"]
mod tests;

#[path = "owned_patch_runtime.rs"]
pub(crate) mod runtime;
