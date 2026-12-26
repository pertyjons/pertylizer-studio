//! UI automation keeps clipboard text local to its process.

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
