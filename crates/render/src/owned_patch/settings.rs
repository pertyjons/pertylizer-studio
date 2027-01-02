//! Compiles only the graph of an edited project, as new settings for a playing plan.
//!
//! The notes are what takes time in a compile, and they are the same when a dial moves.
use super::*;
use perty_engine::settings::{SettingsRefusal, SettingsUpdate};
use perty_project::document::ProjectCandidate;
use std::sync::Arc;

/// What a playing graph was compiled from, to lower it again with other settings.
#[derive(Debug, Clone)]
pub(crate) enum Recipe {
    /// Everything that is placed.
    Project {
        requests: Vec<PlacementSourceRequest>,
        extras: project_graph::Extras,
    },
    /// The only instrument that is placed.
    Placed(InstrumentId),
    /// One instrument for a key or a loop, placed or not.
    Audition(InstrumentId, Option<perty_project::identity::PatternId>),
}

impl Recipe {
    /// Lowers `snapshot` as before and compares it with the plan that plays.
    pub(crate) fn update(
        &self,
        running: &Arc<CompiledPlan>,
        snapshot: &ProjectSnapshot,
        host: HostProfile,
        limits: &NativeLimits,
    ) -> std::result::Result<SettingsUpdate, SettingsFault> {
        let lower = |route| lower_graph_ir(snapshot, route, host, limits);
        let ir = match self {
            Self::Project { requests, extras } => {
                if effects::all_detector_sources(snapshot) != extras.detectors {
                    return Err(SettingsFault::Refused(SettingsRefusal::Structure));
                }
                project_graph::prepare(snapshot, requests, host, limits, extras)?.ir
            }
            Self::Placed(instrument) => {
                let binding = route::bind_instance(snapshot, *instrument)?;
                lower(GraphRoute::from(&binding))?.ir
            }
            Self::Audition(instrument, pattern) => {
                let mut all = snapshot.document().data().instruments.iter();
                let instance = all.find(|entry| entry.id == *instrument);
                let instance = instance.ok_or_else(|| unsupported(*instrument, "instrument"))?;
                let route = match pattern {
                    Some(id) => GraphRoute::Loop(instance, *id),
                    None => GraphRoute::Audition(instance),
                };
                lower(route)?.ir
            }
        };
        let config = RenderConfig::new(host);
        Ok(SettingsUpdate::prepare(running, &ir, &config)?)
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SettingsFault {
    #[error(transparent)]
    Lower(#[from] Fault),
    #[error(transparent)]
    Refused(#[from] SettingsRefusal),
}

/// Makes everything in `old` that a sound is set with, and everything that is not heard,
/// equal to `new`. What still differs needs more than new settings.
///
/// These are whole parts of a project. Which fields inside them can change is for the
/// compiled plans to say.
pub fn take_settings(old: &mut ProjectCandidate, new: &ProjectCandidate) {
    old.allocation.clone_from(&new.allocation);
    old.editor.clone_from(&new.editor);
    old.metadata.clone_from(&new.metadata);
    old.transport.loop_region = new.transport.loop_region;
    (old.transport.sections).clone_from(&new.transport.sections);
    old.master.clone_from(&new.master);
    old.returns.clone_from(&new.returns);
    old.mod_grids.clone_from(&new.mod_grids);
    for (old, new) in old.instruments.iter_mut().zip(&new.instruments) {
        take_instrument_settings(old, new);
    }
    for (old, new) in old.tracks.iter_mut().zip(&new.tracks) {
        if let (Track::Instrument(old), Track::Instrument(new)) = (old, new)
            && old.id == new.id
        {
            old.metadata.clone_from(&new.metadata);
            old.mix.clone_from(&new.mix);
            old.sends.clone_from(&new.sends);
        }
    }
}

/// As [`take_settings`], for one instrument.
pub(crate) fn take_instrument_settings(old: &mut InstrumentInstance, new: &InstrumentInstance) {
    old.name.clone_from(&new.name);
    old.description.clone_from(&new.description);
    old.category = new.category;
    old.color = new.color;
    old.trim = new.trim;
    old.patch.clone_from(&new.patch);
    old.channel.clone_from(&new.channel);
}

/// Whether two revisions can share their notes and differ in nothing but settings.
#[must_use]
pub fn only_settings_differ(before: &ProjectSnapshot, after: &ProjectSnapshot) -> bool {
    let assets = |snapshot: &ProjectSnapshot| -> Vec<_> {
        let assets = snapshot.assets().iter();
        assets.map(|asset| (asset.id(), asset.encoding())).collect()
    };
    if before.revision().instance() != after.revision().instance()
        || assets(before) != assets(after)
        || effects::all_detector_sources(before) != effects::all_detector_sources(after)
    {
        return false;
    }
    let mut prior = before.document().candidate();
    take_settings(&mut prior, after.document().data());
    &prior == after.document().data()
}
