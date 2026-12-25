//! The lab profile of `--mcp-ui`: a process that reaches no user files.
//!
//! The profile covers the whole process. It is entered once, before the first
//! project or window exists, and cannot be left. Each function that would
//! reach a file asks [`files`] first, so a control, a shortcut and the command
//! palette are refused alike.
use crate::document::Error;
use std::sync::OnceLock;

static LAB: OnceLock<()> = OnceLock::new();

const REFUSED: &str = "Files are unavailable in an --mcp-ui lab session";

/// Enters the lab profile for the rest of the process.
#[cfg(target_os = "linux")]
pub(crate) fn enter() -> Result<(), Error> {
    LAB.set(())
        .map_err(|()| "The lab profile is already active".into())
}

#[must_use]
pub(crate) fn active() -> bool {
    #[cfg(test)]
    if tests::forced() {
        return true;
    }
    LAB.get().is_some()
}

/// Refuses file access inside the lab profile.
pub(crate) fn files() -> Result<(), &'static str> {
    if active() {
        return Err(REFUSED);
    }
    Ok(())
}

/// A clipboard that ends with the process.
#[derive(Default)]
pub(crate) struct LabClipboard(Option<String>);

impl pert_ui::Clipboard for LabClipboard {
    fn read_text(&mut self) -> Result<String, pert_ui::ClipboardError> {
        self.0.clone().ok_or(pert_ui::ClipboardError::NoText)
    }
    fn write_text(&mut self, text: &str) -> Result<(), pert_ui::ClipboardError> {
        self.0 = Some(text.to_owned());
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
