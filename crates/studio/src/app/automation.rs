//! What UI automation may ask of the open document beyond its controls.
use super::commands::Commands;
use pert_ui::RuntimeError;

/// Follows the document that the window shows, also after a replacement.
#[derive(Clone)]
pub(crate) struct Automation(Commands);

impl Automation {
    pub(super) fn new(commands: Commands) -> Self {
        Self(commands)
    }

    /// The document's instance-qualified revision.
    pub(crate) fn revision(&self) -> Result<String, RuntimeError> {
        let session = self.0.session()?;
        let revision = session.owner.borrow().core.snapshot().revision();
        Ok(revision.to_string())
    }

    /// The root of the interface, which opening another project replaces.
    pub(crate) fn root(&self) -> Result<pert_ui::WidgetId, RuntimeError> {
        let root = self.0.session()?.nav.root.borrow().clone();
        root.ok_or(RuntimeError::Unmounted)
    }

    /// Live session messages even when the console view is paused or hidden.
    pub(crate) fn activity(&self) -> Result<Vec<crate::console::Entry>, RuntimeError> {
        self.0.console.entries()
    }

    /// The audio that Analyze shows, if it has any.
    pub(crate) fn interval(&self) -> Result<Option<super::analyze::Interval>, RuntimeError> {
        self.0.session()?.audition.analyze.interval()
    }

    /// Render times of the latest playback, if there was any.
    pub(crate) fn playback(&self) -> Result<Option<super::PlaybackReading>, RuntimeError> {
        Ok(self.0.session()?.audition.playback())
    }

    /// Stops audition and playback.
    pub(crate) fn stop(&self) -> Result<(), RuntimeError> {
        self.0.session()?.audition.stop()
    }
}

#[cfg(test)]
mod tests;
