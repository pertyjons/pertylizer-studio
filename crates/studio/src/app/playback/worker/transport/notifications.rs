//! Reports waiting for room in the UI mailbox.
use super::*;

/// Coalesced non-blocking notification slots so display diagnostics never overwrite
/// structural synchronization updates or live-commit rejections when the UI mailbox is full.
#[derive(Default)]
pub(super) struct PendingNotifications {
    pub(super) updated: Option<Event>,
    pub(super) rejected: Option<perty_project::authoring::revision::ProjectRevision>,
    pub(super) warning: Option<String>,
    pub(super) applied: bool,
    pub(super) underrun: Option<UnderrunReport>,
}

impl PendingNotifications {
    pub(super) fn set_updated(&mut self, event: Event) {
        self.updated = Some(event);
        self.rejected = None;
        self.warning = None;
    }

    pub(super) fn set_rejected(
        &mut self,
        revision: perty_project::authoring::revision::ProjectRevision,
    ) {
        self.rejected = Some(revision);
    }

    pub(super) fn set_warning(&mut self, reason: String) {
        self.warning = Some(reason);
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
        if let Some(reason) = self.warning.take() {
            match ui.send(Report {
                press: press.clone(),
                event: Event::ArrangementWarning(reason),
            }) {
                Ok(()) => {}
                Err(SendError::Full(unsent)) => {
                    if let Event::ArrangementWarning(msg) = unsent.event {
                        self.warning = Some(msg);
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
