//! Republish the selected closure before removing obsolete archives.
use super::*;

impl RecoveryStore {
    /// Every collection, including after a process restart, first republishes
    /// the complete selected closure and its sidecar. Rereading is insufficient.
    /// Unknown names, missing sidecars and corrupt closures never authorize deletion.
    pub(crate) fn collect(
        &self,
        claim: &LineClaim,
        observed: &ObservedHead,
    ) -> Result<ObservedHead, CollectionFailure> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, observed)?;
        let confirmed = self.confirm_collection(&path, observed)?;
        match self.remove_obsolete_archives(&path, &confirmed) {
            Ok(()) => Ok(confirmed),
            Err(source) => Err(CollectionFailure::Cleanup {
                confirmed: Box::new(confirmed),
                source,
            }),
        }
    }
    fn confirm_collection(
        &self,
        path: &Path,
        observed: &ObservedHead,
    ) -> Result<ObservedHead, RecoveryError> {
        let mut confirmed = observed.0.clone();
        if let HeadState::Live {
            capture,
            digest: expected,
            location,
            ..
        } = &mut confirmed.body
        {
            let decoded = self.decode_head(path, &observed.0)?;
            let DecodedArchive::Native {
                document, assets, ..
            } = decoded
            else {
                return Err(RecoveryError::Integrity);
            };
            let next = ArchiveLocation::generate()?;
            let actual = self.write_archive(path, next, &document, &assets, *capture)?;
            if actual != *expected {
                return Err(RecoveryError::Integrity);
            }
            *location = next;
        }
        self.write_head(path, Some(&observed.0), &confirmed)?;
        Ok(ObservedHead(confirmed))
    }
    fn remove_obsolete_archives(
        &self,
        path: &Path,
        confirmed: &ObservedHead,
    ) -> Result<(), RecoveryError> {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(token) = name.strip_suffix(".ptz.zip") else {
                continue;
            };
            let Ok(location) = ArchiveLocation::parse(token) else {
                continue;
            };
            if matches!(confirmed.0.body, HeadState::Live { location: selected, .. } if location == selected)
            {
                continue;
            }
            // Never traverse or delete an unexpected symlink/directory.
            if !entry.file_type()?.is_file() {
                return Err(RecoveryError::NonRegular(entry.path()));
            }
            fs::remove_file(entry.path())?;
        }
        File::open(path)?.sync_all()?;
        Ok(())
    }
}
