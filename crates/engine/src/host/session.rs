//! Bounded serial session ownership for compiled playback.

mod hot;
pub(crate) mod parameters;
mod parameters_hot;
mod timeline;
pub mod transfer;
mod types;
pub use types::*;

use super::ConnectionGeneration;
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{EventCount, PreparedBytes};
use crate::schedule::{AdmittedCompiledStream, CompiledEventScheduler};
use crate::stream::{ActivationRequest, StreamControl};
use crate::time::{QUANTUM_FRAMES, SampleTime};
use crate::transport::TransportActivation;
use timeline::SessionTimeline;

#[derive(Debug)]
struct CommandEntry {
    boundary: SessionBoundary,
    activation: Option<Box<TransportActivation>>,
    outcome: Option<SessionOutcome>,
    expected_position: Option<crate::time::PlanPosition>,
    delivery_error: Option<transfer::SessionDeliveryError>,
}

pub(super) struct SessionRuntime {
    scheduler: CompiledEventScheduler,
    arbiter: PublicationArbiter,
    slots: Box<[Option<Box<CommandEntry>>]>,
    head: usize,
    held: usize,
    completed: usize,
    serial: u64,
    last_offer: Option<SampleTime>,
    state: PlaybackState,
    adopted_slot: Option<usize>,
    closed: bool,
    session_share: EventCount,
    play_cost: EventCount,
    operations: EventCount,
    parameters: parameters::SessionParameters,
}

impl SessionRuntime {
    fn play_cost(plan: &crate::plan::CompiledPlan) -> Result<EventCount, SessionError> {
        u32::try_from(plan.parameter_addresses().len())
            .ok()
            .and_then(|count| count.checked_add(1))
            .map(EventCount::measured)
            .ok_or(SessionError::Layout)
    }
    fn metadata_layout(limits: SessionLimits) -> Result<(usize, PreparedBytes), SessionError> {
        let count = usize::try_from(limits.commands.as_u32()).map_err(|_| SessionError::Layout)?;
        let bytes = count
            .checked_mul(size_of::<Option<Box<CommandEntry>>>() + size_of::<CommandEntry>())
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .filter(|bytes| *bytes <= isize::MAX.unsigned_abs())
            .and_then(|bytes| u64::try_from(bytes).ok())
            .ok_or(SessionError::Layout)?;
        Ok((count, PreparedBytes::measured(bytes)))
    }
    fn close(&mut self, clock: SampleTime) -> Result<(), SessionError> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.parameters.cancel_all();
        if let Some(index) = self.adopted_slot.take()
            && let Some(entry) = self.slots.get_mut(index).and_then(Option::as_mut)
        {
            entry.activation = self.scheduler.close_exchange();
        }
        for offset in self.completed..self.held {
            let index = (self.head + offset) % self.slots.len();
            if let Some(entry) = self.slots.get_mut(index).and_then(Option::as_mut) {
                entry.outcome = Some(SessionOutcome::Cancelled);
            }
        }
        self.completed = self.held;
        if let Err(error) = self.stop_at(clock) {
            self.state = PlaybackState::Unavailable;
            return Err(error.into());
        }
        Ok(())
    }

    fn prepare(
        control: &mut StreamControl,
        stream: &SessionTimeline,
        profile: &HostProfile,
        limits: SessionLimits,
    ) -> Result<Self, SessionError> {
        let (count, required) = Self::metadata_layout(limits)?;
        if required > limits.command_bytes {
            return Err(SessionError::ByteBudget {
                required,
                available: limits.command_bytes,
            });
        }
        let slots: Vec<Option<Box<CommandEntry>>> = (0..count).map(|_| None).collect();
        let arbiter = PublicationArbiter::prepare(profile)?;
        let play_cost = Self::play_cost(control.plan())?;
        // All other fallible preparation precedes the schedule's ownership latch.
        let scheduler = stream.prepare_scheduler(control)?;
        Ok(Self {
            scheduler,
            arbiter,
            slots: slots.into_boxed_slice(),
            head: 0,
            held: 0,
            completed: 0,
            serial: 0,
            last_offer: None,
            state: PlaybackState::Stopped(control.anchor().position()),
            adopted_slot: None,
            closed: false,
            session_share: profile.limits().events().shares().session_event_share(),
            play_cost,
            operations: EventCount::measured(0),
            parameters: parameters::SessionParameters::empty(),
        })
    }
}
