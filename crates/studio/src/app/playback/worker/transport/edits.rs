//! Live parameter edits on the running plan, and their fate when it is replaced.
use super::*;
use live_edit::{Phase, Publication};

/// The live parameters of the running plan.
pub(super) trait LiveParameters {
    fn has_target(&self, target: &LiveParameterTarget) -> bool;
    fn applied(&self, target: &LiveParameterTarget) -> Option<UpdateVersion>;
    fn set(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError>;
}

impl LiveParameters for ArrangementPlayback {
    fn has_target(&self, target: &LiveParameterTarget) -> bool {
        self.has_live_target(target)
    }

    fn applied(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        self.applied_parameter(target)
    }

    fn set(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
    ) -> Result<UpdateVersion, JobError> {
        self.set_parameter(target, value)
    }
}

pub(super) struct Edits {
    /// The project behind the running plan.
    pub(super) installed: ProjectSnapshot,
    /// Uncommitted values, which a new plan must start with.
    pub(super) previews: BTreeMap<LiveParameterTarget, ParameterValue>,
    /// Edits the renderer has not confirmed yet.
    pub(super) in_flight: Vec<(Publication, UpdateVersion)>,
}

/// What becomes of an unconfirmed edit when its plan is replaced.
enum Carried {
    /// The new plan will confirm it at this version.
    Waiting(Publication, UpdateVersion),
    /// The new plan already holds its value, or it has no use for it.
    Settled,
    /// Its gesture has nothing left to wait for.
    Dismissed(live_edit::PublicationId),
}

impl Edits {
    pub(super) fn new(running: &ProjectSnapshot) -> Self {
        Self {
            installed: running.clone(),
            previews: BTreeMap::new(),
            in_flight: Vec::new(),
        }
    }

    /// Reconciles in-flight publications against the newly installed plan. Returns
    /// whether a gesture was dismissed.
    ///
    /// Seeded previews may have received a fresh internal version during the swap,
    /// so any unconfirmed preview or restore is published again. Committed edits
    /// already incorporated into this revision are dropped.
    pub(super) fn install(
        &mut self,
        next: &ProjectSnapshot,
        lane: &live_edit::Lane,
        parameters: &mut impl LiveParameters,
    ) -> Result<bool, JobError> {
        self.previews
            .retain(|target, _| parameters.has_target(target));
        let mut dismissed = false;
        let mut waiting = Vec::with_capacity(self.in_flight.len());
        for (publication, version) in std::mem::take(&mut self.in_flight) {
            match self.carry(publication, version, next, parameters)? {
                Carried::Waiting(publication, version) => waiting.push((publication, version)),
                Carried::Settled => {}
                Carried::Dismissed(id) => {
                    lane.record_dismissed(id);
                    dismissed = true;
                }
            }
        }
        self.in_flight = waiting;
        self.installed = next.clone();
        Ok(dismissed)
    }

    fn carry(
        &mut self,
        mut publication: Publication,
        version: UpdateVersion,
        next: &ProjectSnapshot,
        parameters: &mut impl LiveParameters,
    ) -> Result<Carried, JobError> {
        let ended = if publication.edit.phase == Phase::Committed {
            Carried::Settled
        } else {
            Carried::Dismissed(publication.id)
        };
        let edit = &mut publication.edit;
        if !parameters.has_target(&edit.target) {
            return Ok(ended);
        }
        let ordinal = next.revision().ordinal();
        if edit.phase == Phase::Restored && edit.revision.ordinal() < ordinal {
            // The value to restore may have changed with the project.
            let Some(value) = live_edit::read_target_value(next, &edit.target) else {
                self.previews.remove(&edit.target);
                return Ok(ended);
            };
            edit.value = value;
            edit.revision = next.revision();
        } else if parameters.applied(&edit.target) == Some(version) {
            return Ok(Carried::Waiting(publication, version));
        } else if edit.phase == Phase::Committed && edit.revision.ordinal() <= ordinal {
            return Ok(Carried::Settled);
        }
        match parameters.set(&edit.target, edit.value) {
            Ok(version) => Ok(Carried::Waiting(publication, version)),
            Err(JobError::Execution { .. }) => {
                self.previews.remove(&edit.target);
                Ok(ended)
            }
            Err(error) => Err(error),
        }
    }
}
