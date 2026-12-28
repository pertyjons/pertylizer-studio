//! Reports while the arrangement plays.
use super::*;

const CONTINUES: &str = "Previous mix continues · ";

impl State {
    pub(super) fn arrangement(&self, press: &Arc<Press>, event: Event) -> Result<(), RuntimeError> {
        match event {
            Event::ArrangementPrepared(rate, targets, warning) => {
                self.apply_prepared_targets(press, rate, targets)?;
                self.plan_warning.replace(warning.unwrap_or_default());
                self.show_plan_warning()?;
                self.status.set(format!(
                    "Playing arrangement · {} · {} Hz",
                    route(press),
                    rate.as_u32()
                ))
            }
            Event::ArrangementUpdated(installed, targets, warning) => {
                let unseen = self.meters.get()?.and_then(|window| window.retired());
                self.meters.set(unseen.map(Rc::new))?;
                self.arrangement_updated(press, installed, targets, warning)
            }
            Event::ArrangementLiveRejected(revision) => {
                self.arrangement_live_rejected(press, revision)
            }
            Event::ArrangementWarning(revision, reason) => {
                eprintln!("[studio] arrangement warning: {reason}");
                self.arrangement_refused(press, revision, &reason)
            }
            Event::Finished => {
                let mut message = "Arrangement finished".to_owned();
                if self.refused.get().is_some() {
                    // The reason would otherwise go away with the playback.
                    let warning = self.warning.get()?;
                    message.push_str(" · ");
                    message.push_str(&warning.replacen(CONTINUES, "", 1));
                }
                self.finish(press, Level::Info, message)
            }
            Event::Failed(reason) => {
                eprintln!("[studio] arrangement playback failed: {reason}");
                self.finish(
                    press,
                    Level::Error,
                    format!("Cannot play arrangement · Playback stopped · {reason}"),
                )
            }
            _ => Ok(()),
        }
    }

    /// A new plan plays. Previews and rejections go on from its values.
    fn arrangement_updated(
        &self,
        press: &Press,
        installed_snapshot: ProjectSnapshot,
        targets: BTreeSet<LiveParameterTarget>,
        warning: Option<String>,
    ) -> Result<(), RuntimeError> {
        let latest_doc = self.snapshot.borrow().clone();
        // While a newer plan is on its way the project stays unsynced, even if this
        // plan sounds like it. A live edit would otherwise supersede that plan.
        // A project that is synced already waits for nothing.
        let synced = self.arrangement_synced_ordinal.get();
        let awaited = matches!(
            &press.source,
            Source::Arrangement { updates, .. }
                if updates.has_newer(installed_snapshot.revision())
                    && updates.latest_ordinal() > synced
        );
        let synced_revision = if !awaited && sounds_the_same(&installed_snapshot, &latest_doc) {
            if let Source::Arrangement { updates, .. } = &press.source {
                updates.advance_synced_ordinal(latest_doc.revision());
            }
            latest_doc.revision()
        } else {
            installed_snapshot.revision()
        };
        self.arrangement_synced_ordinal
            .set(synced_revision.ordinal().as_u64());
        let nyquist = self.rate.get().as_f32() / 2.0;
        self.drafts.borrow_mut().retain(|target, draft| {
            if !targets.contains(target) {
                return false;
            }
            let baseline = live_edit::read_target_value(&installed_snapshot, target)
                .filter(|val| target.cutoff_node().is_none() || val.as_f32() < nyquist);
            match baseline {
                Some(val) => {
                    draft.restore_value = Some(val);
                    true
                }
                None => false,
            }
        });
        self.plan.set(Some(installed_snapshot.revision().ordinal()));
        self.running_snapshot.replace(Some(installed_snapshot));
        self.pending_committed.borrow_mut().clear();
        self.rejected
            .borrow_mut()
            .retain(|target, _| targets.contains(target));
        self.show_rejections()?;
        self.available.replace(Some(targets));
        self.plan_warning.replace(warning.unwrap_or_default());
        self.forget_commit();
        // A gesture that was confirmed before this plan has nothing to say after it.
        let superseded = press.controls.superseded();
        if self.waiting.get().is_some_and(|(id, _)| id <= superseded) {
            self.waiting.set(None);
        }
        self.deferred.borrow_mut().take_if(|p| p.id <= superseded);
        if self.refused.get() > Some(synced_revision.ordinal()) {
            // The newest edit still cannot play, whatever this older plan says.
            return Ok(());
        }
        self.refused.set(None);
        self.show_plan_warning()?;
        if awaited {
            return self.show_awaited();
        }
        self.updating.set(false);
        if matches!(
            &press.source,
            Source::Arrangement { updates, .. } if updates.has_newer(synced_revision)
        ) {
            // The newer edit is a live one and has its own status.
            return Ok(());
        }
        if let Some(confirmed) = self.deferred.take() {
            return self.live.set(live_edit::format_applied(&confirmed.edit));
        }
        self.live.set(format!(
            "Arrangement · revision {}",
            synced_revision.ordinal().as_u64()
        ))
    }

    fn show_plan_warning(&self) -> Result<(), RuntimeError> {
        self.warning.set(self.plan_warning.borrow().clone())
    }

    /// The plan of an edit cannot play. That matters only for the newest edit.
    fn arrangement_refused(
        &self,
        press: &Press,
        revision: ProjectRevision,
        reason: &str,
    ) -> Result<(), RuntimeError> {
        let ordinal = revision.ordinal();
        let superseded = matches!(
            &press.source,
            Source::Arrangement { updates, .. } if updates.has_newer(revision)
        );
        if superseded || ordinal.as_u64() <= self.arrangement_synced_ordinal.get() {
            return Ok(());
        }
        self.deferred.take();
        self.refused.set(Some(ordinal));
        self.updating.set(false);
        // A late confirmation of an earlier edit or gesture has nothing to say.
        self.waiting.set(None);
        self.live.set(String::new())?;
        self.warning.set(format!("{CONTINUES}{reason}"))
    }

    /// An edit was sent to the compiler, perhaps one that was refused before.
    pub(in crate::app::playback) fn show_updating(&self) -> Result<(), RuntimeError> {
        if self.refused.take().is_some() {
            self.show_plan_warning()?;
        }
        self.show_awaited()
    }

    fn show_awaited(&self) -> Result<(), RuntimeError> {
        self.live.set("Updating arrangement".into())?;
        self.updating.set(true);
        Ok(())
    }

    fn arrangement_live_rejected(
        &self,
        press: &Press,
        revision: ProjectRevision,
    ) -> Result<(), RuntimeError> {
        if Some(revision.ordinal()) <= self.plan.get() {
            // The running plan was compiled with that edit in the project.
            return Ok(());
        }
        // A committed edit was rejected by the live lane (e.g. out-of-domain value or
        // target dropped concurrently). Desynchronize and fall back to full compilation
        // of the latest snapshot so playback never silently diverges from the project.
        self.arrangement_synced_ordinal.set(0);
        self.pending_committed.borrow_mut().clear();
        self.forget_commit();
        if self.refused.get() >= Some(revision.ordinal()) {
            // The newest edit has failed already, and compiling it again fails too.
            return Ok(());
        }
        let latest = self.snapshot.borrow().clone();
        let newest = Some(latest.revision().ordinal());
        if let Source::Arrangement { updates, .. } = &press.source
            && arrangement_refusal(latest.document().data()).is_none()
            && crate::app::arrangement::regular_meter(&latest)
        {
            if let Err(reason) = updates.push(latest) {
                self.refused.set(newest);
                self.updating.set(false);
                self.live.set(String::new())?;
                return self
                    .warning
                    .set(format!("Edit pending · Previous mix continues · {reason}"));
            }
            return self.show_updating();
        }
        self.refused.set(newest);
        self.updating.set(false);
        self.live.set(String::new())?;
        self.warning
            .set("Edit pending · Previous mix continues · Live parameter update rejected".into())
    }

    /// Stops waiting for a committed edit that the renderer will not confirm.
    fn forget_commit(&self) {
        if self
            .waiting
            .get()
            .is_some_and(|(_, phase)| phase == live_edit::Phase::Committed)
        {
            self.waiting.set(None);
        }
    }
}
