//! The application core shared by open documents.
use super::*;

#[derive(Clone)]
pub(crate) struct Workspace {
    pub(super) files: Rc<RefCell<NativeProjectFiles>>,
    pub(super) offer: Rc<RefCell<Option<recovery::Selected>>>,
    pub(super) feedback: Rc<RefCell<Option<crate::console::Status>>>,
    pub(super) render: Rc<RefCell<Option<render::Export>>>,
    /// A recorded take is neither applied nor discarded.
    pub(super) open_take: Rc<std::cell::Cell<bool>>,
}

impl Workspace {
    /// Where Studio keeps recovery copies, which it also removes.
    pub(crate) fn recovery_folder() -> Result<std::path::PathBuf, Error> {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|p| p.join(".cache")))
            .ok_or("Could not locate Studio recovery directory")?;
        Ok(cache.join("pertylizer-studio-recovery"))
    }

    pub fn new() -> Result<Self, Error> {
        let root = NativeRecoveryRoot::new(Self::recovery_folder()?)?;
        #[cfg(not(test))]
        return Self::for_cache(root);
        #[cfg(test)]
        // Unit tests sharing the process must never discover the user's files.
        Ok(Self::from_files(NativeProjectFiles::guarded(
            Self::limits()?,
            root,
        )?))
    }

    /// Keeps recovery copies in `folder`, where a test may look for them.
    #[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn in_folder(folder: std::path::PathBuf) -> Result<Self, Error> {
        Self::for_cache(NativeRecoveryRoot::new(folder)?)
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
            feedback: Rc::default(),
            render: Rc::default(),
            open_take: Rc::default(),
        }
    }

    pub(super) fn limits() -> Result<NativeFileLimits, Error> {
        Ok(NativeFileLimits {
            archive: ArchiveLimits::DEFAULT,
            application: application_limits()?,
            saves: SaveLimits {
                sessions: SaveSessionCount::new(4),
                queued_per_session: SaveQueueCount::new(1),
                recovery_slots: RecoverySlotCount::new(16),
                recovery_inspections: RecoverySlotCount::new(4),
            },
            instances: OpenInstanceCount::new(65_536),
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
                        if receipt.cleanup.is_empty() && receipt.abandoned_allocation.is_none() =>
                    {
                        Err(error)
                    }
                    Ok(receipt) => Err(format!(
                        "{error}. Candidate cleanup: {:?}, allocation: {:?}",
                        receipt.cleanup, receipt.abandoned_allocation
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
            pristine: None,
            snapshot,
            status: None,
            projection: None,
        })
    }

    /// The content of a new project, which starts with what `edit` adds. It is written
    /// with files of its own, so that it starts without history and leaves nothing behind.
    pub(crate) fn new_project(edit: AtomicEdit) -> Result<LoadedProject, Error> {
        let root = NativeRecoveryRoot::new(Self::recovery_folder()?)?;
        let draft = Self::from_files(NativeProjectFiles::guarded(Self::limits()?, root)?);
        let id = draft
            .files
            .borrow_mut()
            .open_initial(InitialProjectIntent::New)?;
        let mut draft = draft.document(id)?;
        if let Some(warning) = draft.edit(edit)? {
            return Err(warning.into());
        }
        let project = draft.snapshot().document().candidate();
        Ok(LoadedProject::new(project, CanonicalAssets::default())?)
    }

    pub fn detached(&self, project: LoadedProject) -> Result<Document, Error> {
        let id = self
            .files
            .borrow_mut()
            .open_initial(InitialProjectIntent::Detached(Box::new(project)))?;
        self.document(id)?.pristine()
    }

    pub fn open(&self, path: &Path) -> Result<Document, Error> {
        let id = self
            .files
            .borrow_mut()
            .open_initial(InitialProjectIntent::Native(SavePath::try_from(
                std::path::absolute(path)?,
            )?))?;
        self.document(id)
    }
}
