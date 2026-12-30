//! Regular-file admission and destination identity.
use super::*;
use crate::io::native_recovery_root::same_existing_identity;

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
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
/// The path without links. A file or folder that is gone keeps its written name.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    let gone = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    };
    match fs::canonicalize(path) {
        Err(error) if gone(&error) => {}
        other => return other,
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return std::path::absolute(path);
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    match fs::canonicalize(parent) {
        Ok(parent) => Ok(parent.join(name)),
        Err(error) if gone(&error) => std::path::absolute(path),
        Err(error) => Err(error),
    }
}

/// Whether two paths name one file. Two missing files are compared by folder and
/// name, and names that differ only in case count as one, because some file
/// systems do not tell them apart.
pub(crate) fn same_destination(left: &SavePath, right: &SavePath) -> Result<bool, NativeFileError> {
    let (left, right) = (resolved(left.as_path())?, resolved(right.as_path())?);
    if left == right {
        return Ok(true);
    }
    match (metadata(&left)?, metadata(&right)?) {
        (Some(_), Some(_)) => Ok(same_existing_identity(&left, &right)?),
        (None, None) => {
            let name = |path: &Path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_lowercase())
            };
            let (Some(a), Some(b)) = (left.parent(), right.parent()) else {
                return Ok(false);
            };
            if name(&left) != name(&right) {
                return Ok(false);
            }
            match (metadata(a)?, metadata(b)?) {
                (Some(_), Some(_)) => Ok(same_existing_identity(a, b)?),
                _ => Ok(a == b),
            }
        }
        _ => Ok(false),
    }
}
