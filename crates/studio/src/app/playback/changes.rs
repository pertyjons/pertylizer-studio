//! Applies document changes to running playback.
use super::*;
use std::sync::PoisonError;

impl Controller {
    pub(in crate::app) fn changed(&self, snapshot: &ProjectSnapshot) -> Result<(), RuntimeError> {
        self.analyze.changed(snapshot)?;
        let before = self.state.snapshot.replace(snapshot.clone());
        #[cfg(target_os = "linux")]
        if let Some(press) = self.state.current.borrow().as_ref() {
            self.coordinator.midi.update(press, snapshot);
        }
        self.analyze.check_wiring(&before, snapshot);
        self.state.finish_cancel(false)?;
        let current = self.state.current.borrow().clone();
        let Some(press) = current else {
            self.state.end_controls()?;
            return self.state.status.set(String::new());
        };
        if matches!(press.source, Source::Capture(_)) {
            return Ok(());
        }
        if let Source::Arrangement { region, .. } = &press.source {
            // The worker follows this at once, also when nothing else has changed.
            let next = snapshot.document().data().transport.loop_region;
            *region.lock().unwrap_or_else(PoisonError::into_inner) = next;
        }
        // Moving a module or renaming an instrument leaves the sound playing.
        if sounds_the_same(&before, snapshot) {
            if let Source::Pattern(_, _, sequence) = &press.source
                && before.document().data().editor.note_lanes
                    != snapshot.document().data().editor.note_lanes
                && let Err(reason) = sequence.update(&before, snapshot)
            {
                return self.state.live.set(reason.into());
            }
            if let Source::Arrangement { updates, .. } = &press.source
                && self.state.arrangement_synced_ordinal.get()
                    == before.revision().ordinal().as_u64()
            {
                self.state
                    .arrangement_synced_ordinal
                    .set(snapshot.revision().ordinal().as_u64());
                if self.state.pending_committed.borrow().is_empty() {
                    self.state.running_snapshot.replace(Some(snapshot.clone()));
                }
                updates.advance_synced_ordinal(snapshot.revision());
            }
            return Ok(());
        }
        let mut reason = "Project changed".to_owned();
        if let Source::Arrangement { updates, .. } = &press.source {
            let same_instance = before.revision().instance() == snapshot.revision().instance();
            if same_instance && has_placed_pattern(snapshot.document().data()) {
                let synced = self.state.arrangement_synced_ordinal.get()
                    == before.revision().ordinal().as_u64();
                if synced
                    && let Some(edits) =
                        live_edit::classify(&before, snapshot, live_edit::Scope::Arrangement)
                {
                    let can_live = self
                        .state
                        .available
                        .borrow()
                        .as_ref()
                        .is_some_and(|targets| {
                            edits.iter().all(|edit| targets.contains(&edit.target))
                        });
                    if can_live {
                        let mut cleared_rejection = false;
                        for edit in &edits {
                            if self
                                .state
                                .rejected
                                .borrow_mut()
                                .remove(&edit.target)
                                .is_some()
                            {
                                cleared_rejection = true;
                            }
                            self.state.drafts.borrow_mut().remove(&edit.target);
                        }
                        if cleared_rejection {
                            self.state.show_rejections()?;
                        }
                        let mut last_pub = None;
                        let mut failed = false;
                        for edit in edits {
                            match press.controls.publish(edit) {
                                Ok(publication) => last_pub = Some(publication.id),
                                Err(_) => {
                                    failed = true;
                                    break;
                                }
                            }
                        }
                        if !failed && let Some(pub_id) = last_pub {
                            self.state
                                .arrangement_synced_ordinal
                                .set(snapshot.revision().ordinal().as_u64());
                            self.state
                                .pending_committed
                                .borrow_mut()
                                .push_back((pub_id, snapshot.clone()));
                            updates.advance_synced_ordinal(snapshot.revision());
                            self.state
                                .waiting
                                .set(Some((pub_id, live_edit::Phase::Committed)));
                            return self.state.live.set("Applying live edit".into());
                        }
                    }
                }
                self.state.commit_drafts(&press, &before, snapshot);
                match updates.push(snapshot.clone()) {
                    Ok(()) => return self.state.show_updating(),
                    Err(message) => reason = message.to_owned(),
                }
            }
        } else if let Source::Pattern(instrument, ..) | Source::Key(instrument, _, _) =
            &press.source
        {
            let scope = live_edit::Scope::Instrument(*instrument);
            let edits = live_edit::classify(&before, snapshot, scope).unwrap_or_default();
            let told = edits.last().map(live_edit::format_applied);
            self.state
                .following
                .replace(told.map(|text| (snapshot.revision(), text)));
            self.state.settle_drafts(&before, snapshot)?;
            match follow(&press, &before, snapshot, *instrument) {
                Ok(message) => {
                    self.state.hold_drafts(&press)?;
                    return self.state.live.set(message);
                }
                Err(message) => reason = message,
            }
        }
        let _retired = self.invalidate();
        self.state.end_controls()?;
        if press.released() {
            return self
                .state
                .status
                .set(press.diagnostic(format!("Preview tail stopped · {reason}")));
        }
        if press.latch {
            self.state.hold.set(false)?;
        }
        self.state
            .status
            .set(press.diagnostic(format!("Preview stopped · {reason}")))
    }
}

/// Hands the project to the worker of a loop or a held key, which plays on with it. Returns
/// what to show until it does, or why it cannot.
fn follow(
    press: &Press,
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    instrument: InstrumentId,
) -> Result<String, String> {
    use perty_render::owned_patch::jobs::{instrument_compiles_seed, settings};
    let Source::Pattern(_, _, sequence) = &press.source else {
        if !settings::only_settings_differ(before, after) {
            return Err("Project changed".into());
        }
        let sent = press.controls.change_settings(after.clone());
        return sent
            .map(|()| "Applying settings".into())
            .map_err(|error| error.to_string());
    };
    let seed = |s: &ProjectSnapshot| s.document().data().seed;
    if seed(before) != seed(after) && instrument_compiles_seed(after, instrument) {
        return Err("The project seed changed for a Script".into());
    }
    sequence.update(before, after)?;
    Ok(format!(
        "Loop · Pattern {} · updating playback",
        sequence.id().as_u64()
    ))
}

/// Whether two revisions differ only in names, notes, colors, sections, the loop and editor
/// layout.
/// Comparing the rest whole also covers project fields added later.
pub(super) fn sounds_the_same(before: &ProjectSnapshot, after: &ProjectSnapshot) -> bool {
    let assets = |snapshot: &ProjectSnapshot| -> Vec<_> {
        let assets = snapshot.assets().iter();
        assets.map(|asset| (asset.id(), asset.encoding())).collect()
    };
    if before.revision().instance() != after.revision().instance()
        || assets(before) != assets(after)
    {
        return false;
    }
    let mut prior = before.document().candidate();
    let data = after.document().data();
    if prior.instruments.len() != data.instruments.len() {
        return false;
    }
    prior.allocation.clone_from(&data.allocation);
    prior.editor.clone_from(&data.editor);
    prior.metadata.clone_from(&data.metadata);
    prior.transport.loop_region = data.transport.loop_region;
    (prior.transport.sections).clone_from(&data.transport.sections);
    for (old, new) in prior.instruments.iter_mut().zip(&data.instruments) {
        old.name.clone_from(&new.name);
        old.description.clone_from(&new.description);
        old.category = new.category;
        old.color = new.color;
        old.patch.metadata.clone_from(&new.patch.metadata);
        let nodes = old.patch.graph.nodes.iter_mut();
        for (old, new) in nodes.zip(&new.patch.graph.nodes) {
            old.description.clone_from(&new.description);
        }
        let inserts = old.channel.inserts.effects.iter_mut();
        for (old, new) in inserts.zip(&new.channel.inserts.effects) {
            old.node.description.clone_from(&new.node.description);
        }
    }
    if prior.returns.len() == data.returns.len() {
        for (old_bus, new_bus) in prior.returns.iter_mut().zip(&data.returns) {
            for (old, new) in old_bus
                .effects
                .effects
                .iter_mut()
                .zip(&new_bus.effects.effects)
            {
                old.node.description.clone_from(&new.node.description);
            }
        }
    }
    for (old, new) in prior
        .master
        .effects
        .effects
        .iter_mut()
        .zip(&data.master.effects.effects)
    {
        old.node.description.clone_from(&new.node.description);
    }
    &prior == data
}

pub(super) fn has_placed_pattern(data: &perty_project::document::ProjectCandidate) -> bool {
    data.placements
        .iter()
        .any(|entry| matches!(entry, perty_project::timeline::Placement::Pattern(_)))
}
