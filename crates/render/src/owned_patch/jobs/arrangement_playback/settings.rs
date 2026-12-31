//! Takes new settings into the running program.
use super::*;
use perty_engine::settings::SettingsNotTaken;

/// What became of [`ArrangementPlayback::change_settings`].
#[must_use]
pub enum SettingsAttempt {
    /// They sound from the next quantum. Every voice and tail plays on.
    Taken,
    /// A transport change or a new plan is on its way. Try again after the next block.
    Busy(PreparedSettings),
    /// Another plan plays than the one they were prepared for.
    Stale,
}

impl ArrangementPlayback {
    /// What plays now, to prepare new settings against on another thread.
    pub const fn settings_base(&self) -> &SettingsBase {
        &self.settings
    }

    /// Plays on with `prepared`. `overrides` are the dials that are held and not yet a
    /// part of the project.
    pub fn change_settings(
        &mut self,
        mut prepared: PreparedSettings,
        overrides: &BTreeMap<LiveParameterTarget, ParameterValue>,
    ) -> Result<SettingsAttempt, JobError> {
        self.drain_completed()?;
        if self.pending_replacement.is_some() || self.requested_seek.is_some() || self.finished {
            return Ok(SettingsAttempt::Busy(prepared));
        }
        match self
            .control
            .adopt_settings(&mut self.audio, &mut prepared.update)
        {
            Ok(()) => {}
            Err(SettingsNotTaken::Busy) => return Ok(SettingsAttempt::Busy(prepared)),
            Err(SettingsNotTaken::Stale(_)) => return Ok(SettingsAttempt::Stale),
        }
        self.plan = std::sync::Arc::clone(prepared.update.plan());
        self.settings.follow(prepared);
        // The project holds the other dials now.
        self.active_overrides
            .retain(|target, _| overrides.contains_key(target));
        for (target, value) in overrides {
            if self.has_live_target(target) {
                let _version = self.set_parameter(target, *value)?;
            }
        }
        Ok(SettingsAttempt::Taken)
    }
}
