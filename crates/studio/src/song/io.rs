//! Opens, saves and exports a song.
use super::*;

#[must_use]
pub(crate) enum SaveOutcome {
    Durable,
    Cleanup(String),
    Unconfirmed(std::io::Error),
}

impl Song {
    /// What Studio starts with when no project is given.
    pub(crate) fn new_project() -> Result<Self, Error> {
        let project = crate::app::new_project()?;
        Self::from_document(crate::document::Workspace::new()?.detached(project)?)
    }

    pub fn open() -> Result<Self, Error> {
        Self::from_native(Self::example_archive()?)
    }

    pub(crate) fn example_archive() -> Result<DecodedArchive, Error> {
        let mut bytes = std::io::Cursor::new(include_bytes!(
            "../../../../assets/examples/native-projects/Escape from Stockholm.ptz.zip"
        ));
        Ok(archive::decode(&mut bytes, ArchiveLimits::DEFAULT)?)
    }

    pub fn from_document(core: crate::document::Document) -> Result<Self, Error> {
        Ok(Self {
            case: None,
            core,
            bindings: Default::default(),
            revision: None,
            history_warning: None,
            dial_preview: None,
            rejected: None,
            followers: Default::default(),
            note_drafts: Default::default(),
            script_draft: Default::default(),
        })
    }

    pub fn open_native(path: &Path) -> Result<Self, Error> {
        Self::open_in(path, &crate::document::Workspace::new()?)
    }

    pub fn open_in(path: &Path, workspace: &crate::document::Workspace) -> Result<Self, Error> {
        Self::from_document(workspace.open(path)?)
    }

    fn from_native(archive: DecodedArchive) -> Result<Self, Error> {
        let DecodedArchive::Native {
            document, assets, ..
        } = archive
        else {
            return Err("Unsupported project archive format".into());
        };
        let core = crate::document::open_core(document.into_candidate(), assets)?;
        Ok(Self {
            bindings: Default::default(),
            revision: None,
            history_warning: None,
            dial_preview: None,
            rejected: None,
            followers: Default::default(),
            note_drafts: Default::default(),
            script_draft: Default::default(),
            case: None,
            core,
        })
    }

    pub fn has_unsaved_changes(&self) -> Result<bool, Error> {
        self.core.has_unsaved_changes()
    }

    pub fn export_portable(
        &self,
        path: &Path,
        expected: ExpectedRevision,
        policy: perty_project::sampling::SourceProvenancePolicy,
    ) -> Result<Vec<perty_project::sampling::ProvenanceRedaction>, Error> {
        let path = SavePath::try_from(std::path::absolute(path)?)?;
        let publication = self
            .core
            .save(expected, SaveIntent::ExportPortable(path, policy))?;
        Ok(publication.redactions)
    }

    pub fn save_native(&self, path: &Path) -> Result<SaveOutcome, Error> {
        use perty_files::native_project::{NativeFileError, NativeServiceError};
        let destination = std::path::absolute(path)?;
        let intent = if self.core.active_path()?.as_ref() == Some(&destination) {
            SaveIntent::Save
        } else {
            SaveIntent::SaveAs(SavePath::try_from(destination)?)
        };
        match self
            .core
            .save(self.core.snapshot().revision().expected(), intent)
        {
            Ok(publication) => {
                if publication.cleanup.is_empty() {
                    Ok(SaveOutcome::Durable)
                } else {
                    Ok(SaveOutcome::Cleanup(format!("{:?}", publication.cleanup)))
                }
            }
            Err(error) => match *error {
                NativeServiceError::Publication(failure) => match failure.cause {
                    SaveError::ReplacedWithoutDurability {
                        source: NativeFileError::Durability(error),
                        ..
                    } => Ok(SaveOutcome::Unconfirmed(error.source)),
                    other => Err(other.into()),
                },
                other => Err(other.into()),
            },
        }
    }
}
