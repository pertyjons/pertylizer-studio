//! Explicit replacement/durability outcomes for cold native file adapters.
use super::{AtomicWriteError, PublicationMode, write_with_permissions};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Debug, thiserror::Error)]
#[error("Replaced {path}, but cannot sync its parent directory {directory}: {source}")]
pub struct DirectorySyncError {
    pub path: PathBuf,
    pub directory: PathBuf,
    #[source]
    pub source: io::Error,
}

/// Replacement has happened in either variant. An outer Err means it has not.
#[derive(Debug)]
#[must_use]
pub enum DurableWriteOutcome<T> {
    Durable(T),
    ReplacedWithoutDurability { value: T, error: DirectorySyncError },
}

/// Write a sibling temporary, sync its contents/permissions, replace the target,
/// and sync the parent directory. Existing V1 writes use their separate API.
///
/// A post-replacement directory-sync failure retains the payload result and
/// cannot be returned as an outer Err. The caller must not advance saved-file
/// authority in that case. This function does not update an application marker.
/// Checks a regular-file-or-absent destination before replacement. The caller
/// coordinates parent/destination namespace changes for the duration of the
/// operation; a directory handle does not bind path-based creation or rename.
/// Platform cutover requires qualification of its directory sync semantics.
/// Windows native publication is not supported by this adapter yet: opening
/// its parent directory fails before payload writing or destination replacement.
pub fn write_durable_with<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
) -> Result<DurableWriteOutcome<T>, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    write_with_directory_sync(path, write_contents, File::sync_all)
}

/// Publish a private new file. An existing destination (including a link) is refused.
pub fn write_new_durable_with<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
) -> Result<DurableWriteOutcome<T>, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    write_new_with_directory_sync(path, write_contents, File::sync_all)
}

pub(crate) fn write_new_with_directory_sync<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
    sync_directory: impl FnOnce(&File) -> io::Result<()>,
) -> Result<DurableWriteOutcome<T>, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    publish(
        path,
        write_contents,
        sync_directory,
        PublicationMode::NewPrivateFile,
    )
}

pub(crate) fn write_with_directory_sync<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
    sync_directory: impl FnOnce(&File) -> io::Result<()>,
) -> Result<DurableWriteOutcome<T>, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    publish(
        path,
        write_contents,
        sync_directory,
        PublicationMode::Required,
    )
}

fn publish<T, E>(
    path: &Path,
    write_contents: impl FnOnce(&mut File) -> Result<T, E>,
    sync_directory: impl FnOnce(&File) -> io::Result<()>,
    mode: PublicationMode,
) -> Result<DurableWriteOutcome<T>, E>
where
    E: From<AtomicWriteError> + std::fmt::Display,
{
    let parent = path
        .parent()
        .ok_or_else(|| AtomicWriteError::NoParent { path: path.into() })?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    // Fail before invoking the payload when this platform cannot open a parent
    // directory handle. Retain it for the final sync; path-based operations
    // still require the caller's namespace coordination described above.
    let directory = File::open(parent).map_err(|source| AtomicWriteError::OpenDirectory {
        dir: parent.into(),
        source,
    })?;
    let value = write_with_permissions(path, write_contents, NamedTempFile::close, mode)?;
    #[cfg(test)]
    super::crash_probe::observe(path, "after-replace");
    Ok(match sync_directory(&directory) {
        Ok(()) => {
            #[cfg(test)]
            super::crash_probe::observe(path, "after-directory-sync");
            DurableWriteOutcome::Durable(value)
        }
        Err(source) => DurableWriteOutcome::ReplacedWithoutDurability {
            value,
            error: DirectorySyncError {
                path: path.into(),
                directory: parent.into(),
                source,
            },
        },
    })
}

pub(super) fn prepare_permissions(
    temp: &NamedTempFile,
    path: &Path,
) -> Result<(), AtomicWriteError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Some(metadata),
        Ok(_) => {
            return Err(AtomicWriteError::Destination {
                path: path.into(),
                source: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "destination must be a regular file",
                ),
            });
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(AtomicWriteError::Destination {
                path: path.into(),
                source,
            });
        }
    };
    #[cfg(unix)]
    {
        apply_permissions(temp, path, metadata.as_ref())
    }
    #[cfg(not(unix))]
    {
        apply_permissions(temp, path, metadata.as_ref());
        Ok(())
    }
}

#[cfg(unix)]
fn apply_permissions(
    temp: &NamedTempFile,
    path: &Path,
    metadata: Option<&fs::Metadata>,
) -> Result<(), AtomicWriteError> {
    use std::os::unix::fs::PermissionsExt;
    // Same ordinary permission policy as the existing V1 atomic writer.
    let mode = metadata.map_or(0o644, |metadata| metadata.permissions().mode() & 0o777);
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))
        .map_err(|source| AtomicWriteError::Permissions {
            path: path.into(),
            source,
        })
}

#[cfg(not(unix))]
fn apply_permissions(_temp: &NamedTempFile, _path: &Path, _metadata: Option<&fs::Metadata>) {
    // Match V1: do not change the Windows readonly attribute here.
}

#[cfg(all(test, unix))]
mod tests;
