//! Live parameters.
use super::super::expression::note_on;
use super::*;

/// Whether dials can move the sound while it plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveControls {
    Off,
    On,
}

impl Audition {
    /// The project whose settings sound.
    pub fn settings_revision(&self) -> ProjectRevision {
        self.settings.revision()
    }

    /// Plays on with the settings of `next`. An edit of modules or cables makes a new program,
    /// which starts the held keys again. An error leaves the preview as it was. A dial that is
    /// held must be sent again.
    pub fn change_settings(&mut self, next: &ProjectSnapshot) -> Result<(), JobError> {
        self.settings.admits(next)?;
        let prepared = self.settings.prepare_graph(next);
        prepared
            .and_then(|prepared| self.settings.play(&mut self.stream, prepared))
            .or_else(|_| self.rebuild(next))
    }

    fn rebuild(&mut self, after: &ProjectSnapshot) -> Result<(), JobError> {
        let (instrument, rate, controls) = (self.instrument, self.rate, LiveControls::On);
        let mut next =
            Self::prepare_with_control_budget(after, instrument, None, rate, controls, HOST_BYTES)?;
        next.key = self.key;
        if self.held {
            next.press_at(self.channel, self.velocity)?;
            next.chorded = self.chorded;
        }
        for message in self.controllers.iter() {
            next.expression(message)?;
        }
        for &(channel, key, velocity) in &self.chord {
            next.waiting.push_back(note_on(channel, key, velocity));
        }
        next.handover = Some(Handover::between(&mut self.stream, &mut next.stream)?);
        next.chord = std::mem::take(&mut self.chord);
        next.version = self.version;
        // Nobody waits for what became of the old keys.
        (self.onset, self.release) = (None, None);
        self.extras.clear();
        *self = next;
        Ok(())
    }

    pub fn live_warning(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// All live-controllable quantum-rate parameter targets resolved on this preview plan.
    pub fn live_targets(&self) -> impl Iterator<Item = &LiveParameterTarget> {
        self.params.targets()
    }

    pub fn has_live_target(&self, target: &LiveParameterTarget) -> bool {
        self.params.entry(target).is_some()
    }

    /// Publish any resolved quantum-rate parameter without recompiling the patch.
    pub fn set_parameter(
        &mut self,
        target: &LiveParameterTarget,
        value: ParameterValue,
        dial: Dial,
    ) -> Result<UpdateVersion, JobError> {
        let next = self
            .version
            .map_or(0, UpdateVersion::as_u64)
            .checked_add(1)
            .ok_or(JobError::Limit("preview parameter version"))?;
        let version = UpdateVersion::new(next).map_err(rendering)?;
        (self.params).write(&mut self.stream, target, value, dial, version)?;
        self.version = Some(version);
        Ok(version)
    }

    pub fn applied_parameter(&self, target: &LiveParameterTarget) -> Option<UpdateVersion> {
        self.params.applied(&self.stream, target)
    }
}
