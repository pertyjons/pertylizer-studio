//! Cold native archive adapter. The caller serializes file namespace changes
//! during admission/read/replacement; these path operations do not lock other processes.
mod error;
mod identity;
use super::atomic::{self, DurableWriteOutcome};
use super::native_recovery_root::{NativeRecoveryRoot, RecoveryRootError};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{operations::CanonicalCapture, save::*},
    format::{PublicationError, PublicationId},
};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub use error::NativeFileError;
pub use identity::open_regular;
use identity::verify_locked_file;
pub(crate) use identity::{same_destination, same_job_destination};

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use super::native_recovery::{ClaimedLine, HeadCapability, RecoveryAccess, RecoveryError};
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
type ClaimedLine = std::convert::Infallible;
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
type HeadCapability = std::convert::Infallible;

pub(crate) struct NativeFileBackend {
    limits: ArchiveLimits,
    recovery_root: NativeRecoveryRoot,
    pub(crate) require_witness: bool,
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    recovery: Option<RecoveryAccess>,
    #[cfg(test)]
    pub(crate) generate_publication: fn() -> Result<PublicationId, PublicationError>,
    #[cfg(test)]
    pub(crate) sync_directory: fn(&File) -> io::Result<()>,
}
fn unavailable_recovery() -> NativeFileError {
    #[cfg(test)]
    panic!("disabled native backend must never receive recovery calls");
    #[cfg(not(test))]
    NativeFileError::RecoveryUnavailable
}

impl NativeFileBackend {
    fn write_image(
        &mut self,
        path: &SavePath,
        document: &perty_project::document::ProjectDocument,
        assets: &perty_project::assets::CanonicalAssets,
        witness: DestinationWitness,
    ) -> Result<ProjectWriteOutcome<NativeFileError>, NativeFileError> {
        self.admit_project_path(path)?;
        #[cfg(not(test))]
        let publication = PublicationId::generate()?;
        #[cfg(test)]
        let publication = (self.generate_publication)()?;
        let write_contents = |file: &mut File| {
            archive::encode(file, document, assets, publication, self.limits)
                .map_err(NativeFileError::from)
        };
        let sync = {
            #[cfg(test)]
            {
                self.sync_directory
            }
            #[cfg(not(test))]
            {
                File::sync_all
            }
        };
        let outcome = match (self.require_witness, witness) {
            (false, _) => atomic::write_with_directory_sync(path.as_path(), write_contents, sync)?,
            (true, DestinationWitness::Other) => {
                atomic::write_new_with_directory_sync(path.as_path(), write_contents, sync)?
            }
            (true, DestinationWitness::Active(expected)) => {
                let expected = expected.ok_or(NativeFileError::ChangedPublication)?;
                match open_regular(path.as_path()) {
                    Ok(mut lock) => {
                        lock.try_lock().map_err(io::Error::from)?;
                        verify_locked_file(&lock, path.as_path())?;
                        let current = archive::decode(&mut lock, self.limits)?;
                        if !matches!(current, DecodedArchive::Native { publication, .. } if publication == expected)
                        {
                            return Err(NativeFileError::ChangedPublication);
                        }
                        atomic::write_with_directory_sync(
                            path.as_path(),
                            |writer| {
                                write_contents(writer)?;
                                verify_locked_file(&lock, path.as_path())
                            },
                            sync,
                        )?
                    }
                    Err(NativeFileError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                        atomic::write_new_with_directory_sync(path.as_path(), write_contents, sync)?
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        Ok(match outcome {
            DurableWriteOutcome::Durable(()) => ProjectWriteOutcome::Durable {
                publication: Some(publication),
            },
            DurableWriteOutcome::ReplacedWithoutDurability { error, .. } => {
                ProjectWriteOutcome::ReplacedWithoutDurability {
                    publication: Some(publication),
                    source: error.into(),
                }
            }
        })
    }
    pub(crate) fn reserved_root(&self) -> &NativeRecoveryRoot {
        &self.recovery_root
    }

    pub(crate) const fn new(limits: ArchiveLimits, recovery_root: NativeRecoveryRoot) -> Self {
        Self {
            limits,
            require_witness: false,
            recovery_root,
            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            recovery: None,
            #[cfg(test)]
            sync_directory: File::sync_all,
            #[cfg(test)]
            generate_publication: PublicationId::generate,
        }
    }
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) fn enable_recovery(&mut self) {
        self.recovery = Some(RecoveryAccess::new());
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn store(
        &mut self,
    ) -> Result<std::sync::Arc<super::native_recovery::RecoveryStore>, NativeFileError> {
        self.recovery
            .as_mut()
            .ok_or_else(unavailable_recovery)?
            .store(&self.recovery_root, self.limits)
    }
}

impl SaveBackend for NativeFileBackend {
    type Error = NativeFileError;
    type RecoveryLine = ClaimedLine;
    type RecoveryHead = HeadCapability;
    fn admit_project_path(&mut self, path: &SavePath) -> Result<(), Self::Error> {
        self.recovery_root.admit(path.as_path())?;
        Ok(())
    }
    fn recovery_policy(&self) -> RecoveryPolicy {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        if self.recovery.is_some() {
            return RecoveryPolicy::Enabled;
        }
        RecoveryPolicy::Disabled
    }
    fn load_project(&mut self, path: &SavePath) -> Result<LoadedProject, Self::Error> {
        self.admit_project_path(path)?;
        let mut file = open_regular(path.as_path())?;
        match archive::decode(&mut file, self.limits)? {
            DecodedArchive::Native {
                document,
                assets,
                publication,
            } => Ok(LoadedProject::new((*document).into_candidate(), assets)?
                .with_publication(publication)),
            DecodedArchive::Legacy { .. } => Err(NativeFileError::ImportRequired),
        }
    }
    fn normalize_destination(
        &mut self,
        _: &CanonicalCapture,
        path: &SavePath,
    ) -> Result<SavePath, Self::Error> {
        // Save must retain the exact admitted active path. Explicit Save As and
        // Export Copy naming is handled before the service queues either intent.
        Ok(SavePath::try_from(path.as_path().to_path_buf())?)
    }
    fn same_destination(&mut self, left: &SavePath, right: &SavePath) -> Result<bool, Self::Error> {
        same_destination(left, right)
    }
    fn write_project(
        &mut self,
        path: &SavePath,
        capture: &CanonicalCapture,
        witness: DestinationWitness,
    ) -> Result<ProjectWriteOutcome<Self::Error>, Self::Error> {
        let snapshot = capture.snapshot();
        self.write_image(path, snapshot.document(), snapshot.assets(), witness)
    }
    fn write_portable(
        &mut self,
        path: &SavePath,
        image: &perty_project::sampling::PreparedPortableProject,
    ) -> Result<Option<ProjectWriteOutcome<Self::Error>>, Self::Error> {
        self.write_image(
            path,
            image.document(),
            image.assets(),
            DestinationWitness::Other,
        )
        .map(Some)
    }
    fn offered_recovery(&mut self) -> BackendRecoveryDiscovery<Self> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            self.recovery
                .as_mut()
                .ok_or_else(unavailable_recovery)?
                .discover(&self.recovery_root, self.limits)
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            Err(unavailable_recovery())
        }
    }
    fn load_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: &Self::RecoveryHead,
        mode: RecoveryOpenMode,
    ) -> Result<RecoveryRead<Self::Error>, Self::Error> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            self.store()?.read_capture(line, head, mode)
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            let _ = (head, mode);
            match *line {}
        }
    }
    fn new_recovery_line(
        &mut self,
        seed: RecoveryLineSeed,
    ) -> Result<Self::RecoveryLine, Self::Error> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            self.store()?.allocate(seed)
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            let _ = seed;
            Err(unavailable_recovery())
        }
    }
    fn write_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: Option<&Self::RecoveryHead>,
        path: Option<&SavePath>,
        base: Option<PublicationId>,
        capture: &CanonicalCapture,
    ) -> Result<RecoveryMutation<Self::RecoveryHead, Self::Error>, Self::Error> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            self.store()?.write_capture(line, head, path, base, capture)
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            let _ = (head, path, base, capture);
            match *line {}
        }
    }
    fn retire_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: &Self::RecoveryHead,
    ) -> Result<RecoveryMutation<Self::RecoveryHead, Self::Error>, Self::Error> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            self.store()?.retire_capture(line, head)
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            let _ = head;
            match *line {}
        }
    }
}
