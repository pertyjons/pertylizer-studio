//! File locks, identities, bounded metadata and digests below the recovery store.
use super::*;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(in crate::io) const NONBLOCK_NOFOLLOW: i32 = (1 << 11) | (1 << 17);
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub(in crate::io) const NONBLOCK_NOFOLLOW: i32 = (1 << 11) | (1 << 15);

pub(super) fn regular(path: &Path) -> Result<File, RecoveryError> {
    open_regular(path, true)
}
pub(super) fn open_regular(path: &Path, writable: bool) -> Result<File, RecoveryError> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(RecoveryError::NonRegular(path.into()));
    }
    open_regular_handle(path, writable)
}
pub(super) fn open_regular_handle(path: &Path, writable: bool) -> Result<File, RecoveryError> {
    let mut options = OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Linux UAPI asm-generic/fcntl.h; arm64 overrides O_NOFOLLOW in
        // arch/arm64/include/uapi/asm/fcntl.h (bit 15, not generic bit 17).
        // O_NONBLOCK prevents a FIFO swap from blocking before handle validation;
        // O_NOFOLLOW rejects a final-component symlink even after the precheck.
        options.custom_flags(NONBLOCK_NOFOLLOW);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(RecoveryError::NonRegular(path.into()));
    }
    Ok(file)
}
pub(super) fn inspect_original_handle(
    file: &File,
    reserved: &NativeRecoveryRoot,
) -> Result<Option<Detachment>, RecoveryError> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    if file.metadata()?.nlink() != 1 {
        return Ok(Some(Detachment::AliasedOriginal));
    }
    let opened = fs::canonicalize(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    match reserved.admit(&opened) {
        Ok(()) => Ok(None),
        Err(RecoveryRootError::Reserved(_)) => Ok(Some(Detachment::ReservedPath)),
        Err(error) => Err(error.into()),
    }
}
pub(super) struct KernelClaim(pub(super) File);
impl Drop for KernelClaim {
    fn drop(&mut self) {
        // Explicit unlock prevents a concurrent process spawn's transient
        // inherited descriptor from extending this operation's claim. If unlock
        // fails, closing our descriptor is the conservative fallback: a surviving
        // duplicate may keep exclusion longer, but cannot grant unsafe access.
        if self.0.unlock().is_err() {
            // File's destructor still closes our descriptor after this method.
        }
    }
}
pub(super) fn lock(file: File) -> Result<KernelClaim, RecoveryError> {
    file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => RecoveryError::Busy,
        std::fs::TryLockError::Error(error) => RecoveryError::Io(error),
    })?;
    Ok(KernelClaim(file))
}
pub(super) fn same_file(left: &File, right: &File) -> Result<bool, RecoveryError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = left.metadata()?;
        let b = right.metadata()?;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(windows)]
    {
        Ok(same_file::Handle::from_file(left.try_clone()?)?
            == same_file::Handle::from_file(right.try_clone()?)?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _handles = (left, right);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "recovery file identity is unsupported",
        )
        .into())
    }
}
pub(super) fn directory(path: &Path) -> Result<(), RecoveryError> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(RecoveryError::NonRegular(path.into()));
    }
    Ok(())
}
pub(super) fn create_directory(path: &Path) -> Result<(), RecoveryError> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    Ok(())
}
pub(super) fn read_json<T: DeserializeOwned>(
    file: &mut File,
    expected: &str,
) -> Result<T, RecoveryError> {
    const METADATA_LIMIT: u64 = 64 * 1024;
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(METADATA_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > METADATA_LIMIT {
        return Err(RecoveryError::MetadataLimit);
    }
    // This probe deliberately ignores the body; the selected version's closed
    // schema below rejects all unknown, duplicate and missing required fields.
    #[derive(Deserialize)]
    struct Header {
        format: String,
        version: u32,
    }
    let header: Header = serde_json::from_slice(&bytes)?;
    if header.format != expected || header.version != 1 {
        return Err(RecoveryError::UnsupportedHead);
    }
    Ok(serde_json::from_slice(&bytes)?)
}
pub(super) fn durable<T>(outcome: DurableWriteOutcome<T>) -> Result<T, RecoveryError> {
    match outcome {
        DurableWriteOutcome::Durable(value) => Ok(value),
        DurableWriteOutcome::ReplacedWithoutDurability { error, .. } => Err(error.into()),
    }
}
pub(super) fn digest(file: &mut File) -> Result<ArchiveDigest, RecoveryError> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(ArchiveDigest::from(<[u8; 32]>::from(hasher.finalize())))
}

/// Publish only fully initialized coordination metadata, with its lock already
/// held. A competing opener can see either no name or a complete locked file.
pub(super) fn initialize_coordination(root: &Path) -> Result<KernelClaim, RecoveryError> {
    let path = root.join("coordination.lock");
    match regular(&path) {
        Ok(file) => return lock(file),
        Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut temporary = tempfile::NamedTempFile::with_prefix_in(".initialization-", root)?;
    let claim = lock(temporary.as_file().try_clone()?)?;
    let generation = CacheGeneration::generate()?;
    serde_json::to_writer(temporary.as_file_mut(), &CacheMetadata::new(generation))?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&path) {
        Ok(file) => {
            drop(file);
            File::open(root)?.sync_all()?;
            Ok(claim)
        }
        Err(error) => {
            let tempfile::PersistError { error, file } = error;
            file.close()?;
            drop(claim);
            if error.kind() == io::ErrorKind::AlreadyExists {
                lock(regular(&path)?)
            } else {
                Err(error.into())
            }
        }
    }
}
