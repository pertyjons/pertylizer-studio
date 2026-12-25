//! Translate the filesystem cut into an exact capability for the save host.
use super::RecoveryLines;
use super::{
    Association, CollectionFailure, Eligibility, LineClaim, ObservedHead, RecoveryError,
    RecoveryStore, UncertainHead,
};
use crate::io::native_project::NativeFileError;
use crate::io::native_recovery_root::NativeRecoveryRoot;
use perty_project::archive::ArchiveLimits;
use perty_project::{
    archive::DecodedArchive,
    authoring::{operations::CanonicalCapture, save::*},
    format::PublicationId,
};
use std::{fs, io, sync::Arc};

pub(crate) struct ClaimedLine {
    claim: LineClaim,
    initial: Option<ObservedHead>,
}

pub(crate) enum HeadCapability {
    Observed(Box<ObservedHead>),
    Invalid(Arc<RecoveryError>),
    Uncertain(Box<UncertainHead>),
}

type Mutation = RecoveryMutation<HeadCapability, NativeFileError>;

/// A cache failure is confined to recovery operations. A manual file open or
/// save never needs to open the store or acquire its kernel lock.
pub(crate) struct RecoveryAccess {
    store: Option<Arc<RecoveryStore>>,
    scan: Option<RecoveryLines>,
}
impl RecoveryAccess {
    pub(crate) const fn new() -> Self {
        Self {
            store: None,
            scan: None,
        }
    }

    pub(crate) fn store(
        &mut self,
        root: &NativeRecoveryRoot,
        limits: ArchiveLimits,
    ) -> Result<Arc<RecoveryStore>, NativeFileError> {
        if let Some(store) = &self.store {
            return Ok(Arc::clone(store));
        }
        let path = root.configured();
        match super::create_directory(path) {
            Ok(()) => {}
            Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        // A previous creator may have failed just after mkdir. Confirm the
        // directory's parent on both first creation and retry.
        let parent = path
            .parent()
            .ok_or(crate::io::native_recovery_root::RecoveryRootError::InvalidRoot)?;
        fs::File::open(parent)?.sync_all()?;
        let store = Arc::new(RecoveryStore::open(path.to_owned(), limits)?);
        self.store = Some(Arc::clone(&store));
        Ok(store)
    }

    pub(crate) fn discover(
        &mut self,
        root: &NativeRecoveryRoot,
        limits: ArchiveLimits,
    ) -> Result<Option<BackendRecoveryOffer<ClaimedLine, HeadCapability>>, NativeFileError> {
        let store = self.store(root, limits)?;
        let scan = match &mut self.scan {
            Some(scan) => scan,
            slot @ None => slot.insert(store.lines()?),
        };
        for candidate in scan.by_ref() {
            let Some((claim, head)) = store.claim_available(candidate?)? else {
                continue;
            };
            let head = match head {
                Ok(head) => head,
                Err(error) => {
                    return Ok(Some(BackendRecoveryOffer {
                        line: ClaimedLine {
                            claim,
                            initial: None,
                        },
                        head: HeadCapability::Invalid(Arc::new(error)),
                        kind: RecoveryOfferKind::Inspection,
                    }));
                }
            };
            if !head.is_live() {
                store.collect_retired_orphans(&claim, &head)?;
                continue;
            }
            let kind = match store.inspect_original(&claim, &head)? {
                Eligibility::Detached(_) => RecoveryOfferKind::Inspection,
                Eligibility::Untitled | Eligibility::MatchingManual { .. } => {
                    RecoveryOfferKind::Ordinary
                }
            };
            return Ok(Some(BackendRecoveryOffer {
                line: ClaimedLine {
                    claim,
                    initial: None,
                },
                head: HeadCapability::Observed(Box::new(head)),
                kind,
            }));
        }
        self.scan = None;
        Ok(None)
    }
}

impl RecoveryStore {
    fn collect_retired_orphans(
        &self,
        claim: &LineClaim,
        head: &ObservedHead,
    ) -> Result<(), NativeFileError> {
        {
            let _operation = self.operation()?;
            let path = self.check_head(claim, head)?;
            let mut found = false;
            for entry in fs::read_dir(path)? {
                let name = entry?.file_name();
                if name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".ptz.zip"))
                    .is_some_and(|token| super::ArchiveLocation::parse(token).is_ok())
                {
                    found = true;
                    break;
                }
            }
            if !found {
                return Ok(());
            }
        }
        // The lifetime claim spans both operations. Collection revalidates
        // the exact selected head and republishes it before removing a file.
        match self.collect(claim, head) {
            Ok(_confirmed) => Ok(()),
            Err(
                CollectionFailure::Unconfirmed(source) | CollectionFailure::Cleanup { source, .. },
            ) => Err(source.into()),
        }
    }

    pub(crate) fn allocate(&self, seed: RecoveryLineSeed) -> Result<ClaimedLine, NativeFileError> {
        let claim = self.new_line(seed)?;
        let initial = self.observe(&claim)?;
        Ok(ClaimedLine {
            claim,
            initial: Some(initial),
        })
    }

    pub(crate) fn write_capture(
        &self,
        line: &ClaimedLine,
        head: Option<&HeadCapability>,
        path: Option<&SavePath>,
        base: Option<PublicationId>,
        capture: &CanonicalCapture,
    ) -> Result<Mutation, NativeFileError> {
        let association = match (path, base) {
            (Some(path), Some(base)) => Association::Saved {
                original: path.as_path().into(),
                base,
            },
            (None, None) => Association::Untitled {},
            _ => return Err(RecoveryError::InvalidAssociation.into()),
        };
        let snapshot = capture.snapshot();
        let write = match head {
            Some(HeadCapability::Uncertain(cut)) => self.publish_uncertain(
                &line.claim,
                cut,
                snapshot.document(),
                snapshot.assets(),
                association,
            ),
            Some(HeadCapability::Invalid(error)) => {
                return Err(NativeFileError::InvalidRecovery(Arc::clone(error)));
            }
            _ => {
                let observed = match head {
                    Some(HeadCapability::Observed(head)) => head.as_ref(),
                    _ => line
                        .initial
                        .as_ref()
                        .ok_or(RecoveryError::StaleCapability)?,
                };
                self.publish(
                    &line.claim,
                    observed,
                    snapshot.document(),
                    snapshot.assets(),
                    association,
                )
            }
        };
        self.finish_mutation(&line.claim, write)
    }

    pub(crate) fn retire_capture(
        &self,
        line: &ClaimedLine,
        head: &HeadCapability,
    ) -> Result<Mutation, NativeFileError> {
        let write = match head {
            HeadCapability::Invalid(error) => {
                return Err(NativeFileError::InvalidRecovery(Arc::clone(error)));
            }
            HeadCapability::Observed(head) => self.retire(&line.claim, head),
            HeadCapability::Uncertain(cut) => self.retire_uncertain(&line.claim, cut),
        };
        self.finish_mutation(&line.claim, write)
    }

    fn finish_mutation(
        &self,
        claim: &LineClaim,
        write: Result<ObservedHead, RecoveryError>,
    ) -> Result<Mutation, NativeFileError> {
        let head = match write {
            Ok(head) => head,
            Err(error) => return uncertain_or_error(error),
        };
        match self.collect(claim, &head) {
            Ok(confirmed) => Ok(Mutation::Durable(HeadCapability::Observed(Box::new(
                confirmed,
            )))),
            Err(CollectionFailure::Cleanup { confirmed, source }) => Ok(Mutation::CleanupPending {
                head: HeadCapability::Observed(confirmed),
                error: source.into(),
            }),
            Err(CollectionFailure::Unconfirmed(error @ RecoveryError::UncertainHead { .. })) => {
                uncertain_or_error(error)
            }
            Err(CollectionFailure::Unconfirmed(error)) => Ok(Mutation::CleanupPending {
                head: HeadCapability::Observed(Box::new(head)),
                error: error.into(),
            }),
        }
    }

    pub(crate) fn read_capture(
        &self,
        line: &ClaimedLine,
        head: &HeadCapability,
        mode: RecoveryOpenMode,
    ) -> Result<RecoveryRead<NativeFileError>, NativeFileError> {
        let connection = match (mode, head) {
            (_, HeadCapability::Invalid(error)) => {
                return Ok(RecoveryRead::Inspection(NativeFileError::InvalidRecovery(
                    Arc::clone(error),
                )));
            }
            (RecoveryOpenMode::Unsaved, _) => RecoveryConnection::Untitled,
            (RecoveryOpenMode::Reconnect, HeadCapability::Uncertain(_)) => {
                return Ok(RecoveryRead::Inspection(
                    NativeFileError::UnconfirmedRecovery,
                ));
            }
            (RecoveryOpenMode::Reconnect, HeadCapability::Observed(head)) => {
                match self.inspect_original(&line.claim, head)? {
                    Eligibility::Untitled => RecoveryConnection::Untitled,
                    Eligibility::MatchingManual {
                        original,
                        publication,
                    } => RecoveryConnection::Manual {
                        path: SavePath::try_from(original)?,
                        publication,
                    },
                    Eligibility::Detached(reason) => {
                        return Ok(RecoveryRead::Inspection(NativeFileError::DetachedRecovery(
                            Box::new(reason),
                        )));
                    }
                }
            }
        };
        let archive = match head {
            HeadCapability::Invalid(error) => {
                return Err(NativeFileError::InvalidRecovery(Arc::clone(error)));
            }
            HeadCapability::Observed(head) => self.load(&line.claim, head),
            HeadCapability::Uncertain(cut) => self.load_uncertain(&line.claim, cut),
        }?;
        let DecodedArchive::Native {
            document, assets, ..
        } = archive
        else {
            return Err(RecoveryError::Integrity.into());
        };
        let project = LoadedProject::new(document.into_candidate(), assets)?;
        Ok(RecoveryRead::Ready {
            project: Box::new(project),
            connection,
        })
    }
}

fn uncertain_or_error(error: RecoveryError) -> Result<Mutation, NativeFileError> {
    match error {
        RecoveryError::UncertainHead {
            uncertainty,
            source,
        } => Ok(Mutation::Uncertain {
            head: HeadCapability::Uncertain(uncertainty),
            error: source.into(),
        }),
        other => Err(other.into()),
    }
}
