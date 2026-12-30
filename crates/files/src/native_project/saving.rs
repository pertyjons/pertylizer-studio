//! Saves and their destinations.
use super::*;

impl NativeProjectFiles {
    /// Publish to the exact destination. Before Save As/Export Copy, use
    /// `native_destination` and confirm that resulting path with the caller.
    pub fn save(
        &mut self,
        id: &NativeDocumentId,
        expected: ExpectedRevision,
        intent: SaveIntent,
    ) -> Result<SavePublication<NativeFileError>, NativeServiceError> {
        let index = self.index(id)?;
        let document = self.documents[index]
            .as_ref()
            .ok_or(NativeServiceError::ClosedDocument)?;
        if let SaveIntent::SaveAs(path)
        | SaveIntent::ExportCopy(path)
        | SaveIntent::ExportPortable(path, _) = &intent
            && !has_native_suffix(path.as_path())
        {
            return Err(NativeServiceError::NativeExtensionRequired);
        }
        let request = self
            .root
            .request(&id.0, &document.application, expected, intent)?;
        let publication = self
            .root
            .publish_next(&id.0)
            .map_err(Box::new)?
            .ok_or(NativeServiceError::MissingPublication)?;
        // No other writer can enter this synchronous, exclusive service call.
        debug_assert_eq!(publication.request, request);
        Ok(publication)
    }
}

/// Prepare an explicit native destination before overwrite confirmation.
/// Saving never appends this suffix implicitly. Existing suffix case is preserved.
pub fn native_destination(path: SavePath) -> Result<SavePath, InvalidSavePath> {
    let mut result = path.as_path().to_path_buf();
    let name = result.file_name().ok_or(InvalidSavePath)?;
    if !has_native_suffix(&result) {
        let mut name = name.to_os_string();
        name.push(".ptz.zip");
        result.set_file_name(name);
    }
    SavePath::try_from(result)
}
fn has_native_suffix(path: &std::path::Path) -> bool {
    path.file_name().is_some_and(|name| {
        let bytes = name.as_encoded_bytes();
        bytes
            .get(bytes.len().saturating_sub(b".ptz.zip".len())..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".ptz.zip"))
    })
}
