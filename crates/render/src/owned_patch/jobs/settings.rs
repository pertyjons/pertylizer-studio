//! New settings for what plays, without a new plan and without a break.
use super::{JobError, preparation};
pub use crate::owned_patch::settings::{only_settings_differ, take_settings};
use crate::owned_patch::{NativeLimits, settings::Recipe};
use perty_engine::{
    host::live::LiveInputStream, plan::CompiledPlan, profile::HostProfile, settings::SettingsUpdate,
};
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    identity::{InstrumentId, PatternId},
};
use std::sync::Arc;

/// What plays, as a compiler beside the audio producer needs it.
#[derive(Clone)]
#[must_use]
pub struct SettingsBase {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) plan: Arc<CompiledPlan>,
    pub(super) recipe: Arc<Recipe>,
    pub(super) host: HostProfile,
    pub(super) limits: Arc<NativeLimits>,
}

/// Settings that fit the plan they were prepared for.
#[must_use]
pub struct PreparedSettings {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) update: SettingsUpdate,
}

impl SettingsBase {
    pub(super) fn for_instrument(
        snapshot: &ProjectSnapshot,
        instrument: InstrumentId,
        pattern: Option<PatternId>,
        stream: &LiveInputStream,
        host: HostProfile,
        limits: NativeLimits,
    ) -> Self {
        Self {
            snapshot: snapshot.clone(),
            plan: Arc::clone(stream.shared_plan()),
            recipe: Arc::new(Recipe::Audition(instrument, pattern)),
            host,
            limits: Arc::new(limits),
        }
    }

    pub(super) fn revision(&self) -> ProjectRevision {
        self.snapshot.revision()
    }

    /// The settings of `next` for the plan that plays, or why it needs another plan.
    pub fn prepare(&self, next: &ProjectSnapshot) -> Result<PreparedSettings, JobError> {
        self.admits(next)?;
        self.prepare_graph(next)
    }

    /// Refuses a project that differs in more than settings, modules and cables.
    pub(super) fn admits(&self, next: &ProjectSnapshot) -> Result<(), JobError> {
        if !only_settings_differ(&self.snapshot, next) {
            return Err(preparation("The edit changes more than settings"));
        }
        Ok(())
    }

    /// As [`Self::prepare`], where the caller follows everything that is not in the graph.
    pub(super) fn prepare_graph(
        &self,
        next: &ProjectSnapshot,
    ) -> Result<PreparedSettings, JobError> {
        let update = self
            .recipe
            .update(&self.plan, next, self.host, &self.limits)
            .map_err(preparation)?;
        Ok(PreparedSettings {
            snapshot: next.clone(),
            update,
        })
    }

    /// Gives `prepared` to the stream that plays.
    pub(super) fn play(
        &mut self,
        stream: &mut LiveInputStream,
        mut prepared: PreparedSettings,
    ) -> Result<(), JobError> {
        stream
            .adopt_settings(&mut prepared.update)
            .map_err(preparation)?;
        self.follow(prepared);
        Ok(())
    }

    pub(super) fn follow(&mut self, taken: PreparedSettings) {
        self.plan = Arc::clone(taken.update.plan());
        self.snapshot = taken.snapshot;
    }
}
