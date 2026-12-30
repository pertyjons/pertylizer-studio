//! Observation handoff and transition queries. No owning value is dropped.

use super::{ObservationAdmission, ObservationReplacementOutcome, PreparedPlanReplacement};
use crate::host::session::transfer::SessionAudio;
use crate::observe::{ObservationHandoffError, ObservationSubscriptions};

impl SessionAudio {
    /// Called only after the sound commit.
    pub(super) fn install_observation_handoff(
        &self,
        candidate: &mut PreparedPlanReplacement,
        observers: &mut ObservationSubscriptions,
    ) {
        let result = match &candidate.observation {
            Some(ObservationAdmission::Prepared(prepared))
                if prepared.new_plan() == self.plan_id() =>
            {
                observers
                    .handoff(prepared)
                    .map(|()| prepared.successor_generation())
            }
            Some(ObservationAdmission::Prepared(_)) => Err(ObservationHandoffError::Origin),
            Some(ObservationAdmission::Refused(error)) => Err(*error),
            None => Err(ObservationHandoffError::NotPrepared),
        };
        candidate.observation_outcome = match result {
            Ok(generation) => ObservationReplacementOutcome::HandedOff { generation },
            Err(error) => {
                observers.end();
                ObservationReplacementOutcome::Ended(error)
            }
        };
    }
}

impl PreparedPlanReplacement {
    pub const fn running_boundary(&self) -> crate::time::SampleTime {
        self.running.anchor.time()
    }
    pub fn is_rendering_transition(&self) -> bool {
        self.running.stage == super::running::RunningStage::Fading
    }
    pub const fn transition_bytes(&self) -> crate::quantities::PreparedBytes {
        self.running.bytes
    }
}
