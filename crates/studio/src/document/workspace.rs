//! The application core shared by open documents.
use super::*;

#[derive(Clone)]
pub(crate) struct Workspace {
    pub(super) files: Rc<RefCell<NativeProjectFiles>>,
    pub(super) offer: Rc<RefCell<Option<RecoveryId>>>,
    pub(super) render_output: Rc<RefCell<Option<std::sync::Arc<SavePath>>>>,
    pub(super) feedback: Rc<RefCell<Option<crate::console::Status>>>,
    pub(super) renders: Rc<RefCell<Option<perty_render::owned_patch::jobs::NativeJobs>>>,
    /// A recorded take is neither applied nor discarded.
    pub(super) open_take: Rc<std::cell::Cell<bool>>,
}

impl Workspace {
    pub fn new() -> Result<Self, Error> {
        if crate::isolation::active() {
            return Self::isolated();
        }
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|p| p.join(".cache")))
            .ok_or("Could not locate Studio recovery directory")?;
        let root = NativeRecoveryRoot::new(cache.join("pertylizer-studio-recovery"))?;
        #[cfg(not(test))]
        return Self::for_cache(root);
        #[cfg(test)]
        // Unit tests sharing the process must never discover the user's files.
        Ok(Self::from_files(NativeProjectFiles::guarded(
            Self::limits()?,
            root,
        )?))
    }

    /// A workspace without recovery, whose reserved root names no user directory.
    /// Nothing can be created below `/proc`.
    fn isolated() -> Result<Self, Error> {
        let root = NativeRecoveryRoot::new("/proc/pertylizer-studio-lab".into())?;
        Ok(Self::from_files(NativeProjectFiles::guarded(
            Self::limits()?,
            root,
        )?))
    }

    #[cfg(any(not(test), all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) fn for_cache(root: NativeRecoveryRoot) -> Result<Self, Error> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let service = NativeProjectFiles::guarded_with_recovery(Self::limits()?, root)?;
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        let service = NativeProjectFiles::guarded(Self::limits()?, root)?;
        Ok(Self::from_files(service))
    }

    pub(super) fn from_files(files: NativeProjectFiles) -> Self {
        Self {
            files: Rc::new(RefCell::new(files)),
            offer: Rc::default(),
            render_output: Rc::default(),
            feedback: Rc::default(),
            renders: Rc::default(),
            open_take: Rc::default(),
        }
    }

    pub(super) fn limits() -> Result<NativeFileLimits, Error> {
        let storage = SnapshotStorageBytes::new(512 << 20);
        Ok(NativeFileLimits {
            archive: ArchiveLimits::DEFAULT,
            application: application_limits()?,
            saves: SaveLimits {
                sessions: SaveSessionCount::new(4),
                queued_per_session: SaveQueueCount::new(1),
                recovery_slots: RecoverySlotCount::new(16),
                recovery_inspections: RecoverySlotCount::new(4),
                storage,
                capture_storage: storage,
                receipt_storage: SnapshotStorageBytes::new(8 << 20),
            },
            opens: FileOpenLimits {
                instances: OpenInstanceCount::new(65_536),
                pending: PendingProjectOpenCount::new(1),
                captured_namespaces: CapturedNamespaceCount::new(4),
            },
        })
    }

    pub fn with_candidate<T>(
        &self,
        id: &NativeDocumentId,
        recovered: bool,
        action: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        match action() {
            Ok(value) => Ok(value),
            Err(error) => {
                let cleanup = (|| -> Result<_, Error> {
                    let mut files = self.files.borrow_mut();
                    if recovered && let Some(line) = files.session_recovery(id)? {
                        let _preserved = files.abandon_recovery(&line)?;
                    }
                    Ok(files.close(id, CloseDisposition::Discard)?)
                })();
                match cleanup {
                    Ok(receipt)
                        if receipt.cleanup.is_empty()
                            && receipt.warning.is_none()
                            && receipt.abandoned_allocation.is_none() =>
                    {
                        Err(error)
                    }
                    Ok(receipt) => Err(format!(
                        "{error}. Candidate cleanup: {:?}, warning: {:?}, allocation: {:?}",
                        receipt.cleanup, receipt.warning, receipt.abandoned_allocation
                    )
                    .into()),
                    Err(cleanup) => {
                        Err(format!("{error}. Candidate cleanup failed: {cleanup}").into())
                    }
                }
            }
        }
    }

    pub(super) fn document(&self, id: NativeDocumentId) -> Result<Document, Error> {
        let snapshot = self.files.borrow().snapshot(&id)?;
        Ok(Document {
            #[cfg(test)]
            last_operation: None,
            workspace: self.clone(),
            id,
            snapshot,
            status: None,
            projection: None,
        })
    }

    pub fn detached(&self, project: LoadedProject) -> Result<Document, Error> {
        let id = self
            .files
            .borrow_mut()
            .open_initial(InitialProjectIntent::Detached(Box::new(project)))?;
        self.document(id)
    }

    pub fn open(&self, path: &Path) -> Result<Document, Error> {
        crate::isolation::files()?;
        let id = self
            .files
            .borrow_mut()
            .open_initial(InitialProjectIntent::Native(SavePath::try_from(
                std::path::absolute(path)?,
            )?))?;
        self.document(id)
    }
}
