//! Reports while the arrangement plays.
use super::*;

impl State {
    pub(super) fn arrangement(&self, press: &Arc<Press>, event: Event) -> Result<(), RuntimeError> {
        match event {
            Event::ArrangementPrepared(rate, targets, warning) => {
                self.apply_prepared_targets(press, rate, targets)?;
                self.warning.set(warning.unwrap_or_default())?;
                self.status.set(format!(
                    "Playing arrangement · {} · {} Hz",
                    route(press),
                    rate.as_u32()
                ))
            }
            Event::ArrangementUpdated(installed, targets, warning) => {
                self.meters.set(None)?;
                self.arrangement_updated(press, installed, targets, warning)
            }
            Event::ArrangementLiveRejected(_revision) => self.arrangement_live_rejected(press),
            Event::ArrangementWarning(reason) => {
                eprintln!("[studio] arrangement warning: {reason}");
                self.live.set(String::new())?;
                self.warning
                    .set(format!("Previous mix continues · {reason}"))
            }
            Event::Finished => self.finish(press, Level::Info, "Arrangement finished".to_owned()),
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
        let synced_revision = if sounds_the_same(&installed_snapshot, &latest_doc) {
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
        self.running_snapshot.replace(Some(installed_snapshot));
        self.pending_committed.borrow_mut().clear();
        self.rejected
            .borrow_mut()
            .retain(|target, _| targets.contains(target));
        self.show_rejections()?;
        self.available.replace(Some(targets));
        self.warning.set(warning.unwrap_or_default())?;
        self.forget_commit();
        let has_newer = matches!(
            &press.source,
            Source::Arrangement { updates, .. } if updates.has_newer(synced_revision)
        );
        if !has_newer {
            self.live.set(format!(
                "Arrangement · revision {}",
                synced_revision.ordinal().as_u64()
            ))?;
        }
        Ok(())
    }

    fn arrangement_live_rejected(&self, press: &Press) -> Result<(), RuntimeError> {
        // A committed edit was rejected by the live lane (e.g. out-of-domain value or
        // target dropped concurrently). Desynchronize and fall back to full compilation
        // of the latest snapshot so playback never silently diverges from the project.
        self.arrangement_synced_ordinal.set(0);
        self.pending_committed.borrow_mut().clear();
        self.forget_commit();
        let latest = self.snapshot.borrow().clone();
        if let Source::Arrangement { updates, .. } = &press.source
            && arrangement_refusal(latest.document().data()).is_none()
            && crate::app::arrangement::regular_meter(&latest)
        {
            if let Err(reason) = updates.push(latest) {
                return self
                    .warning
                    .set(format!("Edit pending · Previous mix continues · {reason}"));
            }
            return self.live.set("Updating arrangement".into());
        }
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
