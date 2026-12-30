//! Remove archives that no head selects.
use super::*;

impl RecoveryStore {
    /// Remove the archives that a durably written head no longer selects.
    pub(crate) fn collect(
        &self,
        claim: &LineClaim,
        head: &ObservedHead,
    ) -> Result<(), RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, head)?;
        self.remove_obsolete_archives(&path, head)
    }
    /// After a restart, write the head again before removing anything: its last
    /// write may not have reached the disk.
    pub(super) fn collect_after_restart(
        &self,
        claim: &LineClaim,
        head: &ObservedHead,
    ) -> Result<(), RecoveryError> {
        let _operation = self.operation()?;
        let path = self.check_head(claim, head)?;
        self.write_head(&path, Some(&head.0), &head.0)?;
        self.remove_obsolete_archives(&path, head)
    }
    fn remove_obsolete_archives(
        &self,
        path: &Path,
        head: &ObservedHead,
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
            if matches!(head.0.body, HeadState::Live { location: selected, .. } if location == selected)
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
