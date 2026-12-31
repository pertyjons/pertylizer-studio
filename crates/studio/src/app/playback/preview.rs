//! Audible previews of a parameter drag.
use super::*;

pub(super) struct Draft {
    pub(super) token: pert_ui::parameter::EditToken,
    pub(super) edit: live_edit::Edit,
    pub(super) restore_value: Option<ParameterValue>,
}

impl Controller {
    pub(in crate::app) fn dial_preview(self: &Rc<Self>) -> crate::song::DialPreview {
        let controller = Rc::downgrade(self);
        Rc::new(move |target, token, value| {
            if let Some(owner) = controller.upgrade() {
                owner.preview_parameter(target, token, value);
            }
        })
    }

    // Parameter delivery can run during teardown. Only touch local state and
    // the cold queue here. Mailbox handlers write UI signals after delivery.
    fn preview_parameter(
        &self,
        target: &LiveParameterTarget,
        token: &pert_ui::parameter::EditToken,
        value: crate::song::LiveGesture,
    ) {
        use crate::song::LiveGesture;
        let state = &self.state;
        let Some(press) = state.current.borrow().clone() else {
            return;
        };
        let available = state.available.borrow();
        if available
            .as_ref()
            .is_some_and(|targets| !targets.contains(target))
        {
            return;
        }
        let is_cutoff = target.cutoff_node().is_some();
        let snapshot = state.snapshot.borrow();
        let mut drafts = state.drafts.borrow_mut();
        let rejection = match value {
            LiveGesture::Invalid => Some(if is_cutoff {
                "Invalid frequency"
            } else {
                "Invalid value"
            }),
            LiveGesture::Preview(param_value)
                if is_cutoff
                    && available.is_some()
                    && param_value.as_f32() >= state.rate.get().as_f32() / 2.0 =>
            {
                Some("At or above Nyquist")
            }
            _ => None,
        };
        if let Some(reason) = rejection {
            state
                .rejected
                .borrow_mut()
                .insert(target.clone(), (token.clone(), reason));
            self.wake_ui();
            return;
        }
        if state
            .rejected
            .borrow()
            .get(target)
            .is_some_and(|(owner, _)| owner == token)
        {
            state.rejected.borrow_mut().remove(target);
            self.wake_ui();
        }
        let nyquist = state.rate.get().as_f32() / 2.0;
        let valid_for_plan =
            |val: ParameterValue| !is_cutoff || available.is_none() || val.as_f32() < nyquist;
        let running_baseline = || {
            state
                .running_snapshot
                .borrow()
                .as_ref()
                .and_then(|snap| live_edit::read_target_value(snap, target))
                .filter(|val| valid_for_plan(*val))
        };
        let arrangement_unsynced = matches!(press.source, Source::Arrangement { .. })
            && state.arrangement_synced_ordinal.get() != snapshot.revision().ordinal().as_u64();
        let (phase, param_value, restore_value) = if let LiveGesture::Preview(param_value) = value {
            let restore_value = drafts
                .get(target)
                .filter(|d| &d.token == token)
                .map_or_else(
                    || {
                        if arrangement_unsynced {
                            running_baseline()
                        } else {
                            live_edit::read_target_value(&snapshot, target)
                                .filter(|val| valid_for_plan(*val))
                                .or_else(running_baseline)
                        }
                    },
                    |d| d.restore_value,
                );
            if available.is_some() && restore_value.is_none() {
                state
                    .rejected
                    .borrow_mut()
                    .insert(target.clone(), (token.clone(), "Cannot restore baseline"));
                self.wake_ui();
                return;
            }
            (live_edit::Phase::Preview, param_value, restore_value)
        } else {
            // A successful write or an external update already superseded the draft.
            if drafts.get(target).map(|d| &d.token) != Some(token) {
                return;
            }
            let draft = drafts.remove(target);
            let restored = if arrangement_unsynced {
                draft
                    .and_then(|d| d.restore_value)
                    .filter(|val| valid_for_plan(*val))
                    .or_else(running_baseline)
            } else {
                live_edit::read_target_value(&snapshot, target)
                    .filter(|val| valid_for_plan(*val))
                    .or_else(|| {
                        draft
                            .and_then(|d| d.restore_value)
                            .filter(|val| valid_for_plan(*val))
                    })
                    .or_else(running_baseline)
            };
            let Some(restored) = restored else {
                // Defensive fallback if no valid baseline remains: clear any cached
                // arrangement override without submitting an out-of-domain value.
                if available.is_some()
                    && let Err(error) = press.controls.clear_override(target.clone())
                {
                    self.cancel_with_reason(format!("Live preview failed: {error}"));
                }
                return;
            };
            (live_edit::Phase::Restored, restored, None)
        };
        let arranged = matches!(press.source, Source::Arrangement { .. });
        let edit_revision = if phase == live_edit::Phase::Restored && arranged {
            state
                .running_snapshot
                .borrow()
                .as_ref()
                .map_or(snapshot.revision(), ProjectSnapshot::revision)
        } else {
            snapshot.revision()
        };
        let edit = live_edit::Edit {
            revision: edit_revision,
            target: target.clone(),
            value: param_value,
            phase,
        };
        if phase == live_edit::Phase::Preview {
            drafts.insert(
                target.clone(),
                Draft {
                    token: token.clone(),
                    edit: edit.clone(),
                    restore_value,
                },
            );
        }
        if available.is_none() {
            return;
        }
        match press.controls.publish(edit) {
            Ok(publication) => state
                .waiting
                .set(Some((publication.id, publication.edit.phase))),
            Err(error) => {
                self.cancel_with_reason(format!("Live preview failed: {error}"));
            }
        }
    }
}
