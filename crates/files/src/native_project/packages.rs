//! Cold standalone package I/O under the project file service's authority.
use super::{NativeDocumentId, NativeProjectFiles, NativeServiceError};
use crate::io::atomic::{self, DurableWriteOutcome};
use crate::io::native_project::{NativeFileError, open_regular};
use perty_project::{
    archive,
    authoring::{
        revision::ExpectedRevision,
        save::{SaveError, SavePath},
    },
    format::package::ValidatedPackage,
    standalone::{
        PackageExportError, PackageExportOptions, PreparedPackageExport, PresetExportSelection,
        TemplateGroupSelection, TemplateMetadata, prepare_preset_export, prepare_template_export,
    },
};

pub enum PackageSelection {
    Preset(PresetExportSelection),
    Template(TemplateGroupSelection, TemplateMetadata),
}

#[derive(Debug, thiserror::Error)]
pub enum PackageFileError {
    #[error(transparent)]
    Prepare(#[from] PackageExportError),
    #[error(transparent)]
    Archive(#[from] archive::ArchiveError),
    #[error(transparent)]
    Atomic(#[from] atomic::AtomicWriteError),
    #[error("package was replaced but its durability is unconfirmed: {0}")]
    Durability(#[from] atomic::DirectorySyncError),
}

impl NativeProjectFiles {
    pub fn read_package(&self, path: &SavePath) -> Result<ValidatedPackage, NativeServiceError> {
        let path = path.as_path();
        self.reserved_root
            .admit(path)
            .map_err(NativeFileError::from)
            .map_err(SaveError::Backend)?;
        let mut file = open_regular(path).map_err(SaveError::Backend)?;
        Ok(archive::decode_package(&mut file, self.archive_limits)
            .map_err(PackageFileError::from)?)
    }

    /// The caller confirms the exact path and policy. A durable success retains
    /// both selection and redaction reports; a package never sets a saved marker.
    pub fn export_package(
        &mut self,
        id: &NativeDocumentId,
        expected: ExpectedRevision,
        selection: PackageSelection,
        options: PackageExportOptions,
        destination: &SavePath,
    ) -> Result<PreparedPackageExport, NativeServiceError> {
        self.check_job_destination(destination)?;
        let capture = self
            .document(id)?
            .application
            .capture(expected, self.capture_storage)
            .map_err(SaveError::from)?;
        let prepared = match selection {
            PackageSelection::Preset(preset) => {
                prepare_preset_export(capture.snapshot(), preset, options)
            }
            PackageSelection::Template(group, metadata) => {
                prepare_template_export(capture.snapshot(), group, metadata, options)
            }
        }
        .map_err(PackageFileError::from)?;
        let limits = self.archive_limits;
        let require_new = self.require_new_exports;
        self.root.publish_export(&id.0, destination, |path| {
            let write = |writer: &mut std::fs::File| {
                archive::encode_package(writer, prepared.image().package(), limits)
                    .map_err(PackageFileError::from)
            };
            let outcome = if require_new {
                atomic::write_new_durable_with(path.as_path(), write)?
            } else {
                atomic::write_durable_with(path.as_path(), write)?
            };
            match outcome {
                DurableWriteOutcome::Durable(()) => Ok(prepared),
                DurableWriteOutcome::ReplacedWithoutDurability { error, .. } => {
                    Err(PackageFileError::Durability(error).into())
                }
            }
        })
    }
}
