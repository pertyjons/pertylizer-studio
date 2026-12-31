//! New settings for what plays, without a new plan and without a break.
use super::{JobError, preparation};
pub use crate::owned_patch::settings::{only_settings_differ, take_settings};
use crate::owned_patch::{NativeLimits, settings::Recipe};
use perty_engine::{
    host::live::LiveInputStream, plan::CompiledPlan, profile::HostProfile, settings::SettingsUpdate,
};
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    identity::InstrumentId,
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
        stream: &LiveInputStream,
        host: HostProfile,
        limits: NativeLimits,
    ) -> Self {
        let arranged = false;
        Self {
            snapshot: snapshot.clone(),
            plan: Arc::clone(stream.shared_plan()),
            recipe: Arc::new(Recipe::Single {
                instrument,
                arranged,
            }),
            host,
            limits: Arc::new(limits),
        }
    }

    /// Prepares the settings of `next` and gives them to `stream` at once. The caller has
    /// checked that everything else is the same, or follows it by itself.
    pub(super) fn change(
        &mut self,
        stream: &mut LiveInputStream,
        next: &ProjectSnapshot,
    ) -> Result<(), JobError> {
        let update = self
            .recipe
            .update(&self.plan, next, self.host, &self.limits)
            .map_err(preparation)?;
        let mut taken = PreparedSettings {
            snapshot: next.clone(),
            update,
        };
        stream
            .adopt_settings(&mut taken.update)
            .map_err(preparation)?;
        self.follow(taken);
        Ok(())
    }

    pub(super) fn revision(&self) -> ProjectRevision {
        self.snapshot.revision()
    }

    pub(super) fn only_settings_differ(&self, next: &ProjectSnapshot) -> bool {
        only_settings_differ(&self.snapshot, next)
    }

    /// The settings of `next` for the plan that plays, or why it needs another plan.
    pub fn prepare(&self, next: &ProjectSnapshot) -> Result<PreparedSettings, JobError> {
        if !self.only_settings_differ(next) {
            return Err(preparation("The edit changes more than settings"));
        }
        let update = self
            .recipe
            .update(&self.plan, next, self.host, &self.limits)
            .map_err(preparation)?;
        Ok(PreparedSettings {
            snapshot: next.clone(),
            update,
        })
    }

    pub(super) fn follow(&mut self, taken: PreparedSettings) {
        self.plan = Arc::clone(taken.update.plan());
        self.snapshot = taken.snapshot;
    }
}
