//! Applies document changes to running playback.
use super::*;

impl Controller {
    pub(in crate::app) fn changed(&self, snapshot: &ProjectSnapshot) -> Result<(), RuntimeError> {
        self.analyze.revision.set(Some(snapshot.revision()))?;
        let before = self.state.snapshot.replace(snapshot.clone());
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
            if same_instance
                && arrangement_refusal(snapshot.document().data()).is_none()
                && super::super::arrangement::regular_meter(snapshot)
            {
                let synced = self.state.arrangement_synced_ordinal.get()
                    == before.revision().ordinal().as_u64();
                if synced
                    && let Some(edits) =
                        live_edit::classify(&before, snapshot, live_edit::Scope::Arrangement)
                {
                    let nyquist = self.state.rate.get().as_f32() / 2.0;
                    let can_live = self
                        .state
                        .available
                        .borrow()
                        .as_ref()
                        .is_some_and(|targets| {
                            edits.iter().all(|edit| {
                                targets.contains(&edit.target)
                                    && (edit.target.cutoff_node().is_none()
                                        || edit.value.as_f32() < nyquist)
                            })
                        });
                    if can_live {
                        let any_cutoff = edits.iter().any(|e| e.target.cutoff_node().is_some());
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
                            return self.state.live.set(if any_cutoff {
                                "Applying cutoff".into()
                            } else {
                                "Applying live edit".into()
                            });
                        }
                    }
                }
                match updates.push(snapshot.clone()) {
                    Ok(()) => return self.state.show_updating(),
                    Err(message) => reason = message.to_owned(),
                }
            }
        } else if let Source::Pattern(instrument, _, sequence) = &press.source {
            let seed = |s: &ProjectSnapshot| s.document().data().seed;
            let next = if seed(&before) != seed(snapshot)
                && perty_render::owned_patch::jobs::instrument_compiles_seed(snapshot, *instrument)
            {
                Err("The project seed changed for a Script")
            } else {
                sequence.update(&before, snapshot)
            };
            match next {
                Ok(()) => {
                    return self.state.live.set(format!(
                        "Loop · Pattern {} · updating playback",
                        sequence.id().as_u64()
                    ));
                }
                Err(message) => {
                    if let Some(edits) = live_edit::classify(
                        &before,
                        snapshot,
                        live_edit::Scope::Instrument(*instrument),
                    ) {
                        match self.apply_live_edits(&press, snapshot, edits)? {
                            Ok(()) => return Ok(()),
                            Err(live_reason) => reason = live_reason,
                        }
                    } else {
                        reason = message.to_owned();
                    }
                }
            }
        } else if let Source::Key(instrument, _) = press.source
            && let Some(edits) =
                live_edit::classify(&before, snapshot, live_edit::Scope::Instrument(instrument))
        {
            match self.apply_live_edits(&press, snapshot, edits)? {
                Ok(()) => return Ok(()),
                Err(live_reason) => reason = live_reason,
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

    fn apply_live_edits(
        &self,
        press: &Arc<Press>,
        snapshot: &ProjectSnapshot,
        edits: Vec<live_edit::Edit>,
    ) -> Result<Result<(), String>, RuntimeError> {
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
        let available = self.state.available.borrow();
        let Some(targets) = available.as_ref() else {
            return Ok(Err(
                "Patch changed during preparation · Press again to rebuild".into(),
            ));
        };
        for edit in &edits {
            if !targets.contains(&edit.target) {
                return Ok(Err(if let Some(node) = edit.target.cutoff_node() {
                    format!(
                        "Live cutoff unavailable for filter {} · Press again to rebuild",
                        node.as_u64()
                    )
                } else {
                    "Live parameter unavailable · Press again to rebuild".into()
                }));
            }
        }
        drop(available);
        let any_cutoff = edits.iter().any(|edit| edit.target.cutoff_node().is_some());
        let mut last_pub = None;
        for edit in edits {
            match press.controls.publish(edit) {
                Ok(publication) => last_pub = Some(publication.id),
                Err(error) => return Ok(Err(error.to_string())),
            }
        }
        if let Some(pub_id) = last_pub {
            self.state
                .pending_committed
                .borrow_mut()
                .push_back((pub_id, snapshot.clone()));
            self.state
                .waiting
                .set(Some((pub_id, live_edit::Phase::Committed)));
            self.state.live.set(if any_cutoff {
                "Applying cutoff".into()
            } else {
                "Applying live edit".into()
            })?;
        }
        Ok(Ok(()))
    }
}

/// Whether two revisions differ only in names, notes, colors and editor layout.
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
        let inserts = old.channel.inserts.nodes.iter_mut();
        for (old, new) in inserts.zip(&new.channel.inserts.nodes) {
            old.description.clone_from(&new.description);
        }
    }
    &prior == data
}

pub(super) fn arrangement_refusal(
    data: &perty_project::document::ProjectCandidate,
) -> Option<&'static str> {
    if data
        .transport
        .loop_region
        .is_some_and(|region| region.enabled)
    {
        return Some("Arrangement playback does not support project loop regions");
    }
    if data
        .placements
        .iter()
        .any(|entry| matches!(entry, perty_project::timeline::Placement::Automation(_)))
    {
        return Some("Arrangement playback does not support automation placements");
    }
    data.placements
        .is_empty()
        .then_some("Place a pattern in Arrangement before playing")
}
