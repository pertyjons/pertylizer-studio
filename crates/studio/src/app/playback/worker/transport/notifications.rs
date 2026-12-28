//! Reports waiting for room in the UI mailbox.
use super::{replacement::Refusal, *};

/// Coalesced non-blocking notification slots so display diagnostics never overwrite
/// structural synchronization updates or live-commit rejections when the UI mailbox is full.
#[derive(Default)]
pub(super) struct PendingNotifications {
    pub(super) updated: Option<Event>,
    pub(super) rejected: Option<perty_project::authoring::revision::ProjectRevision>,
    pub(super) warning: Option<Refusal>,
    pub(super) applied: bool,
    pub(super) underrun: Option<UnderrunReport>,
}

impl PendingNotifications {
    pub(super) fn set_updated(&mut self, event: Event) {
        // The plan does not answer a warning about an edit made after it.
        if let Event::ArrangementUpdated(installed, ..) = &event {
            let ordinal = installed.revision().ordinal();
            self.warning
                .take_if(|warning| warning.revision.ordinal() <= ordinal);
        }
        self.updated = Some(event);
        self.rejected = None;
    }

    pub(super) fn set_rejected(
        &mut self,
        revision: perty_project::authoring::revision::ProjectRevision,
    ) {
        self.rejected = [self.rejected, Some(revision)]
            .into_iter()
            .flatten()
            .max_by_key(|revision| revision.ordinal());
    }

    pub(super) fn set_warning(&mut self, warning: Refusal) {
        // Only the newest edit that failed is still of interest.
        let ordinal = warning.revision.ordinal();
        if self
            .warning
            .as_ref()
            .is_none_or(|waiting| waiting.revision.ordinal() <= ordinal)
        {
            self.warning = Some(warning);
        }
    }

    /// Whether the outcome of an edit still waits for the UI.
    pub(super) fn has_outcome(&self) -> bool {
        self.applied || self.updated.is_some() || self.rejected.is_some() || self.warning.is_some()
    }

    pub(super) fn set_underrun(&mut self, report: UnderrunReport) {
        self.underrun = Some(report);
    }

    pub(super) fn try_flush(&mut self, ui: &UiSender<Report>, press: &Arc<Press>) -> bool {
        if let Some(event) = self.updated.take() {
            match ui.send(Report {
                press: press.clone(),
                event,
            }) {
                Ok(()) => {}
                Err(SendError::Full(unsent)) => {
                    self.updated = Some(unsent.event);
                    return true;
                }
                Err(SendError::Closed(_)) => return false,
            }
        }
        if let Some(revision) = self.rejected.take() {
            match ui.send(Report {
                press: press.clone(),
                event: Event::ArrangementLiveRejected(revision),
            }) {
                Ok(()) => {}
                Err(SendError::Full(_)) => {
                    self.rejected = Some(revision);
                    return true;
                }
                Err(SendError::Closed(_)) => return false,
            }
        }
        if let Some(Refusal { revision, reason }) = self.warning.take() {
            match ui.send(Report {
                press: press.clone(),
                event: Event::ArrangementWarning(revision, reason),
            }) {
                Ok(()) => {}
                Err(SendError::Full(unsent)) => {
                    if let Event::ArrangementWarning(revision, reason) = unsent.event {
                        self.warning = Some(Refusal { revision, reason });
                    }
                    return true;
                }
                Err(SendError::Closed(_)) => return false,
            }
        }
        if self.applied {
            match ui.send(Report {
                press: press.clone(),
                event: Event::Applied,
            }) {
                Ok(()) => self.applied = false,
                Err(SendError::Full(_)) => return true,
                Err(SendError::Closed(_)) => return false,
            }
        }
        if let Some(underrun) = self.underrun.take() {
            match ui.send(Report {
                press: press.clone(),
                event: Event::Underrun(underrun),
            }) {
                Ok(()) => {}
                Err(SendError::Full(_)) => {
                    self.underrun = Some(underrun);
                    return true;
                }
                Err(SendError::Closed(_)) => return false,
            }
        }
        true
    }
}
