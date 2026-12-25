//! Regular-file admission and destination identity.
use super::*;

/// Open an existing regular file while the caller serializes namespace changes.
pub fn open_regular(path: &Path) -> Result<File, NativeFileError> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(NativeFileError::NonRegular(path.into()));
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(crate::io::native_recovery::NONBLOCK_NOFOLLOW);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(NativeFileError::NonRegular(path.into()));
    }
    Ok(file)
}

/// Cooperating writers lock the inode they decode. Check its link again after
/// encoding the successor to detect a rename during staging.
pub(super) fn verify_locked_file(file: &File, path: &Path) -> Result<(), NativeFileError> {
    let named = open_regular(path)?;
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        let held = file.metadata()?;
        let current = named.metadata()?;
        (held.dev(), held.ino()) == (current.dev(), current.ino())
    };
    #[cfg(windows)]
    let same =
        same_file::Handle::from_file(file.try_clone()?)? == same_file::Handle::from_file(named)?;
    #[cfg(not(any(unix, windows)))]
    let same = {
        drop(named);
        let _held = file;
        false
    };
    if same {
        Ok(())
    } else {
        Err(NativeFileError::ChangedPublication)
    }
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
fn resolved(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(|| io::Error::other("destination has no parent"))?;
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("destination has no name"))?;
            Ok(fs::canonicalize(parent)?.join(name))
        }
        Err(error) => Err(error),
    }
}
/// A leased, not-yet-created WAV has no inode. Distinct existing parent
/// directories or distinct ASCII leaf names on Unix establish disjoint names.
pub(crate) fn same_job_destination(
    leased: &SavePath,
    other: &SavePath,
) -> Result<bool, NativeFileError> {
    match same_destination(leased, other) {
        Err(NativeFileError::AliasIdentityUnavailable) => {
            let a = resolved(leased.as_path())?;
            let b = resolved(other.as_path())?;
            if let (Some(left), Some(right)) = (a.parent(), b.parent())
                && !crate::io::native_recovery_root::same_existing_identity(left, right)?
            {
                return Ok(false);
            }
            #[cfg(unix)]
            if let (Some(left), Some(right)) = (a.file_name(), b.file_name()) {
                let left = left.as_encoded_bytes();
                let right = right.as_encoded_bytes();
                if left.is_ascii() && right.is_ascii() && !left.eq_ignore_ascii_case(right) {
                    return Ok(false);
                }
            }
            Err(NativeFileError::AliasIdentityUnavailable)
        }
        other => other,
    }
}

pub(crate) fn same_destination(left: &SavePath, right: &SavePath) -> Result<bool, NativeFileError> {
    if resolved(left.as_path())? == resolved(right.as_path())? {
        return Ok(true);
    }
    let (a, b) = match (metadata(left.as_path())?, metadata(right.as_path())?) {
        (Some(a), Some(b)) => (a, b),
        (None, None) => {
            // Missing names cannot prove distinctness on case-insensitive
            // filesystems. Retain both owners until a path is restored or
            // the caller explicitly closes the missing-file document.
            return Err(NativeFileError::AliasIdentityUnavailable);
        }
        _ => return Ok(false),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(windows)]
    {
        let _existing = (a, b);
        Ok(same_file::is_same_file(left.as_path(), right.as_path())?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _existing = (a, b);
        Err(NativeFileError::AliasIdentityUnavailable)
    }
}
